//! Says which function was running when a library in another language crashes.
//!
//! Windows looks for something that handles a crash by going back through all calls, so it has to
//! know the frames of machine code that was made in memory. `Table` tells it. If nothing inside
//! the library handles the crash, the search comes to the machine code that called it, and that
//! reports it.
//!
//! Linux sends a signal instead, which needs none of that.

use cranelift_codegen::Context;
use cranelift_jit::JITModule;
use cranelift_module::FuncId;
#[cfg(all(windows, target_arch = "x86_64"))]
use cranelift_module::Module;

/// What Windows needs to know about functions that were made in memory.
#[derive(Default)]
pub struct Table {
    /// The function, the size of its code and how its frame looks.
    #[cfg(all(windows, target_arch = "x86_64"))]
    functions: Vec<(FuncId, u32, Vec<u8>)>,
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
impl Table {
    pub fn note(&mut self, _: &JITModule, _: FuncId, _: &Context) {}
    pub fn place(&mut self, _: &mut JITModule) -> Option<FuncId> {
        None
    }
    pub fn register(self, _: &JITModule, _: Option<FuncId>) {}
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl Table {
    /// Remembers a function that was just compiled.
    pub fn note(&mut self, module: &JITModule, id: FuncId, ctx: &Context) {
        use cranelift_codegen::isa::unwind::UnwindInfo;
        let code = ctx.compiled_code().expect("it was just compiled");
        if let Ok(Some(UnwindInfo::WindowsX64(info))) = code.create_unwind_info(module.isa()) {
            let mut bytes = vec![0; info.emit_size()];
            info.emit(&mut bytes);
            // It handles crashes, with the function whose place follows.
            const HANDLES: u8 = 1 << 3;
            bytes[0] |= HANDLES;
            bytes.extend([0; 4]);
            self.functions.push((id, code.code_info().total_size, bytes));
        }
    }

    /// Puts the frames next to the code, because Windows wants them close to it.
    pub fn place(&mut self, module: &mut JITModule) -> Option<FuncId> {
        let mut all: Vec<u8> = self.functions.iter().flat_map(|f| &f.2).copied().collect();
        // Handlers have to be close too, so a jump leads to the real one:
        // `mov rax, handler` and `jmp rax`.
        all.extend([0x48, 0xB8]);
        all.extend((handler::passed as *const u8 as u64).to_le_bytes());
        all.extend([0xFF, 0xE0]);
        let id = module.declare_anonymous_function(&module.make_signature()).ok()?;
        module.define_function_bytes(id, 8, &all, &[]).ok()?;
        Some(id)
    }

    /// After the code has got its final place.
    pub fn register(self, module: &JITModule, frames: Option<FuncId>) {
        #[repr(C)]
        struct Entry {
            start: u32,
            end: u32,
            frame: u32,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn RtlAddFunctionTable(table: *const Entry, count: u32, base: u64) -> u8;
            fn VirtualProtect(at: u64, size: usize, access: u32, old: *mut u32) -> i32;
        }
        let Some(frames) = frames else { return };
        let place = |id| module.get_finalized_function(id) as u64;
        let first = place(frames);
        // Functions can start at any byte, but the distance to a frame must be a multiple of 4: Windows
        // takes an odd one for the place of another entry, and then looks for it without an end.
        let base = self.functions.iter().map(|f| place(f.0)).fold(first, u64::min) & !15;
        let near = |a: u64| u32::try_from(a - base).ok();
        let size: usize = self.functions.iter().map(|f| f.2.len()).sum();
        let Some(jump) = near(first + size as u64) else { return };

        // Only now is it known where the handler is, but the memory is closed already.
        const OPEN: u32 = 0x40;
        let mut access = 0;
        if unsafe { VirtualProtect(first, size, OPEN, &mut access) } == 0 {
            return;
        }
        let mut entries = Vec::new();
        let mut frame = first;
        for (id, size, bytes) in &self.functions {
            let next = frame + bytes.len() as u64;
            unsafe { ((next - 4) as *mut u32).write(jump) };
            if let (Some(start), Some(frame)) = (near(place(*id)), near(frame)) {
                entries.push(Entry { start, end: start.saturating_add(*size), frame });
            }
            frame = next;
        }
        unsafe { VirtualProtect(first, size, access, &mut access) };
        entries.sort_by_key(|e| e.start);
        // The code stays until the end, and so must this.
        let entries = Vec::leak(entries);
        unsafe { RtlAddFunctionTable(entries.as_ptr(), entries.len() as u32, base) };
    }
}

/// Shows which function crashed.
#[cfg(any(windows, target_os = "linux"))]
mod report {
    use crate::diag::{Diag, Sources};
    use crate::foreign::{flush_running, CALLING};
    use crate::ir::{Kind, Program};
    use std::sync::atomic::{AtomicPtr, Ordering};

    static PROGRAM: AtomicPtr<Program> = AtomicPtr::new(std::ptr::null_mut());
    static SOURCES: AtomicPtr<Sources> = AtomicPtr::new(std::ptr::null_mut());

