//! Calls functions of libraries in other languages, in the way of C, and lets them call back.
//!
//! Calls with only numbers go directly from machine code to the library, see `jit.rs`. All others
//! come here. Every argument becomes one word of 64 bits, with texts, lists and structs copied to
//! where C can read them until the call is over. A small wrapper, made for each kind of function,
//! then puts the words where C expects them.
//!
//! A struct without an address travels differently on each system. Windows passes it in a register
//! if it fits, and otherwise its address. Linux cuts structs of up to 16 bytes into two registers
//! and copies larger ones to the stack; there, the word of a struct is always its address.

use crate::diag::{Diag, Span};
use crate::dll;
use crate::ir::{CFn, CSig, CType, Library, Node, Packed, Program};
use crate::jit;
use crate::runtime::{fail, Closure, Run, RunError, Value, Vm};
use crate::text::Text;
use crate::values::Fields;
use cranelift_codegen::ir::types::{F32, F64, I16, I32, I64, I8};
use cranelift_codegen::ir::{AbiParam, ArgumentPurpose, InstBuilder, MemFlagsData, Signature, StackSlotData, StackSlotKind, Type, Value as V};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::convert::Infallible;
use std::mem::MaybeUninit;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// The call into a library that is going on, so that a crash report can name it.
pub static CALLING: AtomicPtr<Node> = AtomicPtr::new(std::ptr::null_mut());

/// Changes it and gives the one before. This is quicker than `swap`, and only one thread runs a
/// program with libraries.
fn calling(node: *mut Node) -> *mut Node {
    let before = CALLING.load(Ordering::Relaxed);
    CALLING.store(node, Ordering::Relaxed);
    before
}

thread_local! {
    /// The program that callbacks belong to.
    static RUNNING: Cell<*mut Vm<'static>> = const { Cell::new(std::ptr::null_mut()) };
    static CALLBACKS: RefCell<Callbacks> = RefCell::default();
    static WRAPPERS: RefCell<HashMap<Form, Wrapper>> = RefCell::default();
}

/// Says that this program is running on this thread, until it is dropped.
pub struct Running(*mut Vm<'static>);

impl Running {
    pub fn new(vm: &mut Vm) -> Running {
        Running(RUNNING.replace((&raw mut *vm).cast()))
    }
}

/// Writes what the program on this thread has printed.
#[cfg(any(windows, target_os = "linux"))]
pub fn flush_running() {
    if let Some(vm) = unsafe { RUNNING.get().as_mut() } {
        vm.flush();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.set(self.0);
    }
}

// ---- types ----

/// How a value travels between functions: a whole number with its size and sign, or a float.
/// Addresses are whole numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Word {
    Int(u8, bool),
    F32,
    F64,
    /// The address of a struct with this size, which travels in one or two registers.
    /// `true` stands for one with floats.
    Parts(bool, Option<bool>),
    /// The address of a struct with this size, which is copied to the stack.
    Copied(u32),
}

/// Whether structs travel as Linux and others do it with processors by Intel and AMD.
const CUTS_STRUCTS: bool = cfg!(all(unix, target_arch = "x86_64"));

const ADDRESS: Word = Word::Int(8, false);

/// The parameters and the result of a function.
type Form = (Vec<Word>, Option<Word>);

impl Word {
    /// The word of a type that isn't a struct.
    pub fn of(c: &CType) -> Word {
        match c {
            CType::Int(size, signed) => Word::Int(*size, *signed),
            CType::F32 => Word::F32,
            CType::F64 => Word::F64,
            CType::Bool => Word::Int(1, false),
            _ => ADDRESS,
        }
    }

    pub fn register(self) -> Type {
        match self {
            Word::Int(1, _) => I8,
            Word::Int(2, _) => I16,
            Word::Int(4, _) => I32,
            Word::Int(..) | Word::Parts(..) | Word::Copied(_) => I64,
            Word::F32 => F32,
            Word::F64 => F64,
        }
    }

    /// How it is in a program with these structs.
    fn within(p: &Program, c: &CType) -> Word {
        let CType::Struct(_) = c else { return Word::of(c) };
        let size = size_of(p, c);
        if !CUTS_STRUCTS {
            return ADDRESS;
        }
        if size > 16 {
            return Word::Copied(size.next_multiple_of(8) as u32);
        }
        // Each half goes into a register for floats if it has nothing else in it.
        let mut floats = [true; 2];
        only_floats(p, c, 0, &mut floats);
        Word::Parts(floats[0], (size > 8).then_some(floats[1]))
    }

