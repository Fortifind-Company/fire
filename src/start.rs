//! Chooses where the machine code of a function starts.
//!
//! Many processors keep the instructions that they have decoded, for each 32 bytes of code. Those made
//! from 2015 to 2020 can't do that where a jump crosses the border between two such parts or ends at
//! it. Then a small loop can take twice as long. So this looks where the jumps are in finished code
//! and moves all of it a little.

use cranelift_codegen::{CompiledCode, Context};
use cranelift_jit::{BranchProtection, JITMemoryKind, JITMemoryProvider, JITModule};
use cranelift_module::{FuncId, Module, ModuleReloc, ModuleResult};
use region::Protection;
use std::io;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

/// What the processor decodes at once.
const PART: u32 = 32;
/// A line in the processor's cache. Functions start in the first one that is free.
const LINE: u32 = 64;
/// The code generator says how often an instruction probably runs, as a power of two, in the place
/// for its line in the program.
pub const MOST_HEAT: u32 = 40;
/// The least memory to ask for at once.
const ROOM: usize = 1 << 18;

/// Where in a line the next function starts.
#[derive(Clone, Default)]
pub struct Start(Arc<AtomicUsize>);

/// Memory for machine code. Like the one in Cranelift it is never freed by itself, because other
/// code can always use the functions.
#[derive(Default)]
pub struct Memory {
    start: Start,
    rooms: Vec<Room>,
}

struct Room {
    memory: ManuallyDrop<region::Allocation>,
    used: usize,
    access: Protection,
    /// Nothing can be added anymore.
    closed: bool,
}

// The pointers in it belong to it alone.
unsafe impl Send for Memory {}

impl Memory {
    pub fn new(start: &Start) -> Memory {
        Memory { start: start.clone(), rooms: vec![] }
    }
}

impl JITMemoryProvider for Memory {
    fn allocate(&mut self, size: usize, align: u64, kind: JITMemoryKind) -> io::Result<*mut u8> {
        let (access, start) = match kind {
            JITMemoryKind::Executable => (Protection::READ_EXECUTE, self.start.0.swap(0, Relaxed)),
            JITMemoryKind::Writable => (Protection::READ_WRITE, 0),
            JITMemoryKind::ReadOnly => (Protection::READ, 0),
        };
        let align = (align as usize).max(LINE as usize);
        let place = |p: &Room| p.used.next_multiple_of(align) + start;
        let fits = |p: &Room| !p.closed && p.access == access && place(p) + size <= p.memory.len();
        let i = match self.rooms.iter().position(fits) {
            Some(i) => i,
            None => {
                let memory = region::alloc((start + size).max(ROOM), Protection::READ_WRITE).map_err(io::Error::other)?;
                self.rooms.push(Room { memory: ManuallyDrop::new(memory), used: 0, access, closed: false });
                self.rooms.len() - 1
            }
        };
        let room = &mut self.rooms[i];
        let at = place(room);
        room.used = at + size;
        Ok(unsafe { room.memory.as_mut_ptr::<u8>().add(at) })
    }

    unsafe fn free_memory(&mut self) {
        self.rooms.drain(..).for_each(|p| drop(ManuallyDrop::into_inner(p.memory)));
    }

    fn finalize(&mut self, _: BranchProtection) -> ModuleResult<()> {
        for p in self.rooms.iter_mut().filter(|p| !p.closed) {
            unsafe { region::protect(p.memory.as_ptr::<u8>(), p.memory.len(), p.access) }.expect("memory for the code");
            p.closed = true;
        }
        Ok(())
    }
}

/// Compiles a function and puts it where its loops run well.
pub fn define(module: &mut JITModule, start: &Start, id: FuncId, ctx: &mut Context) {
    ctx.compile(module.isa(), &mut Default::default()).expect("the code is valid");
    let code = ctx.compiled_code().expect("just compiled");
    let relocs: Vec<_> = code.buffer.relocs().iter().map(|r| ModuleReloc::from_mach_reloc(r, &ctx.func, id)).collect();
    // Some constants behind the code need this.
    let align = code.buffer.min_alignment;
    start.0.store(best(code, align) as usize, Relaxed);
    module.define_function_bytes(id, align as u64, code.code_buffer(), &relocs).expect("memory for the code");
}