    pub const STACK: &str = "it used up the stack";
    pub const STACK_HELP: &str = "look for a function in it that calls itself without an end, or for very large variables";
    pub const EXCEPTION_HELP: &str = "catch it inside the library and return a number instead";

    pub fn remember(p: &Program, sources: &Sources) {
        PROGRAM.store((&raw const *p).cast_mut(), Ordering::Relaxed);
        SOURCES.store((&raw const *sources).cast_mut(), Ordering::Relaxed);
    }

    /// What a library did wrong with an address.
    pub fn access(did: &str, address: usize) -> String {
        let place = match address {
            0 => "at NULL".to_string(),
            a if a < 0x1_0000 => format!("right after NULL (at {a}), like a field of a struct that isn't there"),
            usize::MAX => "at an impossible address".to_string(),
            a => format!("at {a:#x}, which isn't its own"),
        };
        format!("it tried to {did} memory {place}")
    }

    /// Whether a library was running, which is then named in an error. After that the program must end.
    pub unsafe fn tell(why: &str, help: Option<&str>) -> bool {
        let node = CALLING.load(Ordering::Relaxed);
        let (Some(node), Some(p), Some(sources)) =
            (node.as_ref(), PROGRAM.load(Ordering::Relaxed).as_ref(), SOURCES.load(Ordering::Relaxed).as_ref())
        else {
            return false;
        };
        let Kind::CallService(service, method, _) = &node.kind else { return false };
        let library = &p.libraries[service];
        let f = &library.functions[*method];
        let help = help.map_or_else(
            || {
                format!(
                    "compare `{}` at {} with the documentation: how many parameters there are, their order and sizes, and what must not be NULL",
                    f.name,
                    sources.location(f.span)
                )
            },
            str::to_string,
        );
        flush_running();
        let msg = format!("`{}` of the library `{}` crashed: {why}", f.name, library.name);
        let text = sources.render(&Diag::new(node.span, msg).help(help));
        eprint!("{text}");
        crate::window::show_error(&text);
        true
    }
}

#[cfg(windows)]
mod handler {
    use super::report::{self, EXCEPTION_HELP, STACK, STACK_HELP};
    use crate::diag::Sources;
    use crate::ir::Program;
    use std::sync::Once;

    #[repr(C)]
    pub struct Record {
        code: u32,
        flags: u32,
        next: *const Record,
        address: usize,
        count: u32,
        more: [usize; 15],
    }

    #[repr(C)]
    struct Pointers {
        record: *const Record,
        registers: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(f: unsafe extern "system" fn(*const Pointers) -> i32) -> usize;
        fn AddVectoredExceptionHandler(first: u32, f: unsafe extern "system" fn(*const Pointers) -> i32) -> usize;
        fn TerminateProcess(process: isize, code: u32) -> i32;
    }

    /// Both must stay as long as the program runs.
    pub fn watch(p: &Program, sources: &Sources) {
        report::remember(p, sources);
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            SetUnhandledExceptionFilter(nothing_else);
            AddVectoredExceptionHandler(1, at_once);
        });
    }

    const NOT_MINE: i32 = 0;
    const STACK_OVERFLOW: u32 = 0xC000_00FD;

    /// Nothing handled a crash, which can also be on a thread that belongs to a library.
    unsafe extern "system" fn nothing_else(what: *const Pointers) -> i32 {
        report(&*(*what).record);
        NOT_MINE
    }

    /// Sees every crash first. Nothing inside a library handles a full stack, and later there
    /// would be too little of it left.
    unsafe extern "system" fn at_once(what: *const Pointers) -> i32 {
        let record = &*(*what).record;
        if record.code == STACK_OVERFLOW {
            report(record);
        }
        NOT_MINE
    }

    /// Nothing inside the library that machine code called handled a crash. The other parameters
    /// say where.
    pub unsafe extern "system" fn passed(record: *const Record, _: usize, _: usize, _: usize) -> i32 {
        const SEARCH_ON: i32 = 1;
        // Smaller codes are only messages.
        const ERROR: u32 = 0xC000_0000;
        if (*record).code >= ERROR {
            report(&*record);
        }
        SEARCH_ON
    }

    /// Ends the program with an error if a library was running.
    unsafe fn report(record: &Record) {
        const THIS_PROCESS: isize = -1;
        const EXCEPTION: u32 = 0xE06D_7363;
        let why = match record.code {
            0xC000_0005 => {
                let did = match record.more[0] {
                    0 => "read",
                    1 => "write",
                    _ => "run",
                };
                report::access(did, record.more[1])
            }
            0xC000_0094 => "it divided by zero".to_string(),
            0xC000_001D => "it ran something that isn't code".to_string(),
            STACK_OVERFLOW => STACK.to_string(),
            EXCEPTION => "it threw an exception of C++ that nothing caught".to_string(),
            code => format!("Windows gave the code {code:#x}"),
        };
        let help = match record.code {
            EXCEPTION => Some(EXCEPTION_HELP),
            STACK_OVERFLOW => Some(STACK_HELP),
            _ => None,
        };
        if report::tell(&why, help) {
            // Nothing else may run now, because the memory of the program can be damaged.
            TerminateProcess(THIS_PROCESS, 1);
        }
    }
}