    /// The registers of a struct that is cut into parts.
    fn parts(self) -> impl Iterator<Item = Type> {
        let (a, b) = if let Word::Parts(a, b) = self { (Some(a), b) } else { (None, None) };
        a.into_iter().chain(b).map(|float| if float { F64 } else { I64 })
    }

    fn abi(self) -> AbiParam {
        let p = AbiParam::new(self.register());
        match self {
            Word::Int(1..=4, true) => p.sext(),
            Word::Int(1..=4, false) => p.uext(),
            _ => p,
        }
    }

    /// The value of a register as 64 bits.
    fn widen(self, b: &mut FunctionBuilder, v: V) -> V {
        match self {
            Word::Int(8, _) => v,
            Word::Int(_, true) => b.ins().sextend(I64, v),
            Word::Int(_, false) => b.ins().uextend(I64, v),
            Word::F32 => {
                let v = b.ins().bitcast(I32, MemFlagsData::new(), v);
                b.ins().uextend(I64, v)
            }
            Word::F64 => b.ins().bitcast(I64, MemFlagsData::new(), v),
            Word::Parts(..) | Word::Copied(_) => v,
        }
    }

    fn narrow(self, b: &mut FunctionBuilder, v: V) -> V {
        match self {
            Word::Int(8, _) => v,
            Word::Int(..) => b.ins().ireduce(self.register(), v),
            Word::F32 => {
                let v = b.ins().ireduce(I32, v);
                b.ins().bitcast(F32, MemFlagsData::new(), v)
            }
            Word::F64 => b.ins().bitcast(F64, MemFlagsData::new(), v),
            Word::Parts(..) | Word::Copied(_) => v,
        }
    }
}

/// Notes for both halves of a struct whether something else than floats is in them.
fn only_floats(p: &Program, c: &CType, at: usize, halves: &mut [bool; 2]) {
    match c {
        CType::Struct(id) => p.c_structs[id].fields.iter().for_each(|(c, offset)| only_floats(p, c, at + offset, halves)),
        CType::Array(item, count) => (0..*count).for_each(|i| only_floats(p, item, at + i * size_of(p, item), halves)),
        CType::F32 | CType::F64 => {}
        _ => halves[at / 8] = false,
    }
}

/// Structs whose parts don't all get a register are copied to the stack as a whole.
fn placed(params: &[Word]) -> Vec<Word> {
    let (mut whole, mut floats) = (6, 8);
    let place = |w: &Word| {
        let (mut a, mut b) = (whole, floats);
        let mut take = |float: bool| if float { b -= 1 } else { a -= 1 };
        match *w {
            Word::Copied(_) => return *w,
            Word::Int(..) => take(false),
            Word::F32 | Word::F64 => take(true),
            Word::Parts(first, second) => {
                take(first);
                second.into_iter().for_each(take);
                if a < 0 || b < 0 {
                    return Word::Copied(if second.is_some() { 16 } else { 8 });
                }
            }
        }
        (whole, floats) = (a.max(0), b.max(0));
        *w
    };
    params.iter().map(place).collect()
}

/// The way in which C calls such a function on this computer.
pub fn signature(module: &impl Module, params: impl Iterator<Item = Word>, ret: Option<Word>) -> Signature {
    let mut sig = module.make_signature();
    let abi = |w: Word| -> Vec<AbiParam> {
        match w {
            Word::Parts(..) => w.parts().map(AbiParam::new).collect(),
            Word::Copied(size) => vec![AbiParam::special(I64, ArgumentPurpose::StructArgument(size))],
            _ => vec![w.abi()],
        }
    };
    sig.params = params.flat_map(abi).collect();
    sig.returns = ret.into_iter().flat_map(abi).collect();
    sig
}

/// Size and alignment of everything but structs and arrays.
pub fn plain_size(c: &CType) -> (usize, usize) {
    let size = match c {
        CType::Int(size, _) => *size as usize,
        CType::Bool => 1,
        CType::F32 => 4,
        CType::Unit | CType::Struct(_) | CType::Array(..) => unreachable!("{c:?} has no size of its own"),
        _ => 8,
    };
    (size, size)
}

fn size_of(p: &Program, c: &CType) -> usize {
    match c {
        CType::Struct(id) => p.c_structs[id].size,
        CType::Array(item, count) => size_of(p, item) * count,
        c => plain_size(c).0,
    }
}