/// Some bytes of code and how often they probably run.
struct Piece {
    start: u32,
    end: u32,
    weight: u64,
}

/// The start for which the fewest jumps are in a bad place, and the code that runs often is in few
/// parts.
fn best(code: &CompiledCode, align: u32) -> u32 {
    // Eight bytes can be anywhere.
    let step = if align <= 8 { 1 } else { align };
    let all = pieces(code);
    let jumps = jumps(code, &all);
    (0..LINE).step_by(step as usize).min_by_key(|start| cost(&all, &jumps, *start)).unwrap_or(0)
}

/// All the code. What the register allocator added, like a jump back to the start of a loop, runs as
/// often as what is before it.
fn pieces(code: &CompiledCode) -> Vec<Piece> {
    let mut all: Vec<Piece> = vec![];
    for p in code.buffer.get_srclocs_sorted() {
        let heat = p.loc.as_abs();
        let before = all.last().map_or(1, |p| p.weight);
        let weight = if heat.is_default() { before } else { 1 << heat.bits().min(MOST_HEAT) };
        all.push(Piece { start: p.start, end: p.end, weight });
    }
    all
}

fn cost(all: &[Piece], jumps: &[Piece], start: u32) -> u64 {
    let is_bad = |j: &&Piece| (start + j.start) / PART != (start + j.end) / PART;
    let bad: u64 = jumps.iter().filter(is_bad).map(|j| j.weight).sum();
    let (mut parts, mut last, mut most) = (0, 0, 0);
    for p in all {
        let first = (start + p.start) / PART;
        if first != last {
            parts += most;
            most = 0;
        }
        most = most.max(p.weight);
        last = (start + p.end - 1) / PART;
        if last != first {
            parts += most + p.weight * (last - first - 1) as u64;
            most = p.weight;
        }
    }
    2 * bad + parts + most
}

/// The jumps at the ends of blocks.
fn jumps(code: &CompiledCode, all: &[Piece]) -> Vec<Piece> {
    let bytes = code.code_buffer();
    let weight = |at: u32| {
        let i = all.partition_point(|p| p.start <= at);
        i.checked_sub(1).map_or(1, |i| all[i].weight)
    };
    let has = |end: u32, back: u32, is: fn(u8) -> bool| end.checked_sub(back).is_some_and(|i| is(bytes[i as usize]));
    let mut found = vec![];
    let mut ends: Vec<u32> = code.bb_starts.iter().skip(1).copied().collect();
    ends.push(bytes.len() as u32);
    for mut end in ends {
        if has(end, 5, |b| b == 0xe9) {
            found.push(Piece { start: end - 5, end, weight: weight(end - 1) });
            end -= 5;
        }
        if has(end, 6, |b| b == 0x0f) && has(end, 5, |b| b & 0xf0 == 0x80) {
            let start = end - 6;
            let before = joined(&bytes[..start as usize], bytes[end as usize - 5]);
            found.push(Piece { start: start - before, end, weight: weight(end - 1) });
        }
    }
    found
}

/// The processor joins a comparison with a jump after it. How long the one at the end of this code is.
fn joined(before: &[u8], jump: u8) -> u32 {
    // Whether something overflowed, is negative or has an even number of bits doesn't come from one.
    if matches!(jump & 0xf, 0 | 1 | 8 | 9 | 10 | 11) {
        return 0;
    }
    let is = |back: usize, codes: &[u8]| {
        let Some(at) = before.len().checked_sub(back) else { return false };
        before[at] & 0xf0 == 0x40 && codes.contains(&before[at + 1])
    };
    match () {
        _ if is(3, &[0x39, 0x3b, 0x85, 0x01, 0x03, 0x29, 0x2b, 0x21, 0x23]) => 3,
        _ if is(4, &[0x39, 0x3b, 0x83, 0x85]) => 4,
        _ if is(5, &[0x39, 0x3b, 0x83]) => 5,
        _ if is(7, &[0x81, 0x39, 0x3b]) => 7,
        _ => 3,
    }
}