#[cfg(target_os = "linux")]
mod handler {
    use super::report::{self, EXCEPTION_HELP, STACK, STACK_HELP};
    use crate::diag::Sources;
    use crate::ir::Program;
    use libc::{c_int, c_void, siginfo_t, SIGABRT, SIGBUS, SIGFPE, SIGILL, SIGSEGV};
    use std::mem::zeroed;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Once, OnceLock};

    const SIGNALS: [c_int; 5] = [SIGSEGV, SIGBUS, SIGFPE, SIGILL, SIGABRT];
    /// What handled them before. Rust does something for its own threads.
    static BEFORE: OnceLock<[libc::sigaction; 5]> = OnceLock::new();
    /// Where the stack of the program ends.
    static STACK_END: AtomicUsize = AtomicUsize::new(0);

    /// Both must stay as long as the program runs.
    pub fn watch(p: &Program, sources: &Sources) {
        report::remember(p, sources);
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            // The report needs a stack of its own, because the normal one can be full.
            const ROOM: usize = 1 << 18;
            let room = Vec::leak(vec![0u8; ROOM]);
            libc::sigaltstack(&libc::stack_t { ss_sp: room.as_mut_ptr().cast(), ss_flags: 0, ss_size: ROOM }, null_mut());
            let mut about: libc::pthread_attr_t = zeroed();
            if libc::pthread_getattr_np(libc::pthread_self(), &mut about) == 0 {
                let (mut end, mut size) = (null_mut(), 0);
                libc::pthread_attr_getstack(&about, &mut end, &mut size);
                libc::pthread_attr_destroy(&mut about);
                STACK_END.store(end as usize, Ordering::Relaxed);
            }
            let mut own: libc::sigaction = zeroed();
            own.sa_sigaction = crashed as extern "C" fn(c_int, *mut siginfo_t, *mut c_void) as usize;
            own.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            let before = SIGNALS.map(|s| {
                let mut before = zeroed();
                libc::sigaction(s, null_mut(), &mut before);
                before
            });
            let _ = BEFORE.set(before);
            for s in SIGNALS {
                libc::sigaction(s, &own, null_mut());
            }
        });
    }

    extern "C" fn crashed(signal: c_int, info: *mut siginfo_t, registers: *mut c_void) {
        unsafe {
            let (why, help) = reason(signal, &*info, registers);
            if report::tell(&why, help) {
                // Nothing else may run now, because the memory of the program can be damaged.
                libc::_exit(1);
            }
            // It wasn't in a library. The same happens again after this, and then the other one gets it.
            if let (Some(before), Some(i)) = (BEFORE.get(), SIGNALS.iter().position(|s| *s == signal)) {
                libc::sigaction(signal, &before[i], null_mut());
                let was_sent = (*info).si_code <= 0;
                if was_sent && signal != SIGABRT {
                    libc::raise(signal);
                }
            }
        }
    }

    unsafe fn reason(signal: c_int, info: &siginfo_t, registers: *mut c_void) -> (String, Option<&'static str>) {
        const DIVIDED: c_int = 1;
        // The processor doesn't say which address it was when no program can have it.
        const NO_ADDRESS: c_int = 0x80;
        const PAST_FILE: c_int = 2;
        let address = info.si_addr() as usize;
        let why = match signal {
            SIGSEGV if info.si_code == NO_ADDRESS => report::access("use", usize::MAX),
            SIGBUS if info.si_code == PAST_FILE => "it used a file in memory after its end".to_string(),
            SIGSEGV | SIGBUS => {
                let end = STACK_END.load(Ordering::Relaxed);
                const NEAR: usize = 1 << 24;
                if (end.saturating_sub(NEAR)..end.saturating_add(4096)).contains(&address) {
                    return (STACK.to_string(), Some(STACK_HELP));
                }
                report::access(did(address, registers), address)
            }
            SIGFPE if info.si_code == DIVIDED => "it divided by zero".to_string(),
            SIGFPE => "it calculated something impossible".to_string(),
            SIGILL => "it ran something that isn't code, or code for a newer processor".to_string(),
            _ => {
                let why = "it gave up, for example because nothing caught an exception of C++ or a panic of Rust";
                return (why.to_string(), Some(EXCEPTION_HELP));
            }
        };
        (why, None)
    }

    #[cfg(target_arch = "x86_64")]
    unsafe fn did(address: usize, registers: *mut c_void) -> &'static str {
        const WROTE: i64 = 2;
        let all = &(*registers.cast::<libc::ucontext_t>()).uc_mcontext.gregs;
        if all[libc::REG_RIP as usize] as usize == address {
            "run"
        } else if all[libc::REG_ERR as usize] & WROTE != 0 {
            "write"
        } else {
            "read"
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    unsafe fn did(_: usize, _: *mut c_void) -> &'static str {
        "use"
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub use handler::watch;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn watch(_: &crate::ir::Program, _: &crate::diag::Sources) {}