/// As it is written in a program.
pub fn show_type(c: &CType, name: &dyn Fn(usize) -> String) -> String {
    let show = |c: &CType| show_type(c, name);
    match c {
        CType::Int(size, signed) => format!("{}{}", if *signed { 'i' } else { 'u' }, *size as u32 * 8),
        CType::F32 => "f32".into(),
        CType::F64 => "f64".into(),
        CType::Bool => "bool".into(),
        CType::Ptr => "Ptr".into(),
        CType::Text { wide } => if *wide { "wstr" } else { "str" }.into(),
        CType::Data(Packed::Bytes) => "bytes".into(),
        CType::Data(Packed::Floats) => "floats".into(),
        CType::Items(c) => format!("[{}]", show(c)),
        CType::Struct(id) => name(*id),
        CType::Array(c, n) => format!("[{}; {n}]", show(c)),
        CType::Ref(c) => format!("ref {}", show(c)),
        CType::Opt(c) => format!("{}?", show(c)),
        CType::Fn(_) => "fn".into(),
        CType::Unit => "()".into(),
    }
}

fn bounds(size: u8, signed: bool) -> (i128, i128) {
    let bits = size as u32 * 8;
    if signed { (-(1 << (bits - 1)), (1 << (bits - 1)) - 1) } else { (0, (1 << bits) - 1) }
}

// ---- from Fire to C ----

/// Memory that C can use until the call is over. It is all zero at first.
struct Room {
    /// Enough for most calls. It is only cleared when it is used.
    first: [MaybeUninit<u128>; 24],
    used: usize,
    more: Vec<Vec<u128>>,
}

impl Room {
    fn new() -> Room {
        Room { first: [const { MaybeUninit::uninit() }; 24], used: 0, more: vec![] }
    }

    /// The room must stay where it is from now on.
    fn take(&mut self, size: usize) -> *mut u8 {
        let units = size.div_ceil(16).max(1);
        if let Some(part) = self.first.get_mut(self.used..self.used + units) {
            part.fill(MaybeUninit::new(0));
            self.used += units;
            return part.as_mut_ptr().cast();
        }
        self.more.push(vec![0; units]);
        self.more.last_mut().expect("just added").as_mut_ptr().cast()
    }
}

/// Turns values into what C expects.
struct Out<'a, 'p> {
    vm: &'a mut Vm<'p>,
    room: &'a mut Room,
    span: Span,
}

type Put<T> = Result<T, String>;

impl Out<'_, '_> {
    /// The value as an argument.
    fn word(&mut self, c: &CType, v: &Value) -> Put<u64> {
        Ok(match (c, v) {
            (CType::Int(size, signed), Value::Int(i)) => {
                let (low, high) = bounds(*size, *signed);
                if *size < 8 && !(low..=high).contains(&(*i as i128)) {
                    let mut msg = format!("{i} doesn't fit into `{}`, which goes from {low} to {high}", show_type(c, &|_| String::new()));
                    if !signed && *i < 0 {
                        msg.push_str(&format!("; if it can be negative in C, declare it as `i{}`", *size as u32 * 8));
                    }
                    return Err(msg);
                }
                *i as u64
            }
            (CType::F32, Value::Float(f)) => (*f as f32).to_bits() as u64,
            (CType::F64, Value::Float(f)) => f.to_bits(),
            (CType::Bool, Value::Bool(b)) => *b as u64,
            (CType::Ptr, Value::Struct(_, fields)) => match &fields[0] {
                Value::Int(i) => *i as u64,
                v => unreachable!("an address is a number, not {v:?}"),
            },
            (CType::Text { wide: false }, Value::Str(s)) => {
                if s.contains('\0') {
                    return Err("this text has a zero character inside, which would end it in C".into());
                }
                let at = self.room.take(s.len() + 1);
                unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), at, s.len()) };
                at as u64
            }
            (CType::Text { wide: true }, Value::Str(s)) => {
                if s.contains('\0') {
                    return Err("this text has a zero character inside, which would end it in C".into());
                }
                let units: Vec<u16> = s.encode_utf16().collect();
                let at = self.room.take((units.len() + 1) * 2);
                unsafe { std::ptr::copy_nonoverlapping(units.as_ptr().cast(), at, units.len() * 2) };
                at as u64
            }
            (CType::Data(_), Value::Bytes(b)) => b.as_ptr() as u64,
            (CType::Data(_), Value::Floats(f)) => f.as_ptr() as u64,
            (CType::Items(item), list) => {
                let size = size_of(self.vm.program(), item);
                let at = self.room.take(list.items().len() * size);
                self.put_all(item, size, list, at)?;
                at as u64
            }
            (CType::Struct(_), _) => {
                let size = size_of(self.vm.program(), c);
                let at = self.room.take(size);
                self.put(c, v, at)?;
                if fits_word(size) { unsafe { at.cast::<u64>().read() } } else { at as u64 }
            }
            (CType::Ref(inside), _) => {
                let at = self.room.take(size_of(self.vm.program(), inside));
                self.put(inside, v, at)?;
                at as u64
            }
            (CType::Opt(_), Value::None) => 0,
            (CType::Opt(inside), Value::Some(v)) => self.word(inside, v)?,
            (CType::Fn(sig), Value::Fn(f)) => callback(self.vm.program(), f, sig, self.span)?,
            (c, v) => unreachable!("the checker allows no {v:?} for {c:?}"),
        })
    }

    /// Writes the value into memory.
    fn put(&mut self, c: &CType, v: &Value, at: *mut u8) -> Put<()> {
        match (c, v) {
            (CType::Struct(id), Value::Struct(_, fields)) => {
                let p = self.vm.program();
                for (i, ((c, offset), v)) in p.c_structs[id].fields.iter().zip(fields.iter()).enumerate() {
                    self.put(c, v, unsafe { at.add(*offset) }).map_err(|e| {
                        let (name, names) = &p.structs[*id];
                        format!("`{}` in `{name}`: {e}", names[i])
                    })?;
                }
            }
            (CType::Array(item, count), _) => {
                let len = if let Value::Bytes(b) = v { b.len() } else { v.items().len() };
                if len > *count {
                    return Err(format!("C has room for {count} items here, not {len}"));
                }
                if let Value::Bytes(b) = v {
                    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), at, len) };
                } else {
                    self.put_all(item, size_of(self.vm.program(), item), v, at)?;
                }
            }
            _ => {
                let word = self.word(c, v)?.to_ne_bytes();
                let size = plain_size(c).0;
                unsafe { std::ptr::copy_nonoverlapping(word.as_ptr(), at, size) };
            }
        }
        Ok(())
    }

    fn put_all(&mut self, item: &CType, size: usize, list: &Value, at: *mut u8) -> Put<()> {
        for (i, v) in list.items().enumerate() {
            self.put(item, &v, unsafe { at.add(i * size) }).map_err(|e| format!("item {i}: {e}"))?;
        }
        Ok(())
    }

    /// The address of a value that C changes.
    fn change(&mut self, c: &CType, v: &mut Value) -> Put<u64> {
        Ok(match (c, v) {
            (CType::Data(_), Value::Bytes(b)) => Rc::make_mut(b).as_mut_ptr() as u64,
            (CType::Data(_), Value::Floats(f)) => Rc::make_mut(f).as_mut_ptr() as u64,
            (CType::Opt(inside), Value::Some(v)) => self.change(inside, Rc::make_mut(v))?,
            (c, v) => self.word(c, v)?,
        })
    }
}

/// Whether the word of a struct of this size is the struct itself, and not its address.
fn fits_word(size: usize) -> bool {
    !CUTS_STRUCTS && matches!(size, 1 | 2 | 4 | 8)
}

// ---- from C to Fire ----

/// Reads what C has written.
struct In<'p> {
    p: &'p Program,
}

impl In<'_> {
    /// The value of a word. An address that is NULL gives a value without anything in it, because
    /// C leaves many of them empty.
    fn word(&self, c: &CType, word: u64) -> Put<Value> {
        let text = |s: &str| Value::Str(Text::from(s));
        Ok(match c {
            CType::Int(size, signed) => Value::Int(match (size, signed) {
                (1, true) => word as i8 as i64,
                (2, true) => word as i16 as i64,
                (4, true) => word as i32 as i64,
                (1, false) => word as u8 as i64,
                (2, false) => word as u16 as i64,
                (4, false) => word as u32 as i64,
                _ => word as i64,
            }),
            CType::F32 => Value::Float(f32::from_bits(word as u32) as f64),
            CType::F64 => Value::Float(f64::from_bits(word)),
            CType::Bool => Value::Bool(word as u8 != 0),
            CType::Ptr => pointer(word),
            CType::Text { .. } if word == 0 => text(""),
            CType::Text { wide: false } => {
                let s = unsafe { std::ffi::CStr::from_ptr(word as *const _) };
                text(&s.to_string_lossy())
            }
            CType::Text { wide: true } => {
                let start = word as *const u16;
                let len = (0..).find(|i| unsafe { start.add(*i).read_unaligned() } == 0).expect("every text ends");
                let units: Vec<u16> = (0..len).map(|i| unsafe { start.add(i).read_unaligned() }).collect();
                text(&String::from_utf16_lossy(&units))
            }
            CType::Struct(_) => {
                let size = size_of(self.p, c);
                let own = &raw const word;
                self.get(c, if fits_word(size) { own.cast() } else { word as *const u8 })?
            }
            CType::Opt(_) if word == 0 => Value::None,
            CType::Opt(inside) => Value::Some(Rc::new(self.word(inside, word)?)),
            CType::Ref(_) | CType::Fn(_) if word == 0 => return Err("C gave NULL here; add a `?` to its type to allow that".into()),
            CType::Ref(inside) => self.get(inside, word as *const u8)?,
            CType::Fn(_) => own_function(word).ok_or("C put a function here that isn't one of Fire's; declare it as `Ptr`")?,
            CType::Unit => Value::Unit,
            CType::Data(_) | CType::Items(_) | CType::Array(..) => unreachable!("the checker allows no {c:?} here"),
        })
    }

    fn get(&self, c: &CType, at: *const u8) -> Put<Value> {
        Ok(match c {
            CType::Struct(id) => {
                let fields = &self.p.c_structs[id].fields;
                let all = Fields::make(fields.len(), |i| {
                    let (c, offset) = &fields[i];
                    self.get(c, unsafe { at.add(*offset) }).map_err(|e| {
                        let (name, names) = &self.p.structs[*id];
                        format!("`{}` in `{name}`: {e}", names[i])
                    })
                });
                Value::Struct(*id as u32, all?)
            }
            CType::Array(item, count) if **item == CType::Int(1, false) => {
                Value::Bytes(Rc::new(unsafe { std::slice::from_raw_parts(at, *count) }.to_vec()))
            }
            CType::Array(item, count) => self.get_all(item, *count, at)?,
            c => {
                let mut word = [0; 8];
                unsafe { std::ptr::copy_nonoverlapping(at, word.as_mut_ptr(), plain_size(c).0) };
                self.word(c, u64::from_ne_bytes(word))?
            }
        })
    }

    fn get_all(&self, item: &CType, count: usize, at: *const u8) -> Put<Value> {
        let size = size_of(self.p, item);
        Ok(Value::list((0..count).map(|i| self.get(item, unsafe { at.add(i * size) })).collect::<Put<_>>()?))
    }

    /// The new value of something that C could change.
    fn changed(&self, c: &CType, word: u64, old: Value) -> Put<Value> {
        Ok(match (c, &old) {
            // These were changed where they are.
            (CType::Data(_), _) | (CType::Opt(_), Value::None) => old,
            (CType::Opt(inside), Value::Some(_)) if matches!(**inside, CType::Data(_)) => old,
            (CType::Opt(inside), Value::Some(v)) => Value::Some(Rc::new(self.changed(inside, word, (**v).clone())?)),
            (CType::Items(item), list) => {
                let count = list.items().len();
                if count == 0 { old } else { self.get_all(item, count, word as *const u8)? }
            }
            (CType::Ref(inside), _) => self.get(inside, word as *const u8)?,
            (c, _) => unreachable!("the checker allows no `mut` for {c:?}"),
        })
    }
}

fn pointer(address: u64) -> Value {
    let Ok(fields) = Fields::make(1, |_| Ok::<_, Infallible>(Value::Int(address as i64)));
    Value::Struct(crate::check::POINTER as u32, fields)
}

/// A struct with zeros in it.
pub fn zero(p: &Program, id: usize) -> Value {
    let c = CType::Struct(id);
    let memory = vec![0u128; size_of(p, &c).div_ceil(16)];
    let v = In { p }.get(&c, memory.as_ptr().cast());
    v.expect("the checker makes sure that there can be zeros")
}

// ---- calls ----

fn error<T>(span: Span, msg: String, help: Option<String>) -> Run<T> {
    let mut diag = Diag::new(span, msg);
    diag.help = help;
    Err(Box::new(RunError { diag, trace: vec![] }))
}

/// The code of a function, which is looked up the first time.
fn address(library: &Library, f: &CFn) -> Run<*const u8> {
    let known = f.address.get();
    if !known.is_null() {
        return Ok(known);
    }
    match dll::function(library, &f.name) {
        Ok(p) => {
            let p = if f.sig.params.contains(&CType::F64) { counts_floats(p) } else { p };
            f.address.set(p);
            Ok(p)
        }
        Err((in_library, p)) => error(if in_library { library.span } else { f.span }, p.msg, Some(p.help)),
    }
}

/// Functions like `printf` want to know how many registers have floats in them, which the compiler
/// of a caller in C sees from the `...`. They begin with a test of that number, so only those get
/// a few instructions in front that say 8, the most there can be.
#[cfg(all(unix, target_arch = "x86_64"))]
fn counts_floats(f: *const u8) -> *const u8 {
    use std::os::unix::fs::FileExt;
    // `test al, al`
    const TEST: [u8; 2] = [0x84, 0xC0];
    let mut start = [0; 128];
    // Read like a file, this can't crash at the end of the code.
    let read = std::fs::File::open("/proc/self/mem").and_then(|m| m.read_at(&mut start, f as u64)).unwrap_or(0);
    if !start[..read].windows(2).any(|w| w == TEST) {
        return f;
    }
    // `mov r11, f`, `mov eax, 8` and `jmp r11`.
    let mut code = vec![0x49, 0xBB];
    code.extend((f as u64).to_le_bytes());
    code.extend([0xB8, 8, 0, 0, 0, 0x41, 0xFF, 0xE3]);
    jit::raw(&code)
}

#[cfg(not(all(unix, target_arch = "x86_64")))]
fn counts_floats(f: *const u8) -> *const u8 {
    f
}

pub fn call(vm: &mut Vm, node: &Node, service: usize, method: usize, args: &mut [Value]) -> Run<Value> {
    // Programs ask for the last error of the system with a call of its own, so nothing that is
    // done here may change it.
    let last = dll::last_error();
    let p = vm.program();
    let library = &p.libraries[&service];
    let f = &library.functions[method];
    let code = address(library, f)?;
    vm.flush_waiting();

    let sig = &f.sig;
    let mut out = Out { vm, room: &mut Room::new(), span: node.span };
    // A struct that isn't a word is written to memory of the caller. Either C does it, which then
    // gets the address first, or the wrapper with what came back in registers.
    let hidden = match &sig.ret {
        c @ CType::Struct(_) if !fits_word(size_of(p, c)) => Some(out.room.take(size_of(p, c))),
        _ => None,
    };
    let first = hidden.is_some() as usize;
    let count = first + sig.params.len();
    let words = unsafe { std::slice::from_raw_parts_mut(out.room.take(count * 8).cast::<u64>(), count) };
    if let Some(at) = hidden {
        words[0] = at as u64;
    }
    for (i, (c, v)) in sig.params.iter().zip(args.iter_mut()).enumerate() {
        let word = if f.outs.contains(&i) { out.change(c, v) } else { out.word(c, v) };
        match word {
            Ok(w) => words[first + i] = w,
            Err(e) => return fail(node.span, format!("`{}` of `{}.{}`: {e}", f.params[i], library.service, f.name)),
        }
    }
    let run = f.wrapper.get().unwrap_or_else(|| {
        let ret = if sig.ret == CType::Unit { None } else { Some(Word::within(p, &sig.ret)) };
        let in_registers = matches!(ret, Some(Word::Parts(..)));
        let first = (hidden.is_some() && !in_registers).then_some(ADDRESS);
        let kinds = first.into_iter().chain(sig.params.iter().map(|c| Word::within(p, c)));
        let run = wrapper(kinds.collect(), if hidden.is_some() && !in_registers { None } else { ret });
        f.wrapper.set(Some(run));
        run
    });

    let vm: *mut Vm = out.vm;
    let before = calling((node as *const Node).cast_mut());
    dll::set_last_error(last);
    let word = unsafe { run(words.as_ptr(), code) };
    CALLING.store(before, Ordering::Relaxed);
    if let Some(e) = unsafe { (*vm).take_error() } {
        return Err(e);
    }

    let from = In { p };
    let failed = |what: &str, e: String| fail(node.span, format!("{what} `{}.{}`: {e}", library.service, f.name));
    let result = match (&sig.ret, hidden) {
        (CType::Ptr | CType::Text { .. }, _) if word == 0 => return null(node, library, f),
        (c, Some(at)) => from.get(c, at),
        (c, None) => from.word(c, word),
    };
    let result = match result {
        Ok(v) => v,
        Err(e) => return failed("the result of", e),
    };
    let Some(id) = f.results else { return Ok(result) };
    let mut result = (sig.ret != CType::Unit).then_some(result);
    let before = result.is_some() as usize;
    let all = Fields::make(before + f.outs.len(), |k| {
        if let Some(v) = result.take() {
            return Ok(v);
        }
        let i = f.outs[k - before];
        let old = std::mem::replace(&mut args[i], Value::Unit);
        from.changed(&sig.params[i], words[first + i], old).map_err(|e| (i, e))
    });
    match all {
        Ok(fields) => Ok(Value::Struct(id as u32, fields)),
        Err((i, e)) => failed(&format!("`{}` from", f.params[i]), e),
    }
}

/// The error for a function that returned nothing although its declaration says otherwise.
pub fn null<T>(node: &Node, library: &Library, f: &CFn) -> Run<T> {
    let ty = show_type(&f.sig.ret, &|_| String::new());
    error(
        node.span,
        format!("`{}.{}` returned NULL, which often means that it failed", library.service, f.name),
        Some(format!("declare it with `-> {ty}?` and handle `none`")),
    )
}

pub type Wrapper = unsafe extern "C" fn(*const u64, *const u8) -> u64;

/// A function that takes the words and the address of the real function, and calls it.
fn wrapper(params: Vec<Word>, ret: Option<Word>) -> Wrapper {
    let form = (params, ret);
    if let Some(w) = WRAPPERS.with_borrow(|all| all.get(&form).copied()) {
        return w;
    }
    let mut code = jit::Small::new();
    let mut sig = code.module.make_signature();
    sig.params = vec![AbiParam::new(I64); 2];
    sig.returns = vec![AbiParam::new(I64)];
    let words = placed(&form.0);
    // The first word is then the address for the result, which C doesn't get.
    let result = form.1.filter(|w| matches!(w, Word::Parts(..)));
    let before = result.is_some() as i32;
    let callee = signature(&code.module, words.iter().copied(), form.1);
    let id = code.add(sig, |b| {
        let start = b.create_block();
        b.append_block_params_for_function_params(start);
        b.switch_to_block(start);
        let (at, f) = (b.block_params(start)[0], b.block_params(start)[1]);
        let mut args: Vec<V> = vec![];
        for (i, w) in words.iter().enumerate() {
            let v = b.ins().load(w.register(), MemFlagsData::trusted(), at, (before + i as i32) * 8);
            match w {
                // There is room for whole registers, see `Room`.
                Word::Parts(..) => args.extend(w.parts().zip([0, 8]).map(|(r, k)| b.ins().load(r, MemFlagsData::trusted(), v, k))),
                _ => args.push(v),
            }
        }
        let callee = b.import_signature(callee);
        let call = b.ins().call_indirect(callee, f, &args);
        let result = match form.1 {
            Some(Word::Parts(..)) => {
                let to = b.ins().load(I64, MemFlagsData::trusted(), at, 0);
                for (v, k) in b.inst_results(call).to_vec().into_iter().zip([0, 8]) {
                    b.ins().store(MemFlagsData::trusted(), v, to, k);
                }
                to
            }
            Some(w) => {
                let v = b.inst_results(call)[0];
                w.widen(b, v)
            }
            None => b.ins().iconst(I64, 0),
        };
        b.ins().return_(&[result]);
    });
    let w = code.finish(&[id])[0];
    // The signature above.
    let w: Wrapper = unsafe { std::mem::transmute(w) };
    WRAPPERS.with_borrow_mut(|all| all.insert(form, w));
    w
}

// ---- callbacks ----

/// Function values that C knows by an address. C can keep an address for as long as it likes, so
/// they stay until the program ends.
#[derive(Default)]
struct Callbacks {
    /// By number.
    all: Vec<Option<Callback>>,
    /// The numbers of those with this hash.
    known: HashMap<u64, Vec<usize>>,
    /// Addresses that don't belong to a function value yet, with their numbers.
    free: HashMap<Form, Vec<(usize, u64)>>,
    used: usize,
}

struct Callback {
    f: Rc<Closure>,
    sig: Rc<CSig>,
    span: Span,
    address: u64,
}

/// Programs that need more than this make a new function value for every call.
const MAX_CALLBACKS: usize = if cfg!(debug_assertions) { 2_000 } else { 20_000 };

/// An address that C can call.
fn callback(p: &Program, f: &Rc<Closure>, sig: &Rc<CSig>, span: Span) -> Put<u64> {
    let hash = f.hash();
    let known = |c: &Callbacks| {
        let same = c.known.get(&hash)?.iter().filter_map(|i| c.all[*i].as_ref());
        same.into_iter().find(|c| c.f.is_same(f) && c.sig == *sig).map(|c| c.address)
    };
    if let Some(a) = CALLBACKS.with_borrow(known) {
        return Ok(a);
    }
    let ret = if sig.ret == CType::Unit { None } else { Some(Word::of(&sig.ret)) };
    let form: Form = (sig.params.iter().map(|c| Word::within(p, c)).collect(), ret);
    CALLBACKS.with_borrow_mut(|c| {
        if c.used >= MAX_CALLBACKS {
            return Err("too many function values were given to C, which may still use them all; make this one once, before the loop".into());
        }
        let free = c.free.entry(form.clone()).or_default();
        if free.is_empty() {
            // More each time, because making memory for code takes longer than the code itself.
            let (first, count) = (c.all.len(), c.all.len().clamp(4, 256));
            c.all.resize_with(first + count, || None);
            free.extend(make_callbacks(&form, first, count).into_iter().enumerate().map(|(i, a)| (first + i, a)));
        }
        let (number, address) = free.pop().expect("just made");
        c.all[number] = Some(Callback { f: f.clone(), sig: sig.clone(), span, address });
        c.known.entry(hash).or_default().push(number);
        c.used += 1;
        Ok(address)
    })
}

/// The function value behind an address.
fn own_function(address: u64) -> Option<Value> {
    CALLBACKS.with_borrow(|c| c.all.iter().flatten().find(|c| c.address == address).map(|c| Value::Fn(c.f.clone())))
}

/// Functions for C that call `called_back` with their number and arguments.
fn make_callbacks(form: &Form, first: usize, count: usize) -> Vec<u64> {
    let mut code = jit::Small::new();
    let mut ids = Vec::new();
    let words = placed(&form.0);
    for number in first..first + count {
        let sig = signature(&code.module, words.iter().copied(), form.1);
        let mut inner = code.module.make_signature();
        inner.params = vec![AbiParam::new(I64); 2];
        inner.returns = vec![AbiParam::new(I64)];
        ids.push(code.add(sig, |b| {
            let start = b.create_block();
            b.append_block_params_for_function_params(start);
            b.switch_to_block(start);
            let mut params = b.block_params(start).to_vec().into_iter();
            let room = |b: &mut FunctionBuilder, words: usize| {
                b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, words.max(1) as u32 * 8, 3))
            };
            let slot = room(b, words.len());
            for (i, w) in words.iter().enumerate() {
                let v = if let Word::Parts(..) = w {
                    let whole = room(b, 2);
                    for (_, k) in w.parts().zip([0, 8]) {
                        let part = params.next().expect("one for each part");
                        b.ins().stack_store(I64, part, whole, k);
                    }
                    b.ins().stack_addr(I64, whole, 0)
                } else {
                    let v = params.next().expect("one for each word");
                    w.widen(b, v)
                };
                b.ins().stack_store(I64, v, slot, i as i32 * 8);
            }
            let words = b.ins().stack_addr(I64, slot, 0);
            let number = b.ins().iconst(I64, number as i64);
            let f = b.ins().iconst(I64, called_back as *const u8 as i64);
            let inner = b.import_signature(inner);
            let call = b.ins().call_indirect(inner, f, &[number, words]);
            let v = b.inst_results(call)[0];
            match form.1 {
                Some(w) => {
                    let v = w.narrow(b, v);
                    b.ins().return_(&[v]);
                }
                None => {
                    b.ins().return_(&[]);
                }
            }
        }));
    }
    code.finish(&ids).into_iter().map(|p| p as u64).collect()
}

/// What C really calls. After an error it returns 0 until the call from Fire is over, which then
/// fails with this error.
unsafe extern "C" fn called_back(number: usize, words: *const u64) -> u64 {
    let vm = RUNNING.get();
    if vm.is_null() {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            eprintln!("warning: a library called a function of this program from a thread of its own, which Fire can't do. The call gave 0");
        }
        return 0;
    }
    let vm = &mut *vm;
    if vm.has_error() {
        return 0;
    }
    let found = CALLBACKS.with_borrow(|c| {
        let c = c.all[number].as_ref().expect("C only knows the ones that are in use");
        (c.f.clone(), c.sig.clone(), c.span)
    });
    let (f, sig, span) = found;
    let from = In { p: vm.program() };
    let before = calling(std::ptr::null_mut());
    let count = sig.params.len();
    let (mut few, mut many) = ([const { Value::Unit }; 6], vec![]);
    let args = if count <= few.len() {
        &mut few[..count]
    } else {
        many.resize(count, Value::Unit);
        &mut many[..]
    };
    let mut read = || -> Put<()> {
        for (i, c) in sig.params.iter().enumerate() {
            args[i] = from.word(c, unsafe { *words.add(i) })?;
        }
        Ok(())
    };
    let result = match read() {
        Ok(()) => vm.call_closure(&Value::Fn(f), args, span),
        Err(e) => fail(span, e),
    };
    let result = result.and_then(|v| {
        let mut out = Out { vm: &mut *vm, room: &mut Room::new(), span };
        if sig.ret == CType::Unit { Ok(0) } else { out.word(&sig.ret, &v).or_else(|e| fail(span, format!("the result of this function: {e}"))) }
    });
    CALLING.store(before, Ordering::Relaxed);
    result.unwrap_or_else(|e| {
        vm.set_error(e);
        0
    })
}
