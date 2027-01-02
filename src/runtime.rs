//! What machine code needs while it runs: values, services, and helpers for everything that is
//! more than a few instructions. The checker guarantees the types, so a wrong one is a bug in Fire.

use crate::ast::BinOp;
use crate::check::{service_bit, LIBRARIES, REAL_SERVICES};
use crate::crypto;
use crate::database::{self, Database};
use crate::diag::{Diag, Span};
use crate::foreign;
use crate::ir::*;
use crate::json::{self, Shape};
use crate::values::{Fields, Key, Map};
use crate::web::{self, Request, Response};
use crate::matrix::{self, Matrix};
use crate::parallel::{self, Pool};
use crate::rows::Rows;
use crate::system;
use crate::text::{Short, Text};
use crate::{desktop, window};
use crate::bytes;
use std::alloc::Layout;
use std::borrow::Cow;
use std::cell::{OnceCell, UnsafeCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{BufRead, IsTerminal, Write};
use std::rc::{Rc, Weak};
use std::sync::mpsc::{Receiver, RecvTimeoutError};

/// Values are copied on assignment. Lists and structs share memory until one copy changes.
///
/// Machine code reads and writes these directly, so `jit.rs` depends on this layout: `repr(u8)`
/// puts the tag first, the numbers and pointers at byte 8 and a variant's index at byte 2.
/// Everything from `Str` on is a pointer to a counted allocation.
#[derive(Debug)]
#[repr(u8)]
pub enum Value {
    Int(i64) = 0,
    Float(f64) = 1,
    Bool(bool) = 2,
    Unit = 3,
    None = 4,
    Str(Text) = 5,
    Some(Rc<Value>) = 6,
    List(Rc<Vec<Value>>) = 7,
    Map(Rc<Map>) = 8,
    Fn(Rc<Closure>) = 9,
    Struct(u32, Fields) = 10,
    /// The variant's index, then the enum.
    Variant(u16, u32, Fields) = 11,
    Bytes(Rc<Vec<u8>>) = 12,
    Floats(Rc<Vec<f64>>) = 13,
    // Lists of `int`, `float` and `bool` are always one of these. Only an empty one can also be a
    // `List`, because `[]` doesn't always know its type.
    Ints(Rc<Vec<i64>>) = 14,
    Reals(Rc<Vec<f64>>) = 15,
    Bools(Rc<Vec<bool>>) = 16,
    /// The same for structs with only a few numbers and bools.
    Rows(Rc<Rows>) = 17,
}

impl Clone for Value {
    #[inline]
    fn clone(&self) -> Value {
        match self {
            // Most values in long lists are like this, and copying their bits is the fastest way.
            v if !v.has_pointer() => unsafe { std::ptr::read(v) },
            Value::Str(s) => Value::Str(s.clone()),
            Value::Some(v) => Value::Some(v.clone()),
            Value::List(l) => Value::List(l.clone()),
            Value::Map(m) => Value::Map(m.clone()),
            Value::Fn(f) => Value::Fn(f.clone()),
            Value::Struct(id, f) => Value::Struct(*id, f.clone()),
            Value::Variant(i, id, f) => Value::Variant(*i, *id, f.clone()),
            Value::Bytes(b) => Value::Bytes(b.clone()),
            Value::Floats(f) => Value::Floats(f.clone()),
            Value::Ints(l) => Value::Ints(l.clone()),
            Value::Reals(l) => Value::Reals(l.clone()),
            Value::Bools(l) => Value::Bools(l.clone()),
            Value::Rows(l) => Value::Rows(l.clone()),
            Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Unit | Value::None => unreachable!("copied above"),
        }
    }
}

impl Value {
    #[inline]
    fn has_pointer(&self) -> bool {
        !matches!(self, Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Unit | Value::None)
    }

    fn take(&mut self) -> Value {
        std::mem::replace(self, Value::Unit)
    }

    /// A list, kept in the way its items need. All of them have the same type.
    pub fn list(items: Vec<Value>) -> Value {
        macro_rules! pack {
            ($kind:ident, $item:ident) => {
                Value::$kind(Rc::new(items.iter().map(|v| match v {
                    Value::$item(x) => *x,
                    v => unreachable!("a list has items of one type, but there is {v:?}"),
                }).collect()))
            };
        }
        match items.first() {
            Some(Value::Int(_)) => pack!(Ints, Int),
            Some(Value::Float(_)) => pack!(Reals, Float),
            Some(Value::Bool(_)) => pack!(Bools, Bool),
            Some(v @ Value::Struct(..)) => match Flat::of(v) {
                Some(flat) => {
                    let mut rows = Rows::with_capacity(flat, items.len());
                    items.iter().for_each(|v| rows.push(v));
                    Value::Rows(Rc::new(rows))
                }
                None => Value::List(Rc::new(items)),
            },
            _ => Value::List(Rc::new(items)),
        }
    }

    /// The items of any list.
    pub fn items(&self) -> Items<'_> {
        match self {
            Value::List(l) => Items::Values(l.iter()),
            Value::Ints(l) => Items::Ints(l.iter()),
            Value::Reals(l) => Items::Reals(l.iter()),
            Value::Bools(l) => Items::Bools(l.iter()),
            Value::Rows(l) => Items::Rows(l, 0),
            v => unreachable!("expected a list, got {v:?}"),
        }
    }

    /// The items of any list, as values.
    pub fn unpacked(&self) -> Cow<'_, [Value]> {
        match self {
            Value::List(l) => Cow::Borrowed(l),
            v => Cow::Owned(v.items().collect()),
        }
    }

    fn is_empty_list(&self) -> bool {
        matches!(self, Value::List(l) if l.is_empty())
    }
}

pub enum Items<'a> {
    Values(std::slice::Iter<'a, Value>),
    Ints(std::slice::Iter<'a, i64>),
    Reals(std::slice::Iter<'a, f64>),
    Bools(std::slice::Iter<'a, bool>),
    /// With the position of the next one.
    Rows(&'a Rows, usize),
}

impl ExactSizeIterator for Items<'_> {}

impl Iterator for Items<'_> {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        match self {
            Items::Values(l) => l.next().cloned(),
            Items::Ints(l) => l.next().map(|i| Value::Int(*i)),
            Items::Reals(l) => l.next().map(|f| Value::Float(*f)),
            Items::Bools(l) => l.next().map(|b| Value::Bool(*b)),
            Items::Rows(l, i) => (*i < l.len()).then(|| {
                *i += 1;
                l.get(*i - 1)
            }),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Items::Values(l) => l.size_hint(),
            Items::Ints(l) => l.size_hint(),
            Items::Reals(l) => l.size_hint(),
            Items::Bools(l) => l.size_hint(),
            Items::Rows(l, i) => (l.len() - i, Some(l.len() - i)),
        }
    }
}

/// A function value with its copied variables and the services it can use.
pub struct Closure {
    pub func: Rc<Func>,
    pub captured: Vec<(usize, Value)>,
    env: Env,
}

impl Closure {
    /// Whether both do the same, as far as that is quick to see.
    pub fn is_same(&self, other: &Closure) -> bool {
        self.marks().eq(other.marks())
    }

    /// The same for function values that are the same.
    pub fn hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.marks().for_each(|m| m.hash(&mut h));
        h.finish()
    }

    /// The code, the services and the variables from outside: their numbers, or places in memory.
    fn marks(&self) -> impl Iterator<Item = (Option<std::mem::Discriminant<Value>>, u64)> + '_ {
        let mark = |v: &Value| match v {
            Value::Int(i) => *i as u64,
            Value::Float(f) => f.to_bits(),
            Value::Bool(b) => *b as u64,
            // The pointer comes after the tag.
            v if v.has_pointer() => unsafe { (&raw const *v).cast::<u64>().add(1).read() },
            _ => 0,
        };
        let own = [Rc::as_ptr(&self.func).addr() as u64, Rc::as_ptr(&self.env).addr() as u64];
        let own = own.into_iter().map(|p| (None, p));
        own.chain(self.captured.iter().map(move |(_, v)| (Some(std::mem::discriminant(v)), mark(v))))
    }
}

impl std::fmt::Debug for Closure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("<function>")
    }
}

impl Value {
    /// Whether a function value is anywhere inside this value.
    pub fn has_fn(&self) -> bool {
        match self {
            Value::Fn(_) => true,
            Value::Some(v) => v.has_fn(),
            Value::List(vs) => vs.iter().any(Value::has_fn),
            Value::Struct(_, vs) | Value::Variant(_, _, vs) => vs.iter().any(Value::has_fn),
            Value::Map(m) => m.iter().any(|(k, v)| k.0.has_fn() || v.has_fn()),
            _ => false,
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        use Value::*;
        match (self, other) {
            (Int(a), Int(b)) => a == b,
            (Float(a), Float(b)) => a == b,
            (Bool(a), Bool(b)) => a == b,
            (Str(a), Str(b)) => a == b,
            (Unit, Unit) | (None, None) => true,
            (Some(a), Some(b)) => a == b,
            (List(a), List(b)) => a == b,
            (Struct(_, a), Struct(_, b)) => **a == **b,
            (Variant(i, _, a), Variant(j, _, b)) => i == j && **a == **b,
            (Map(a), Map(b)) => a == b,
            (Fn(a), Fn(b)) => Rc::ptr_eq(a, b),
            (Bytes(a), Bytes(b)) => a == b,
            (Floats(a), Floats(b)) | (Reals(a), Reals(b)) => a == b,
            (Ints(a), Ints(b)) => a == b,
            (Bools(a), Bools(b)) => a == b,
            (Rows(a), Rows(b)) => a == b,
            // Lists that are kept in different ways are only equal if both are empty.
            (List(a), Ints(_) | Reals(_) | Bools(_) | Rows(_)) => a.is_empty() && other.items().len() == 0,
            (Ints(_) | Reals(_) | Bools(_) | Rows(_), List(_)) => other == self,
            _ => false,
        }
    }
}

pub struct RunError {
    pub diag: Diag,
    /// Calls that led here, innermost first.
    pub trace: Vec<(String, Span)>,
}

pub type Run<T> = Result<T, Box<RunError>>;

pub fn fail<T>(span: Span, msg: impl Into<String>) -> Run<T> {
    Err(Box::new(RunError { diag: Diag::new(span, msg), trace: vec![] }))
}

/// A layer in use, with its own variables.
struct Instance {
    /// `None` for the real services of `fire run`.
    layer: Option<usize>,
    /// Has room for every variable from the start, so pointers into it stay valid.
    state: UnsafeCell<Vec<Value>>,
    env: Env,
    /// What a layer of the library `database` has opened. It closes with the layer.
    database: OnceCell<Rc<Database>>,
}

impl Instance {
    fn real(env: Env) -> Instance {
        Instance { layer: None, state: UnsafeCell::default(), env, database: OnceCell::new() }
    }
}

pub const NO_LIBRARIES: &str = "a library can do anything on this computer, so the person has to allow it: `fire mcp --allow C`. Without that, use a layer of your own";

/// The provider of each service, by service number.
type Env = Rc<Vec<Option<Rc<Instance>>>>;

pub const MAX_CALLS: u64 = 10_000;
const MAX_TRACE: usize = 8;
/// Values that fit in all frames together, and in those of the threads of `parallel_map`.
const REGION: usize = 1 << 22;
const WORKER_REGION: usize = 1 << 20;
/// The largest frame. Calls stop this far from the end, so frames need no check of their own.
pub const MAX_FRAME: usize = 1 << 16;

/// The state of a running program. Machine code uses the first four fields.
///
/// Frames live in one block of memory. Every value above the frames in use is one without a
/// pointer, so a new frame can be used without preparing it.
#[repr(C)]
pub struct Vm<'p> {
    pub depth: u64,
    /// Where the next frame can start.
    pub top: *mut Value,
    /// Frames can't start after this.
    pub limit: *mut Value,
    /// Set when a call reports failure.
    error: Option<Box<RunError>>,
    region: *mut Value,
    size: usize,
    p: &'p Program,
    env: Env,
    /// Environments to go back to at the end of each `provide`.
    outer_envs: Vec<Env>,
    current: Option<Rc<Instance>>,
    /// Whether the program may use libraries in other languages.
    libraries: bool,
    /// A secret from the system and how many numbers were made.
    random: crypto::Random,
    connections: system::Connections,
    /// All databases that were opened.
    databases: Vec<Weak<Database>>,
    /// Databases on the files of a `MemFs`, by their path. They last as long as the program.
    pretended: Vec<(Rc<Instance>, String, Rc<Database>)>,
    /// Shapes of types for functions that read any type from JSON, and their numbers by where
    /// they come from.
    shapes: Vec<Rc<Vec<Shape>>>,
    shape_ids: HashMap<(*const OnceCell<Vec<Shape>>, Vec<i64>), i64>,
    out: std::io::BufWriter<std::io::Stdout>,
    /// Takes what the program prints in place of `out`.
    pub capture: Option<Vec<u8>>,
    /// Whether this thread belongs to a `parallel_map`.
    is_worker: bool,
    /// Writes each line at once.
    pub flush_lines: bool,
    /// Where texts are put together.
    scratch: String,
    /// What `Env.args` returns.
    pub args: Vec<String>,
    /// Drops everything the program writes.
    pub quiet: bool,
    /// Shows an error that doesn't end the program.
    pub report: Option<&'p dyn Fn(&RunError)>,
    /// Set at the first request to a website.
    agent: Option<ureq::Agent>,
}

fn region_layout(size: usize) -> Layout {
    Layout::array::<Value>(size).expect("a fixed size")
}

impl Drop for Vm<'_> {
    fn drop(&mut self) {
        // No frames are in use, so there is nothing to drop inside.
        if cfg!(debug_assertions) {
            let start = unsafe { std::slice::from_raw_parts(self.region, 20_000) };
            assert!(!start.iter().any(|v| v.has_pointer()), "a frame wasn't cleaned up");
        }
        unsafe { std::alloc::dealloc(self.region.cast(), region_layout(self.size)) }
    }
}

impl<'p> Vm<'p> {
    /// `real` says which built-in services are connected to the computer, with one bit for each.
    /// Tests have none.
    /// The program must be compiled already.
    pub fn new(p: &'p Program, real: u32) -> Vm<'p> {
        Self::with_region(p, real, REGION)
    }

    /// For a thread of `parallel_map`. It has no services.
    pub fn for_worker(p: &'p Program) -> Vm<'p> {
        let mut vm = Self::with_region(p, 0, WORKER_REGION);
        vm.is_worker = true;
        vm
    }

    fn with_region(p: &'p Program, real: u32, size: usize) -> Vm<'p> {
        let empty: Env = Rc::new(vec![]);
        let env = (0..p.services)
            .map(|i| {
                ((i < REAL_SERVICES || p.libraries.contains_key(&i)) && real & service_bit(i) != 0)
                    .then(|| Rc::new(Instance::real(empty.clone())))
            })
            .collect();
        // Zeroed memory is a row of `Value::Int(0)`.
        let region: *mut Value = unsafe { std::alloc::alloc_zeroed(region_layout(size)) }.cast();
        if region.is_null() {
            std::alloc::handle_alloc_error(region_layout(size));
        }
        Vm {
            depth: 0,
            top: region,
            limit: unsafe { region.add(size - MAX_FRAME) },
            region,
            size,
            p,
            env: Rc::new(env),
            outer_envs: vec![],
            current: None,
            libraries: real & LIBRARIES != 0,
            error: None,
            scratch: String::new(),
            random: Default::default(),
            connections: Default::default(),
            databases: vec![],
            pretended: vec![],
            shapes: vec![],
            shape_ids: HashMap::new(),
            out: std::io::BufWriter::new(std::io::stdout()),
            capture: None,
            is_worker: false,
            flush_lines: std::io::stdout().is_terminal(),
            args: vec![],
            quiet: false,
            report: None,
            agent: None,
        }
    }

    pub fn flush(&mut self) {
        let _ = self.out.flush();
    }

    /// Before a library writes something of its own, so that the order is right.
    pub fn flush_waiting(&mut self) {
        if !self.out.buffer().is_empty() {
            self.flush();
        }
    }

    pub fn take_error(&mut self) -> Option<Box<RunError>> {
        self.error.take()
    }

    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    pub fn set_error(&mut self, e: Box<RunError>) {
        self.error = Some(e);
    }

    pub fn write(&mut self, text: &[u8]) {
        if let Some(all) = &mut self.capture {
            all.extend_from_slice(text);
            return;
        }
        let _ = self.out.write_all(text);
        if self.flush_lines && !text.is_empty() {
            self.flush();
        }
    }

    pub fn program(&self) -> &'p Program {
        self.p
    }

    pub fn service_name(&self, id: usize) -> &str {
        &self.p.service_names[id]
    }

    /// The other threads, if this one can use them.
    pub fn pool(&self) -> Option<&'p Pool> {
        let items = self.p.items.as_ref().filter(|_| !self.is_worker)?;
        Some(self.p.pool.get_or_init(|| Pool::start(items)))
    }

    pub fn closure(&self, func: Rc<Func>, captured: Vec<(usize, Value)>) -> Closure {
        Closure { func, captured, env: self.env.clone() }
    }

    pub fn run(&mut self, f: &Func, args: &[Value]) -> Run<Value> {
        let _running = foreign::Running::new(self);
        let r = self.enter(f, &mut args.to_vec(), &[]);
        self.flush();
        r
    }

    /// Runs REPL code. `vars` are the variables before it, and those after it when it succeeds.
    pub fn run_repl(&mut self, f: &Func, vars: &mut Vec<Value>) -> Run<Value> {
        let _running = foreign::Running::new(self);
        let base = self.top;
        for (i, v) in vars.iter().enumerate() {
            unsafe { base.add(i).write(v.clone()) };
        }
        let ok = self.jump(f, base);
        self.flush();
        if !ok {
            return Err(self.error.take().expect("set on failure"));
        }
        let mut take = |i| unsafe { (*base.add(i)).take() };
        *vars = (0..f.slots.len()).map(&mut take).collect();
        Ok(take(f.slots.len()))
    }

    // ---- calls ----

    /// Runs the machine code of `f` with its frame at `base`.
    fn jump(&mut self, f: &Func, base: *mut Value) -> bool {
        let entry = f.entry.get();
        assert!(!entry.is_null(), "`{}` isn't compiled", f.name);
        // `jit.rs` gives every entry this signature.
        let entry: extern "C" fn(*mut Vm, *mut Value) -> u8 = unsafe { std::mem::transmute(entry) };
        // Machine code changes `depth` before it calls helpers.
        let depth = self.depth;
        self.depth += 1;
        let status = entry((self as *mut Vm<'p>).cast(), base);
        self.depth = depth;
        self.top = base;
        status == 0
    }

    fn enter(&mut self, f: &Func, args: &mut [Value], captured: &[(usize, Value)]) -> Run<Value> {
        let base = self.top;
        for (i, a) in args.iter_mut().enumerate() {
            unsafe { base.add(i).write(a.take()) };
        }
        for (slot, v) in captured {
            unsafe { base.add(*slot).write(v.clone()) };
        }
        match self.jump(f, base) {
            true => Ok(unsafe { (*base).take() }),
            false => Err(self.error.take().expect("set on failure")),
        }
    }

    fn call(&mut self, f: &Func, args: &mut [Value], captured: &[(usize, Value)], span: Span) -> Run<Value> {
        if self.depth >= MAX_CALLS || self.top > self.limit {
            return fail(span, too_deep());
        }
        self.enter(f, args, captured).map_err(|mut e| {
            add_trace(&mut e, f, span);
            e
        })
    }

    pub fn call_closure(&mut self, f: &Value, args: &mut [Value], span: Span) -> Run<Value> {
        let Value::Fn(c) = f else { unreachable!("only functions are called, not {f:?}") };
        if Rc::ptr_eq(&self.env, &c.env) {
            return self.call(&c.func, args, &c.captured, span);
        }
        let env = std::mem::replace(&mut self.env, c.env.clone());
        let r = self.call(&c.func, args, &c.captured, span);
        self.env = env;
        r
    }

    fn call1(&mut self, f: &Value, arg: &Value, span: Span) -> Run<Value> {
        self.call_closure(f, &mut [arg.clone()], span)
    }

    fn test1(&mut self, f: &Value, arg: &Value, span: Span) -> Run<bool> {
        match self.call1(f, arg, span)? {
            Value::Bool(b) => Ok(b),
            v => unreachable!("expected bool, got {v:?}"),
        }
    }

    /// Methods that call a function value.
    #[inline(never)]
    fn method_with_fn(&mut self, m: Method, recv: &Value, args: &[Value], span: Span) -> Run<Value> {
        let list = match recv {
            Value::List(_) | Value::Ints(_) | Value::Reals(_) | Value::Bools(_) | Value::Rows(_) => recv.unpacked(),
            Value::Some(v) => return Ok(Value::Some(Rc::new(self.call1(&args[0], v, span)?))),
            _ => return Ok(Value::None),
        };
        let f = &args[args.len() - 1];
        Ok(match m {
            Method::ListParallelMap => parallel::map(self, &list, f, span)?,
            Method::ListMap => {
                Value::list(list.iter().map(|v| self.call1(f, v, span)).collect::<Run<Vec<_>>>()?)
            }
            Method::ListFilter => {
                let mut out = Vec::new();
                for v in list.iter() {
                    if self.test1(f, v, span)? {
                        out.push(v.clone());
                    }
                }
                Value::list(out)
            }
            Method::ListFold => {
                let mut acc = args[0].clone();
                for v in list.iter() {
                    acc = self.call_closure(f, &mut [acc, v.clone()], span)?;
                }
                acc
            }
            Method::ListAny | Method::ListAll => {
                let stop_at = m == Method::ListAny;
                for v in list.iter() {
                    if self.test1(f, v, span)? == stop_at {
                        return Ok(Value::Bool(stop_at));
                    }
                }
                Value::Bool(!stop_at)
            }
            Method::ListFind => {
                for v in list.iter() {
                    if self.test1(f, v, span)? {
                        return Ok(Value::Some(Rc::new(v.clone())));
                    }
                }
                Value::None
            }
            Method::ListSortBy => {
                let mut keyed = Vec::with_capacity(list.len());
                for v in list.iter() {
                    keyed.push((self.call1(f, v, span)?, v.clone()));
                }
                keyed.sort_by(|a, b| total_order(&a.0, &b.0));
                Value::list(keyed.into_iter().map(|(_, v)| v).collect())
            }
            m => unreachable!("{m:?} takes no function"),
        })
    }

    #[inline(never)]
    fn call_service(&mut self, n: &Node, service: usize, method: usize, args: &mut [Value]) -> Run<Value> {
        let span = n.span;
        let inst = self.env[service].clone().expect("the checker makes sure services are provided");
        let Some(layer) = inst.layer else {
            if service >= REAL_SERVICES {
                return foreign::call(self, n, service, method, args);
            }
            return self.real_service(service, method, args, span);
        };
        let p = self.p;
        let env = std::mem::replace(&mut self.env, inst.env.clone());
        let current = self.current.replace(inst);
        let r = self.call(&p.layers[layer].methods[method], args, &[], span);
        self.env = env;
        self.current = current;
        r
    }

    /// Services in prelude order: Console, Fs, Clock, Random, Env, Http, Server, Window,
    /// Process, Net, Desktop.
    #[inline(never)]
    fn real_service(&mut self, service: usize, method: usize, args: &[Value], span: Span) -> Run<Value> {
        let some = |s: String| Value::Some(Rc::new(Value::Str(Text::from(s))));
        Ok(match (service, method, args) {
            (0, 0, [Value::Str(s)]) => {
                self.write(s.as_bytes());
                Value::Unit
            }
            (0, 1, []) => {
                self.flush();
                let mut line = String::new();
                match std::io::stdin().lock().read_line(&mut line) {
                    Ok(n) if n > 0 => some(line.trim_end_matches(['\r', '\n']).to_string()),
                    _ => Value::None,
                }
            }
            (1, 0, [Value::Str(path)]) => std::fs::read_to_string(&**path).map_or(Value::None, some),
            (1, 1, [Value::Str(path), Value::Str(text)]) => {
                Value::Bool(std::fs::write(&**path, text.as_bytes()).is_ok())
            }
            (1, 2, [Value::Str(path)]) => std::fs::read(&**path).map_or(Value::None, |b| Value::Some(Rc::new(raw(b)))),
            (1, 3, [Value::Str(path), Value::Bytes(data)]) => Value::Bool(std::fs::write(&**path, &**data).is_ok()),
            (1, 4, [Value::Str(path), Value::Str(text)]) => Value::Bool(system::append(path, text)),
            (1, 5, [Value::Str(path)]) => system::list(path).map_or(Value::None, |all| Value::Some(Rc::new(texts(all)))),
            (1, 6, [Value::Str(path)]) => system::info(path).map_or(Value::None, |i| {
                let all = [Value::Bool(i.is_folder), Value::Bool(i.is_link), Value::Int(i.size), Value::Int(i.changed_ms)];
                Value::Some(Rc::new(record(FILE_INFO, all)))
            }),
            (1, 7, [Value::Str(path)]) => Value::Bool(std::fs::create_dir_all(&**path).is_ok()),
            (1, 8, [Value::Str(from), Value::Str(to)]) => Value::Bool(system::rename(from, to)),
            (1, 9, [Value::Str(from), Value::Str(to)]) => Value::Bool(system::copy(from, to)),
            (1, 10, [Value::Str(path)]) => Value::Bool(system::remove(path)),
            (2, 0, []) => {
                let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                Value::Int(t.map_or(0, |t| t.as_millis() as i64))
            }
            (3, 0, [Value::Int(low), Value::Int(high)]) => {
                if low > high {
                    return fail(span, "Random.int: low is greater than high");
                }
                let r = self.random.next();
                let size = (*high as i128 - *low as i128 + 1) as u128;
                // Scaling uses the high bits, which are the good ones.
                Value::Int((*low as i128 + ((r as u128 * size) >> 64) as i128) as i64)
            }
            (4, 0, []) => {
                Value::List(Rc::new(self.args.iter().map(|a| Value::Str(Text::from(a.clone()))).collect()))
            }
            // Names that can't be in the environment would make `var_os` panic.
            (4, 1, [Value::Str(n)]) if n.is_empty() || n.contains(['=', '\0']) => Value::None,
            (4, 1, [Value::Str(n)]) => std::env::var(&**n).map_or(Value::None, some),
            (2, 1, [Value::Int(ms)]) => {
                self.flush();
                std::thread::sleep(std::time::Duration::from_millis((*ms).max(0) as u64));
                Value::Unit
            }
            (5, 0, [Value::Str(url)]) => {
                let r = Request { method: "GET".into(), url: url.to_string(), headers: vec![], body: String::new() };
                result(self.fetch(r).and_then(|r| match r.status {
                    0..400 => Ok(Value::Str(Text::from(r.body))),
                    s => Err(format!("can't get {}: status {s}", url.split('?').next().unwrap_or(""))),
                }))
            }
            (5, 1, [r]) => result(self.fetch(to_request(r)).map(from_response)),
            (6, 0, [Value::Str(address), handle]) => match web::listen(address) {
                Ok(jobs) => self.serve(jobs, handle, None, span),
                Err(e) => result(Err(e)),
            },
            (7, 0, [Value::Int(width), Value::Int(height), handle]) => {
                let window = web::listen_privately()
                    .and_then(|(jobs, host, key)| Ok((jobs, window::open(&format!("http://{host}/?{key}"), *width, *height)?)));
                match window {
                    Ok((jobs, mut window)) => self.serve(jobs, handle, Some(&mut || window.is_closed()), span),
                    Err(e) => result(Err(e)),
                }
            }
            (8, 0, [Value::Str(program), args]) => self.run_program("", program, args, ""),
            (8, 1, [Value::Str(folder), Value::Str(program), args, Value::Str(input)]) => {
                self.run_program(folder, program, args, input)
            }
            (9, 0, [Value::Str(host), Value::Int(port), Value::Int(ms)]) => {
                self.flush();
                result(self.connections.connect(host, *port, *ms).map(|id| record(CONNECTION, [Value::Int(id)])))
            }
            (9, 1, [Value::Struct(_, c), Value::Bytes(data)]) => {
                result(self.connections.send(to_int(&c[0]), data).map(|_| Value::Unit))
            }
            (9, 2, [Value::Struct(_, c), Value::Int(max), Value::Int(ms)]) => {
                self.flush();
                result(self.connections.receive(to_int(&c[0]), *max, *ms).map(raw))
            }
            (9, 3, [Value::Struct(_, c)]) => {
                self.connections.close(to_int(&c[0]));
                Value::Unit
            }
            (9, 4, [Value::Str(name)]) => result(system::lookup(name).map(texts)),
            (10, 0, [Value::Str(look), handle]) => {
                let opened = web::listen_privately().and_then(|(jobs, host, key)| Ok((jobs, desktop::open(look, format!("http://{host}/"), &key)?)));
                match opened {
                    Ok((jobs, window)) => {
                        let r = self.serve(jobs, handle, Some(&mut || window.is_closed()), span);
                        window.take_error().map_or(r, |e| result(Err(e)))
                    }
                    Err(e) => result(Err(e)),
                }
            }
            (10, _, args) => {
                self.flush();
                self.desktop(method, args).or_else(|e| fail(span, e))?
            }
            _ => unreachable!("prelude services have checked signatures"),
        })
    }

    /// Everything that a desktop app does besides showing its window.
    fn desktop(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        use desktop::{Change, Pick};
        let kinds = |v: &Value| v.items().map(|k| to_text(&k)).collect::<Vec<_>>();
        let first = |found: Vec<String>| found.into_iter().next().map_or(Value::None, |p| Value::Some(Rc::new(text(p))));
        let nothing = |_| Value::Unit;
        Ok(match (method, args) {
            (1, [Value::Str(title), k]) => first(desktop::pick(Pick::File, title, kinds(k), "")?),
            (2, [Value::Str(title), k]) => texts(desktop::pick(Pick::Files, title, kinds(k), "")?),
            (3, [Value::Str(title)]) => first(desktop::pick(Pick::Folder, title, vec![], "")?),
            (4, [Value::Str(title), Value::Str(name), k]) => first(desktop::pick(Pick::Save, title, kinds(k), name)?),
            (5, [Value::Str(title), Value::Str(words)]) => Value::Bool(desktop::say(title, words, true)?),
            (6, [Value::Str(title), Value::Str(words)]) => desktop::say(title, words, false).map(|_| Value::Unit)?,
            (7, [Value::Str(title), Value::Str(words)]) => desktop::notify(title, words).map(nothing)?,
            (8, [Value::Str(words)]) => desktop::copy(words).map(nothing)?,
            (9, []) => desktop::paste()?.map_or(Value::None, |t| Value::Some(Rc::new(text(t)))),
            (10, []) => desktop::change(Change::Minimize).map(nothing)?,
            (11, []) => desktop::change(Change::Maximize).map(nothing)?,
            (12, []) => desktop::change(Change::Fullscreen).map(nothing)?,
            (13, []) => desktop::change(Change::Close).map(nothing)?,
            (14, [Value::Str(address)]) => Value::Bool(desktop::open_outside(address)),
            _ => unreachable!("prelude services have checked signatures"),
        })
    }

    fn run_program(&mut self, folder: &str, program: &str, args: &Value, input: &str) -> Value {
        // What this program wrote so far belongs above what the other one does.
        self.flush();
        let Value::List(args) = args else { unreachable!("expected a list, got {args:?}") };
        let args: Vec<String> = args.iter().map(to_text).collect();
        result(system::run(folder, program, &args, input).map(|o| record(OUTPUT, [Value::Int(o.code), text(o.out), text(o.err)])))
    }

    fn fetch(&mut self, r: Request) -> Result<Response, String> {
        self.flush();
        web::send(self.agent.get_or_insert_with(web::agent), r)
    }

    /// Answers requests until the program is stopped or its window is closed. A failure only ends
    /// the request it happens in.
    fn serve(&mut self, jobs: Receiver<web::Job>, handle: &Value, mut is_closed: Option<&mut dyn FnMut() -> bool>, span: Span) -> Value {
        self.flush();
        loop {
            let job = match &mut is_closed {
                None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(is_closed) => {
                    if is_closed() {
                        return result(Ok(Value::Unit));
                    }
                    jobs.recv_timeout(std::time::Duration::from_millis(100))
                }
            };
            let (request, answer) = match job {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return result(Err("the server stopped".to_string())),
            };
            let place = format!("{} {}", request.method, request.url);
            let open: Vec<_> = self.databases.iter().filter_map(Weak::upgrade).map(|d| (d.mark(), d)).collect();
            let r = self.call1(handle, &from_request(request), span).map(|v| to_response(&v));
            if r.is_err() {
                // The next request must not find half of a transaction.
                open.iter().for_each(|(mark, d)| d.undo_to(mark));
            }
            drop(open);
            let r = r.and_then(|mut r| match web::check(&mut r) {
                Some(why) => fail(span, format!("can't send the answer to {place}: {why}")),
                None => Ok(r),
            });
            self.flush();
            let r = r.unwrap_or_else(|e| {
                if let Some(report) = self.report {
                    report(&e);
                }
                Response { status: 500, body: "something went wrong".to_string(), ..Default::default() }
            });
            // The client may be gone already.
            let _ = answer.send(r);
        }
    }

    /// The number of a shape in `shapes`. `params` are the numbers of those that go into it.
    #[inline(never)]
    fn shape(&mut self, place: &OnceCell<Vec<Shape>>, params: &[Value]) -> i64 {
        let params: Vec<i64> = params.iter().map(|v| if let Value::Int(i) = v { *i } else { 0 }).collect();
        let key = (std::ptr::from_ref(place), params);
        if let Some(id) = self.shape_ids.get(&key) {
            return *id;
        }
        let inner: Vec<_> = key.1.iter().map(|i| self.shapes[*i as usize].clone()).collect();
        self.shapes.push(Rc::new(json::fill(place.get().expect("set after checking"), &inner)));
        let id = self.shapes.len() as i64 - 1;
        self.shape_ids.insert(key, id);
        id
    }

    /// Adds a layer to the current environment.
    fn add_layer(&mut self, id: usize, args: &mut [Value]) -> Run<()> {
        let p = self.p;
        let layer = &p.layers[id];
        if layer.is_library {
            if !self.libraries {
                let library = &p.libraries[&layer.service];
                let mut diag = Diag::new(library.span, format!("this program isn't allowed to use the library `{}`", library.name));
                diag.help = Some(NO_LIBRARIES.to_string());
                return Err(Box::new(RunError { diag, trace: vec![] }));
            }
            Rc::make_mut(&mut self.env)[layer.service] = Some(Rc::new(Instance::real(Rc::default())));
            return Ok(());
        }
        let mut state = Vec::with_capacity(args.len() + layer.state.len());
        state.extend(args.iter_mut().map(Value::take));
        let inst = Rc::new(Instance {
            layer: Some(id),
            state: UnsafeCell::new(state),
            env: self.env.clone(),
            database: OnceCell::new(),
        });
        // Starting values can use the variables above them.
        let current = self.current.replace(inst.clone());
        let mut r = Ok(());
        for f in &layer.state {
            match self.enter(f, &mut [], &[]) {
                Ok(v) => unsafe { (*inst.state.get()).push(v) },
                Err(e) => {
                    r = Err(e);
                    break;
                }
            }
        }
        self.current = current;
        r?;
        Rc::make_mut(&mut self.env)[layer.service] = Some(inst);
        Ok(())
    }

    /// Does the work of a node whose parts are already computed.
    fn apply(&mut self, n: &Node, args: &mut [Value]) -> Run<Value> {
        Ok(match &n.kind {
            Kind::List(_) => Value::list(args.iter_mut().map(Value::take).collect()),
            Kind::Map(_) => {
                Value::Map(Rc::new(args.chunks_exact_mut(2).map(|kv| (Key(kv[0].take()), kv[1].take())).collect()))
            }
            Kind::Binary(op, ..) => return arith(*op, &args[0], &args[1], n.span),
            Kind::Neg(_) => match &args[0] {
                Value::Int(i) => match i.checked_neg() {
                    Some(i) => Value::Int(i),
                    None => return fail(n.span, "this result is too large for `int`"),
                },
                Value::Float(f) => Value::Float(-f),
                v => unreachable!("can't negate {v:?}"),
            },
            Kind::Lambda(func, captures) => {
                let captured = captures.iter().zip(args).map(|((_, slot), v)| (*slot, v.take())).collect();
                Value::Fn(Rc::new(Closure { func: func.clone(), captured, env: self.env.clone() }))
            }
            Kind::FnValue(id) => {
                let func = self.p.fns[*id].clone();
                Value::Fn(Rc::new(Closure { func, captured: vec![], env: self.env.clone() }))
            }
            Kind::CallValue(..) => {
                let f = args[0].take();
                return self.call_closure(&f, &mut args[1..], n.span);
            }
            Kind::CallService(s, m, _) => return self.call_service(n, *s, *m, args),
            Kind::CallBuiltin(Builtin::Db(call, types), _) => return self.database(*call, *types, args, n.span),
            Kind::CallBuiltin(b, _) => return self.builtin(*b, args, n.span),
            Kind::FromJson(_, place, _) => {
                let shapes = self.shape(place, &args[1..]);
                let shapes = &self.shapes[shapes as usize];
                result(match &args[0] {
                    Value::Str(text) => json::read(self.p, shapes, text),
                    Value::Struct(_, rows) => database::read(self.p, shapes, rows),
                    v => unreachable!("the checker saw a text or rows, not {v:?}"),
                })
            }
            Kind::Shape(place, _) => Value::Int(self.shape(place, args)),
            Kind::Method(m, ..) => {
                let recv = args[0].take();
                if m.calls() {
                    return self.method_with_fn(*m, &recv, &args[1..], n.span);
                }
                return method(*m, recv, &args[1..], n.span);
            }
            _ => unreachable!("`jit.rs` handles the rest"),
        })
    }

    /// What the library `database` calls.
    #[inline(never)]
    fn database(&mut self, call: DbCall, types: DbTypes, args: &[Value], span: Span) -> Run<Value> {
        let p = self.p;
        let sql = |v: &Value| {
            let Value::Struct(_, f) = v else { unreachable!("expected a `Sql`, got {v:?}") };
            let (Value::Str(text), Value::List(values)) = (&f[0], &f[1]) else { unreachable!("the fields of `Sql`") };
            (text.clone(), values.clone())
        };
        let path = match (call, args) {
            (DbCall::PutTogether, _) => return database::put_together(p, types, args).or_else(|why| fail(span, why)),
            (DbCall::Insert, [Value::Str(table), row]) => return Ok(result(database::insert(p, types, table, row))),
            (DbCall::Update, [Value::Str(table), row]) => return Ok(result(database::update(p, types, table, row))),
            (_, [Value::Str(path), ..]) => path,
            _ => unreachable!("the library has checked signatures"),
        };
        let db = match self.open_database(path) {
            Ok(db) => db,
            Err(why) => return Ok(result(Err(why))),
        };
        Ok(result(match (call, &args[1..]) {
            (DbCall::Run, [q]) => {
                let (text, values) = sql(q);
                db.run(&text, &values).map(|(count, id)| record(types.changes, [Value::Int(count), Value::Int(id)]))
            }
            (DbCall::Rows, [q, Value::Int(limit)]) => {
                let (text, values) = sql(q);
                db.rows(&text, &values, *limit).map(|(columns, data)| record(types.rows, [texts(columns), raw(data)]))
            }
            (DbCall::Begin, []) => db.begin().map(|_| Value::Unit),
            (DbCall::End, [Value::Bool(keep)]) => db.end(*keep).map(|_| Value::Unit),
            _ => unreachable!("the library has checked signatures"),
        }))
    }

    /// The database of the layer that is running. It opens when it is used for the first time.
    fn open_database(&mut self, path: &str) -> Result<Rc<Database>, String> {
        let layer = self.current.clone().expect("only layers use a database");
        if let Some(db) = layer.database.get() {
            return Ok(db.clone());
        }
        let files = if database::is_in_memory(path) { None } else { self.env[FS].clone() };
        let db = match files {
            // A program that is tested must not reach real files.
            Some(files) if files.layer == Some(MEM_FS) => {
                let same = |(f, p, _): &&(Rc<Instance>, String, Rc<Database>)| Rc::ptr_eq(f, &files) && p == path;
                match self.pretended.iter().find(same) {
                    Some((_, _, db)) => db.clone(),
                    None => {
                        let db = Rc::new(Database::open("")?);
                        self.pretended.push((files, path.to_string(), db.clone()));
                        db
                    }
                }
            }
            Some(files) if files.layer.is_some() => {
                return Err(format!("can't open {path}: a database needs the real `Fs` or `MemFs`, not another layer"));
            }
            _ => Rc::new(Database::open(path)?),
        };
        self.databases.retain(|d| d.strong_count() > 0);
        self.databases.push(Rc::downgrade(&db));
        let _ = layer.database.set(db.clone());
        Ok(db)
    }

    #[inline(never)]
    fn builtin(&mut self, b: Builtin, args: &mut [Value], span: Span) -> Run<Value> {
        let v = args[0].take();
        let opt = |v: Option<Value>| v.map_or(Value::None, |v| Value::Some(Rc::new(v)));
        Ok(match (b, &v) {
            (Builtin::Print, _) => {
                if self.quiet {
                    return Ok(Value::Unit);
                }
                let mut s = String::new();
                show(self.p, &v, false, &mut s);
                s.push('\n');
                self.write(s.as_bytes());
                Value::Unit
            }
            (Builtin::Str, Value::Str(_)) => v,
            (Builtin::Str, _) => {
                let mut s = String::new();
                show(self.p, &v, false, &mut s);
                Value::Str(Text::from(s))
            }
            (Builtin::Panic, Value::Str(s)) => return fail(span, s.to_string()),
            (Builtin::ToJson, _) => {
                let mut s = String::new();
                match json::write(self.p, &v, &mut s) {
                    Ok(()) => Value::Str(Text::from(s)),
                    Err(e) => return fail(span, e),
                }
            }
            (Builtin::UrlEncode, Value::Str(s)) => Value::Str(Text::from(web::url_encode(s))),
            (Builtin::UrlDecode, Value::Str(s)) => Value::Str(Text::from(web::url_decode(s))),
            (Builtin::CZero, Value::Int(id)) => foreign::zero(self.p, *id as usize),
            (Builtin::Zeros(p), Value::Int(n)) => {
                let Some(n) = usize::try_from(*n).ok().filter(|n| *n <= MAX_ZEROS) else {
                    return fail(span, format!("can't make a list with {n} zeros"));
                };
                match p {
                    Packed::Bytes => raw(vec![0; n]),
                    Packed::Floats => Value::Floats(Rc::new(vec![0.0; n])),
                }
            }
            // `Picture`, the third struct of the prelude.
            (Builtin::ToPng, Value::Struct(_, f)) => {
                let (Value::Int(width), Value::List(colors), points) = (&f[0], &f[1], &f[2]) else {
                    unreachable!("a picture has these fields")
                };
                let colors: Vec<&str> =
                    colors.iter().map(|c| if let Value::Str(s) = c { s.as_str() } else { "" }).collect();
                let points = points.items().map(|p| if let Value::Int(i) = p { i } else { -1 });
                match bytes::png(*width, &colors, points) {
                    Ok(b) => raw(b),
                    Err(why) => return fail(span, why),
                }
            }
            (Builtin::IsLetter, Value::Int(p)) => {
                Value::Bool(u32::try_from(*p).ok().and_then(char::from_u32).is_some_and(char::is_alphanumeric))
            }
            (Builtin::Product, Value::Floats(a)) => {
                let [Value::Bool(turn_a), Value::Floats(b), Value::Bool(turn_b), sizes @ ..] = &args[1..] else {
                    unreachable!("the checker saw the arguments")
                };
                let size = |i: usize| if let Value::Int(n) = sizes[i] { usize::try_from(n).ok() } else { None };
                let sizes = size(0).zip(size(1)).zip(size(2)).map(|((rows, inner), cols)| [rows, inner, cols]);
                let threads = if self.is_worker { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
                let (a, b) = (Matrix { data: a, turned: *turn_a }, Matrix { data: b, turned: *turn_b });
                match sizes.and_then(|sizes| matrix::product(a, b, sizes, threads)) {
                    Some(v) => Value::Floats(Rc::new(v)),
                    None => return fail(span, "these tables don't fit together"),
                }
            }
            (Builtin::ParseInt, Value::Str(s)) => opt(s.trim().parse().ok().map(Value::Int)),
            (Builtin::ParseFloat, Value::Str(s)) => opt(s.trim().parse().ok().map(Value::Float)),
            _ => match crypto::call(b, &v, &args[1..]) {
                Ok(v) => v,
                Err(why) => return fail(span, why),
            },
        })
    }

    /// The value as it would be written in code.
    pub fn repr(&self, v: &Value) -> String {
        let mut s = String::new();
        show(self.p, v, true, &mut s);
        s
    }
}


/// A value of `Result`, the first enum of the prelude.
fn result(r: Result<Value, String>) -> Value {
    let (i, v) = match r {
        Ok(v) => (0, v),
        Err(e) => (1, Value::Str(Text::from(e))),
    };
    Value::Variant(i, 0, std::iter::once(v).collect())
}

// `Request` and `Response` are the first two structs of the prelude. More of them:
const OUTPUT: u32 = 3;
const FILE_INFO: u32 = 4;
const CONNECTION: u32 = 5;
/// The number of the service `Fs`, and of its layer `MemFs`.
const FS: usize = 1;
const MEM_FS: usize = 1;

fn record<const N: usize>(id: u32, fields: [Value; N]) -> Value {
    Value::Struct(id, fields.into_iter().collect())
}

fn texts(all: Vec<String>) -> Value {
    Value::List(Rc::new(all.into_iter().map(text).collect()))
}

fn to_int(v: &Value) -> i64 {
    match v {
        Value::Int(i) => *i,
        v => unreachable!("expected an int, got {v:?}"),
    }
}

fn text(s: String) -> Value {
    Value::Str(Text::from(s))
}

fn raw(b: Vec<u8>) -> Value {
    Value::Bytes(Rc::new(b))
}

/// More than this is a mistake, not a list.
pub const MAX_ZEROS: usize = 1 << 34;

fn from_headers(headers: web::Headers) -> Value {
    Value::Map(Rc::new(headers.into_iter().map(|(n, v)| (Key(text(n)), text(v))).collect()))
}

fn from_request(r: Request) -> Value {
    let fields = [text(r.method), text(r.url), from_headers(r.headers), text(r.body)];
    Value::Struct(0, fields.into_iter().collect())
}

fn from_response(r: Response) -> Value {
    let fields = [Value::Int(r.status), from_headers(r.headers), text(r.body)];
    Value::Struct(1, fields.into_iter().collect())
}

fn to_text(v: &Value) -> String {
    match v {
        Value::Str(s) => s.to_string(),
        v => unreachable!("expected a text, got {v:?}"),
    }
}

fn to_headers(v: &Value) -> web::Headers {
    match v {
        Value::Map(m) => m.iter().map(|(k, v)| (to_text(&k.0), to_text(&v))).collect(),
        v => unreachable!("expected headers, got {v:?}"),
    }
}

fn to_request(v: &Value) -> Request {
    let Value::Struct(_, f) = v else { unreachable!("expected a request, got {v:?}") };
    Request { method: to_text(&f[0]), url: to_text(&f[1]), headers: to_headers(&f[2]), body: to_text(&f[3]) }
}

fn to_response(v: &Value) -> Response {
    let Value::Struct(_, f) = v else { unreachable!("expected a response, got {v:?}") };
    let Value::Int(status) = f[0] else { unreachable!("a status is an int") };
    Response { status, headers: to_headers(&f[1]), body: to_text(&f[2]), bytes: None }
}

/// The value as `print` shows it.
pub fn show_text(p: &Program, v: &Value) -> String {
    let mut s = String::new();
    show(p, v, false, &mut s);
    s
}

/// Reasons for `fail` with two numbers for the message.
#[derive(Clone, Copy)]
#[repr(i64)]
pub enum Failure {
    Overflow,
    DivideByZero,
    Index,
    TooDeep,
    Assert,
    Byte,
    Shift,
}

fn too_deep() -> String {
    format!("too much recursion: more than {MAX_CALLS} calls are active")
}

fn add_trace(e: &mut RunError, f: &Func, span: Span) {
    if e.trace.len() < MAX_TRACE {
        e.trace.push((f.name.clone(), span));
    }
}

/// Functions that machine code calls. The ones that can fail return 1 (or null) and set `error`.
///
/// All pointers are to live values. `jit.rs` keeps the rules: arguments in the frame are owned by
/// the helper and left as `Unit`, and `top` is set above everything in use before a helper that can
/// run Fire code.
pub mod rt {
    use super::*;

    fn done<T>(vm: &mut Vm, r: Run<T>) -> Option<T> {
        r.map_err(|e| vm.error = Some(e)).ok()
    }

    /// Runs `apply` on `n` values and puts the result in place of the first.
    pub unsafe extern "C" fn op(vm: &mut Vm, node: &Node, args: *mut Value, n: usize) -> u8 {
        let list = std::slice::from_raw_parts_mut(args, n);
        let r = vm.apply(node, list);
        list.fill(Value::Unit);
        match done(vm, r) {
            Some(v) => {
                args.write(v);
                0
            }
            None => 1,
        }
    }

    /// Writes `n` values after each other as one text, which replaces the first. The ones with a
    /// bit in `lent` aren't counted.
    pub unsafe extern "C" fn interp(vm: &mut Vm, args: *mut Value, n: usize, lent: u64) {
        let parts = std::slice::from_raw_parts_mut(args, n);
        if lent == 0 && matches!(parts, [Value::Str(_)]) {
            return;
        }
        let text = together(vm, parts, |s| Text::from(s));
        release(parts, lent);
        args.write(Value::Str(text));
    }

    /// The same, but adds them to the end of a text.
    pub unsafe extern "C" fn append(vm: &mut Vm, text: &mut Value, args: *mut Value, n: usize, lent: u64) {
        let parts = std::slice::from_raw_parts_mut(args, n);
        let Value::Str(text) = text else { unreachable!("the checker said text") };
        if let [Value::Str(s)] = parts {
            text.push_str(s);
        } else {
            together(vm, parts, |s| text.push_str(s));
        }
        release(parts, lent);
    }

    pub extern "C" fn append_text(text: &mut Value, more: &Text) {
        let Value::Str(text) = text else { unreachable!("the checker said text") };
        text.push_str(more);
    }

    unsafe fn release(parts: &mut [Value], lent: u64) {
        for (i, v) in parts.iter_mut().enumerate() {
            if i < 64 && lent >> i & 1 == 1 {
                std::ptr::write(v, Value::Unit);
            } else {
                *v = Value::Unit;
            }
        }
    }

    /// Most texts that are put together are short, from other texts and whole numbers.
    fn together<T>(vm: &mut Vm, parts: &[Value], then: impl FnOnce(&str) -> T) -> T {
        let mut out = Short::new();
        let fits = parts.iter().rev().all(|v| match v {
            Value::Str(s) => out.text(s),
            Value::Int(i) => out.int(*i),
            _ => false,
        });
        if fits { then(out.as_str()) } else { long(vm, parts, then) }
    }

    #[inline(never)]
    fn long<T>(vm: &mut Vm, parts: &[Value], then: impl FnOnce(&str) -> T) -> T {
        let mut out = std::mem::take(&mut vm.scratch);
        for v in parts {
            show(vm.p, v, false, &mut out);
        }
        let result = then(&out);
        // The memory is used again, unless that would hold on to a lot of it.
        if out.capacity() <= 1 << 16 {
            out.clear();
            vm.scratch = out;
        }
        result
    }

    pub unsafe extern "C" fn drop(v: *mut Value) {
        *v = Value::Unit;
    }

    pub extern "C" fn pow(a: f64, b: f64) -> f64 {
        a.powf(b)
    }

    pub extern "C" fn atan2(a: f64, b: f64) -> f64 {
        a.atan2(b)
    }

    pub unsafe extern "C" fn clear(v: *mut Value, n: usize) {
        for i in 0..n {
            *v.add(i) = Value::Unit;
        }
    }

    pub extern "C" fn push_env(vm: &mut Vm) {
        vm.outer_envs.push(vm.env.clone());
    }

    pub extern "C" fn pop_env(vm: &mut Vm) {
        vm.env = vm.outer_envs.pop().expect("one for each push");
    }

    pub unsafe extern "C" fn layer(vm: &mut Vm, id: usize, args: *mut Value, n: usize) -> u8 {
        let list = std::slice::from_raw_parts_mut(args, n);
        let r = vm.add_layer(id, list);
        done(vm, r).is_none() as u8
    }

    /// The code of a function from a library. Null when `op` has to do the call, because a layer
    /// takes its place or because this is the first one.
    pub extern "C" fn library(vm: &mut Vm, service: usize, method: usize) -> *const u8 {
        match &vm.env[service] {
            Some(inst) if inst.layer.is_none() => vm.p.libraries[&service].functions[method].address.get(),
            _ => std::ptr::null(),
        }
    }

    /// The error when a library returned NULL where it shouldn't.
    pub extern "C" fn null(vm: &mut Vm, node: &Node) {
        let Kind::CallService(s, m, _) = &node.kind else { unreachable!("only libraries give NULL") };
        let library = &vm.p.libraries[s];
        vm.error = foreign::null::<()>(node, library, &library.functions[*m]).err();
    }

    pub unsafe extern "C" fn state(vm: &mut Vm, i: usize) -> *mut Value {
        let inst = vm.current.as_ref().expect("layer variables are only used inside a layer");
        (*inst.state.get()).as_mut_ptr().add(i)
    }

    pub extern "C" fn fail(vm: &mut Vm, node: &Node, why: Failure, a: i64, b: i64) {
        let msg = match why {
            Failure::Overflow => "this result is too large for `int`".to_string(),
            Failure::DivideByZero => "division by zero".to_string(),
            Failure::Index => out_of_range(a, b as usize),
            Failure::TooDeep => too_deep(),
            Failure::Assert => "assertion failed".to_string(),
            Failure::Byte => format!("a byte is a number from 0 to 255, not {a}"),
            Failure::Shift => format!("bits can be moved by 0 to 63 places, not {a}"),
        };
        let _ = done(vm, super::fail::<()>(node.span, msg));
    }

    pub extern "C" fn assert_compare(vm: &mut Vm, node: &Node, op: &BinOp, a: &Value, b: &Value) {
        let msg = format!("assertion failed: {} {} {}", vm.repr(a), op.text(), vm.repr(b));
        let _ = done(vm, super::fail::<()>(node.span, msg));
    }

    pub extern "C" fn trace(vm: &mut Vm, node: &Node, f: &Func) {
        add_trace(vm.error.as_mut().expect("set on failure"), f, node.span);
    }

    pub extern "C" fn compare(op: &BinOp, a: &Value, b: &Value) -> u8 {
        super::compare(*op, a, b) as u8
    }

    /// How many characters a text has.
    pub extern "C" fn str_len(v: &Value) -> i64 {
        let Value::Str(s) = v else { unreachable!("the checker saw a text") };
        s.chars().count() as i64
    }

    pub extern "C" fn map_len(v: &Value) -> i64 {
        let Value::Map(m) = v else { unreachable!("the checker saw a map") };
        m.len() as i64
    }

    pub extern "C" fn is_str(v: &Value, s: &String) -> u8 {
        matches!(v, Value::Str(x) if x.as_str() == s) as u8
    }

    /// Makes sure that nothing else shares this list or struct.
    pub extern "C" fn own(v: &mut Value) {
        match v {
            Value::List(l) => {
                Rc::make_mut(l);
            }
            Value::Struct(_, fields) => fields.own(),
            Value::Bytes(b) => {
                Rc::make_mut(b);
            }
            Value::Floats(f) | Value::Reals(f) => {
                Rc::make_mut(f);
            }
            Value::Ints(l) => {
                Rc::make_mut(l);
            }
            Value::Bools(l) => {
                Rc::make_mut(l);
            }
            Value::Rows(l) => {
                Rc::make_mut(l);
            }
            Value::Map(m) => {
                Rc::make_mut(m);
            }
            v => unreachable!("can't change {v:?}"),
        }
    }

    /// Room for the parts of a struct or a variant, which the caller writes.
    pub extern "C" fn fields(n: usize) -> *mut u8 {
        Fields::allocate(n)
    }

    /// Room for the value inside `some(...)`, which the caller writes.
    pub extern "C" fn some() -> *const Value {
        Rc::into_raw(Rc::new(Value::Unit))
    }

    /// The value of a key, or null. See `Map::address` for which of them have no tag.
    pub extern "C" fn map_find(map: &Value, key: &Value) -> *const Value {
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        m.address(Key::of(key))
    }

    /// The same for values of any type. Some are written to `out` first, which needs no cleaning up.
    pub unsafe extern "C" fn map_find_any(map: &Value, key: &Value, out: *mut Value) -> *const Value {
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        let found = m.address(Key::of(key));
        if found.is_null() || !m.has_numbers() {
            return found;
        }
        out.write(m.get(Key::of(key)).expect("just found"));
        out
    }

    /// `map[key] = v` or `map[key] += v` for any types, when the map is where nothing else shares it.
    pub extern "C" fn map_set(vm: &mut Vm, node: &Node, at: &Node, map: &mut Value, key: &Value, v: &mut Value) -> u8 {
        let Kind::Assign(_, op, _) = &node.kind else { unreachable!("only for assignments") };
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        if op.is_some() {
            let Some(mut now) = m.get(Key::of(key)) else {
                no_key(vm, at, key);
                return 1;
            };
            if update(vm, node, &mut now, v) != 0 {
                return 1;
            }
            *v = now;
        }
        Rc::make_mut(m).set(Key::of(key), v.take());
        0
    }

    /// An item of a map that is being made.
    pub extern "C" fn map_put(map: &mut Value, key: &Value, v: &mut Value) {
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        Rc::make_mut(m).set(Key::of(key), v.take());
    }

    pub extern "C" fn no_key(vm: &mut Vm, node: &Node, key: &Value) {
        let r = super::no_key::<()>(vm.p, key, node.span);
        done(vm, r);
    }

    /// The place of a key in a map that is about to change. The caller drops the key. With `insert`, a missing key is added.
    pub extern "C" fn map_place(vm: &mut Vm, node: &Node, map: &mut Value, key: &Value, insert: u8) -> *mut Value {
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        if insert != 0 {
            return Rc::make_mut(m).place(Key::of(key));
        }
        let found = Rc::make_mut(m).address_mut(Key::of(key));
        if found.is_null() {
            no_key(vm, node, key);
        }
        found
    }

    /// Like `map_place` for an int that machine code didn't find. Nothing else shares the map. `tag`
    /// is the one of the values if they are numbers.
    pub extern "C" fn map_add(vm: &mut Vm, node: &Node, map: &mut Value, key: i64, insert: u8, tag: u64) -> *mut Value {
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        let m = Rc::make_mut(m);
        let key = Value::Int(key);
        let found = m.address_mut(Key::of(&key));
        match key {
            Value::Int(k) if insert != 0 && tag <= 1 => m.address_of_number(k, tag == 1),
            _ if insert != 0 => m.place(Key::of(&key)),
            _ => {
                if found.is_null() {
                    no_key(vm, node, &key);
                }
                found
            }
        }
    }

    /// Splits a map into a list of keys and a list of values, for a loop. All items are values.
    pub unsafe extern "C" fn map_items(map: *mut Value) {
        let Value::Map(m) = (*map).take() else { unreachable!("the checker saw a map") };
        map.write(Value::List(Rc::new(m.keys().collect())));
        map.add(1).write(Value::List(Rc::new(m.values().collect())));
    }

    /// Gets ready to call a function value whose arguments are at `base`. Returns its machine code,
    /// or null when `op` has to do the call: for other services, or to report too many calls.
    pub unsafe extern "C" fn ready(vm: &mut Vm, f: &Value, base: *mut Value) -> *const u8 {
        let Value::Fn(c) = f else { unreachable!("only functions are called, not {f:?}") };
        if !Rc::ptr_eq(&vm.env, &c.env) || vm.depth >= MAX_CALLS || base > vm.limit {
            return std::ptr::null();
        }
        vm.depth += 1;
        for (slot, v) in &c.captured {
            base.add(*slot).write(v.clone());
        }
        c.func.entry.get()
    }

    pub extern "C" fn trace_value(vm: &mut Vm, node: &Node, f: &Value) {
        let Value::Fn(c) = f else { unreachable!("only functions are called, not {f:?}") };
        add_trace(vm.error.as_mut().expect("set on failure"), &c.func, node.span);
    }

    /// An empty list with room for `n` items. `Tight::code` in `jit.rs` says which kind.
    pub unsafe extern "C" fn new_list(to: *mut Value, n: usize, tag: i64) {
        to.write(match tag & 0xff {
            14 => Value::Ints(Rc::new(Vec::with_capacity(n))),
            15 => Value::Reals(Rc::new(Vec::with_capacity(n))),
            16 => Value::Bools(Rc::new(Vec::with_capacity(n))),
            17 => Value::Rows(Rc::new(Rows::with_capacity(Flat::from_code(tag), n))),
            _ => Value::List(Rc::new(Vec::with_capacity(n))),
        });
    }

    /// Adds an item to any list.
    pub extern "C" fn push(list: &mut Value, v: &mut Value) {
        match v.take() {
            Value::Int(i) => push_int(list, i),
            Value::Float(f) => push_real(list, f),
            Value::Bool(b) => push_bool(list, b),
            v => match (list, Flat::of(&v)) {
                (Value::Rows(l), _) => Rc::make_mut(l).push(&v),
                (list, Some(_)) => first_item(list, Value::list(vec![v])),
                (list, None) => list_mut(list).push(v),
            },
        }
    }

    pub extern "C" fn push_int(list: &mut Value, i: i64) {
        match list {
            Value::Ints(l) => Rc::make_mut(l).push(i),
            v => first_item(v, Value::Ints(Rc::new(vec![i]))),
        }
    }

    pub extern "C" fn push_real(list: &mut Value, f: f64) {
        match list {
            Value::Reals(l) => Rc::make_mut(l).push(f),
            v => first_item(v, Value::Reals(Rc::new(vec![f]))),
        }
    }

    pub extern "C" fn push_bool(list: &mut Value, b: bool) {
        match list {
            Value::Bools(l) => Rc::make_mut(l).push(b),
            v => first_item(v, Value::Bools(Rc::new(vec![b]))),
        }
    }

    fn first_item(list: &mut Value, new: Value) {
        assert!(list.is_empty_list(), "{list:?} has items of another type");
        *list = new;
    }

    /// Copies an item from a list with any kind of items. The position was checked.
    pub unsafe extern "C" fn item(list: &Value, i: usize, to: *mut Value) {
        to.write(match list {
            Value::List(l) => l[i].clone(),
            Value::Ints(l) => Value::Int(l[i]),
            Value::Reals(l) => Value::Float(l[i]),
            Value::Bools(l) => Value::Bool(l[i]),
            Value::Rows(l) => l.get(i),
            v => unreachable!("expected a list, got {v:?}"),
        });
    }

    /// `list[i] = v` or `list[i] += v` for a list with any kind of items. The position was checked.
    pub unsafe extern "C" fn set_item(vm: &mut Vm, node: &Node, list: &mut Value, i: usize, v: &mut Value) -> u8 {
        let Kind::Assign(_, op, _) = &node.kind else { unreachable!("only for assignments") };
        if op.is_some() {
            let mut now = Value::Unit;
            item(list, i, &mut now);
            if update(vm, node, &mut now, v) != 0 {
                return 1;
            }
            *v = now;
        }
        match (list, v.take()) {
            (Value::List(l), v) => Rc::make_mut(l)[i] = v,
            (Value::Ints(l), Value::Int(v)) => Rc::make_mut(l)[i] = v,
            (Value::Reals(l), Value::Float(v)) => Rc::make_mut(l)[i] = v,
            (Value::Bools(l), Value::Bool(v)) => Rc::make_mut(l)[i] = v,
            (Value::Rows(l), v) => Rc::make_mut(l).set(i, &v),
            (list, v) => unreachable!("{v:?} doesn't fit in {list:?}"),
        }
        0
    }

    /// `list[i].field = v` or `list[i].field += v` when the struct has a field of any type.
    pub unsafe extern "C" fn set_part(vm: &mut Vm, node: &Node, list: &mut Value, i: usize, field: usize, v: &mut Value) -> u8 {
        let Kind::Assign(_, op, _) = &node.kind else { unreachable!("only for assignments") };
        match list {
            Value::List(l) => {
                let Value::Struct(_, fields) = &mut Rc::make_mut(l)[i] else { unreachable!("the checker saw a struct") };
                let place = &mut fields.own_mut()[field];
                if op.is_some() {
                    return update(vm, node, place, v);
                }
                *place = v.take();
            }
            Value::Rows(l) => {
                if op.is_some() {
                    let mut now = l.part(i, field);
                    if update(vm, node, &mut now, v) != 0 {
                        return 1;
                    }
                    *v = now;
                }
                Rc::make_mut(l).set_part(i, field, &v.take());
            }
            list => unreachable!("{list:?} has no structs"),
        }
        0
    }

    /// Turns any list into a `List`, for a loop over items of any type. Only until `pack`.
    pub extern "C" fn unpack(list: &mut Value) {
        if !matches!(list, Value::List(_)) {
            *list = Value::List(Rc::new(list.items().collect()));
        }
    }

    /// Keeps a list in the way its items need.
    pub extern "C" fn pack(list: &mut Value) {
        if let Value::List(l) = list {
            if matches!(l.first(), Some(Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Struct(..))) {
                *list = Value::list(std::mem::take(Rc::make_mut(l)));
            }
        }
    }

    /// The caller checked that it is a byte.
    pub extern "C" fn push_byte(list: &mut Value, v: i64) {
        let Value::Bytes(b) = list else { unreachable!("the checker saw bytes") };
        Rc::make_mut(b).push(v as u8);
    }

    pub extern "C" fn push_float(list: &mut Value, v: f64) {
        let Value::Floats(f) = list else { unreachable!("the checker saw floats") };
        Rc::make_mut(f).push(v);
    }

    pub unsafe extern "C" fn pop(list: &mut Value, to: *mut Value) {
        let last = match list {
            Value::Ints(l) => Rc::make_mut(l).pop().map(Value::Int),
            Value::Reals(l) => Rc::make_mut(l).pop().map(Value::Float),
            Value::Bools(l) => Rc::make_mut(l).pop().map(Value::Bool),
            Value::Rows(l) => Rc::make_mut(l).pop(),
            list => list_mut(list).pop(),
        };
        to.write(last.map_or(Value::None, |v| Value::Some(Rc::new(v))));
    }

    /// The result replaces the key.
    pub extern "C" fn remove(map: &mut Value, key: &mut Value) {
        let Value::Map(m) = map else { unreachable!("the checker saw a map") };
        let k = Key(key.take());
        *key = Rc::make_mut(m).remove(&k).map_or(Value::None, |v| Value::Some(Rc::new(v)));
    }

    /// `old += v` and friends for values that aren't plain numbers.
    pub extern "C" fn update(vm: &mut Vm, node: &Node, old: &mut Value, v: &mut Value) -> u8 {
        let Kind::Assign(_, Some(op), _) = &node.kind else { unreachable!("only for `+=` and friends") };
        let v = v.take();
        match (op, &mut *old, &v) {
            // Growing in place keeps `text += ...` in a loop fast.
            (BinOp::Add, Value::Str(a), Value::Str(b)) => a.push_str(b),
            (BinOp::Add, Value::List(a), Value::List(b)) => match Rc::get_mut(a) {
                Some(a) => a.extend_from_slice(b),
                None => *a = Rc::new([a.as_slice(), b].concat()),
            },
            (BinOp::Add, Value::Ints(a), Value::Ints(b)) => grow(a, b),
            (BinOp::Add, Value::Reals(a), Value::Reals(b)) => grow(a, b),
            (BinOp::Add, Value::Bools(a), Value::Bools(b)) => grow(a, b),
            (BinOp::Add, Value::Rows(a), Value::Rows(b)) => Rc::make_mut(a).append(b),
            (BinOp::Add, Value::Bytes(a), Value::Bytes(b)) => Rc::make_mut(a).extend_from_slice(b),
            (BinOp::Add, Value::Floats(a), Value::Floats(b)) => Rc::make_mut(a).extend_from_slice(b),
            (op, a, _) => {
                let r = arith(*op, a, &v, node.span);
                match done(vm, r) {
                    Some(v) => *old = v,
                    None => return 1,
                }
            }
        }
        0
    }

    /// What `?` finds inside `some(...)` or `Ok(...)`, or null for `none` and `Err(...)`.
    pub extern "C" fn inside(v: &Value) -> *const Value {
        match v {
            Value::Some(v) => &**v,
            // `Ok` is the first variant of `Result`.
            Value::Variant(0, _, parts) => &parts[0],
            _ => std::ptr::null(),
        }
    }

    pub extern "C" fn fmod(a: f64, b: f64) -> f64 {
        a % b
    }
}

fn no_key<T>(p: &Program, k: &Value, span: Span) -> Run<T> {
    let mut s = String::new();
    show(p, k, true, &mut s);
    fail(span, format!("the map has no key {s}"))
}

/// Like `total_cmp`, but 0.0 and -0.0 are equal.
fn float_order(a: &f64, b: &f64) -> Ordering {
    if a == b { Ordering::Equal } else { a.total_cmp(b) }
}

/// An order for all values of one type. Unlike `<`, it also covers NaN.
pub fn total_order(a: &Value, b: &Value) -> Ordering {
    use Value::*;
    let lists = |a: &[Value], b: &[Value]| {
        let first = a.iter().zip(b).map(|(a, b)| total_order(a, b)).find(|o| o.is_ne());
        first.unwrap_or(a.len().cmp(&b.len()))
    };
    match (a, b) {
        (Int(a), Int(b)) => a.cmp(b),
        (Float(a), Float(b)) => float_order(a, b),
        (Bool(a), Bool(b)) => a.cmp(b),
        (Str(a), Str(b)) => a.cmp(b),
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(a), Some(b)) => total_order(a, b),
        (List(a), List(b)) => lists(a, b),
        (Struct(_, a), Struct(_, b)) => lists(a, b),
        (Variant(i, _, a), Variant(j, _, b)) => i.cmp(j).then_with(|| lists(a, b)),
        (Map(a), Map(b)) => {
            let pairs = |((k, v), (l, w)): ((Key, Value), (Key, Value))| k.cmp(&l).then_with(|| total_order(&v, &w));
            let first = a.iter().zip(b.iter()).map(pairs).find(|o| o.is_ne());
            first.unwrap_or(a.len().cmp(&b.len()))
        }
        (Fn(a), Fn(b)) => Rc::as_ptr(a).cmp(&Rc::as_ptr(b)),
        (Bytes(a), Bytes(b)) => a.cmp(b),
        (Floats(a), Floats(b)) | (Reals(a), Reals(b)) => {
            let first = a.iter().zip(b.iter()).map(|(a, b)| float_order(a, b)).find(|o| o.is_ne());
            first.unwrap_or(a.len().cmp(&b.len()))
        }
        (Ints(a), Ints(b)) => a.cmp(b),
        (Bools(a), Bools(b)) => a.cmp(b),
        (Rows(a), Rows(b)) => {
            let first = a.fields().zip(b.fields()).map(|(a, b)| total_order(&a, &b)).find(|o| o.is_ne());
            first.unwrap_or(a.len().cmp(&b.len()))
        }
        // One of them is an empty `List`.
        (List(_) | Ints(_) | Reals(_) | Bools(_) | Rows(_), List(_) | Ints(_) | Reals(_) | Bools(_) | Rows(_)) => {
            a.items().len().cmp(&b.items().len())
        }
        _ => Ordering::Equal,
    }
}

fn out_of_range(i: i64, len: usize) -> String {
    let s = if len == 1 { "" } else { "s" };
    let more = if i < 0 && len > 0 { ". The last one is `list[list.len() - 1]`" } else { "" };
    format!("index {i} is out of range: the list has {len} item{s}{more}")
}

/// `a += b`. A shared list is copied only once, with room for everything.
fn grow<T: Copy>(a: &mut Rc<Vec<T>>, b: &[T]) {
    match Rc::get_mut(a) {
        Some(a) => a.extend_from_slice(b),
        None => *a = Rc::new([a.as_slice(), b].concat()),
    }
}

fn list_mut(v: &mut Value) -> &mut Vec<Value> {
    match v {
        Value::List(l) => Rc::make_mut(l),
        v => unreachable!("expected a list, got {v:?}"),
    }
}

fn compare(op: BinOp, l: &Value, r: &Value) -> bool {
    match op {
        BinOp::Eq => return l == r,
        BinOp::Ne => return l != r,
        _ => {}
    }
    let ord = match (l, r) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
        (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
        _ => unreachable!("can't order {l:?} and {r:?}"),
    };
    match op {
        BinOp::Lt => ord == Some(Ordering::Less),
        BinOp::Le => matches!(ord, Some(Ordering::Less | Ordering::Equal)),
        BinOp::Gt => ord == Some(Ordering::Greater),
        _ => matches!(ord, Some(Ordering::Greater | Ordering::Equal)),
    }
}

fn arith(op: BinOp, l: &Value, r: &Value, span: Span) -> Run<Value> {
    Ok(match (l, r) {
        (Value::Int(a), Value::Int(b)) => {
            let v = match op {
                BinOp::Add => a.checked_add(*b),
                BinOp::Sub => a.checked_sub(*b),
                BinOp::Mul => a.checked_mul(*b),
                _ if *b == 0 => return fail(span, "division by zero"),
                BinOp::Div => a.checked_div(*b),
                BinOp::Rem => Some(a.wrapping_rem(*b)),
                op => unreachable!("machine code does {op:?} itself"),
            };
            match v {
                Some(v) => Value::Int(v),
                None => return fail(span, "this result is too large for `int`"),
            }
        }
        (Value::Float(a), Value::Float(b)) => Value::Float(match op {
            BinOp::Add => a + b,
            BinOp::Sub => a - b,
            BinOp::Mul => a * b,
            BinOp::Div => a / b,
            _ => a % b,
        }),
        (Value::Str(a), Value::Str(b)) => Value::Str(Text::from([a.as_str(), b.as_str()].concat())),
        (Value::List(a), Value::List(b)) => Value::List(Rc::new([a.as_slice(), b].concat())),
        (Value::Ints(a), Value::Ints(b)) => Value::Ints(Rc::new([a.as_slice(), b].concat())),
        (Value::Reals(a), Value::Reals(b)) => Value::Reals(Rc::new([a.as_slice(), b].concat())),
        (Value::Bools(a), Value::Bools(b)) => Value::Bools(Rc::new([a.as_slice(), b].concat())),
        (Value::Rows(a), Value::Rows(b)) => {
            let mut all = Rows::clone(a);
            all.append(b);
            Value::Rows(Rc::new(all))
        }
        (list, empty) | (empty, list) if empty.is_empty_list() => list.clone(),
        (Value::Bytes(a), Value::Bytes(b)) => raw([a.as_slice(), b].concat()),
        (Value::Floats(a), Value::Floats(b)) => Value::Floats(Rc::new([a.as_slice(), b].concat())),
        _ => unreachable!("can't calculate with {l:?} and {r:?}"),
    })
}

/// How often a list of this length is repeated, if that is possible.
fn repeats(len: usize, n: i64, span: Span) -> Run<usize> {
    match usize::try_from(n) {
        Ok(times) if times.checked_mul(len).is_some_and(|size| size <= 1 << 30) => Ok(times),
        _ => fail(span, format!("can't repeat this list {n} times")),
    }
}

/// Methods of lists of numbers and bools that are faster without making values of the items.
fn numbers(m: Method, recv: &Value, args: &[Value], span: Span) -> Option<Run<Value>> {
    macro_rules! list {
        ($l:ident, $kind:ident, $item:ident, $order:expr) => {{
            let made = |l| Some(Ok(Value::$kind(Rc::new(l))));
            let found = |v: Option<_>| Some(Ok(v.map_or(Value::None, |x| Value::Some(Rc::new(Value::$item(x))))));
            match (m, args) {
                (Method::ListContains, [Value::$item(x)]) => Some(Ok(Value::Bool($l.contains(x)))),
                (Method::ListReverse, _) => made($l.iter().rev().copied().collect()),
                (Method::ListRepeat, [Value::Int(n)]) => match (repeats($l.len(), *n, span), $l.as_slice()) {
                    (Err(e), _) => Some(Err(e)),
                    (Ok(n), [x]) => made(vec![*x; n]),
                    (Ok(n), _) => made($l.repeat(n)),
                },
                (Method::ListSort, _) => {
                    let mut l = Vec::clone($l);
                    l.sort_by($order);
                    made(l)
                }
                (Method::ListMin, _) => found($l.iter().copied().min_by($order)),
                (Method::ListMax, _) => found($l.iter().copied().max_by($order)),
                (Method::ListSlice, [Value::Int(a), Value::Int(b)]) => {
                    if *a < 0 || a > b || *b > $l.len() as i64 {
                        return Some(fail(span, format!("can't take {a} to {b} of a list with length {}", $l.len())));
                    }
                    made($l[*a as usize..*b as usize].to_vec())
                }
                _ => None,
            }
        }};
    }
    match recv {
        Value::Reals(l) if m == Method::ToPacked(Packed::Floats) => Some(Ok(Value::Floats(l.clone()))),
        Value::Ints(l) => list!(l, Ints, Int, i64::cmp),
        Value::Reals(l) => list!(l, Reals, Float, float_order),
        Value::Bools(l) => list!(l, Bools, Bool, bool::cmp),
        Value::Rows(l) => {
            let made = |l| Some(Ok(Value::Rows(Rc::new(l))));
            match (m, args) {
                (Method::ListReverse, _) => made(l.pick((0..l.len()).rev())),
                (Method::ListSlice, [Value::Int(a), Value::Int(b)]) if *a >= 0 && a <= b && *b <= l.len() as i64 => {
                    made(l.pick(*a as usize..*b as usize))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn method(m: Method, recv: Value, args: &[Value], span: Span) -> Run<Value> {
    let text = |s: String| Value::Str(Text::from(s));
    let list = Value::list;
    let chars = |s: &str| list(s.chars().map(|c| Value::Str((&*c.encode_utf8(&mut [0; 4])).into())).collect());
    let optional = |v: Option<Value>| v.map_or(Value::None, |v| Value::Some(Rc::new(v)));
    let checked = |v: Option<i64>| match v {
        Some(v) => Ok(Value::Int(v)),
        None => fail(span, "this result is too large for `int`"),
    };
    if let Some(v) = numbers(m, &recv, args, span) {
        return v;
    }
    Ok(match (m, &recv, args) {
        (_, Value::Ints(_) | Value::Reals(_) | Value::Bools(_) | Value::Rows(_), _) => {
            return method(m, Value::List(Rc::new(recv.items().collect())), args, span);
        }
        (Method::StrLen, Value::Str(s), _) => Value::Int(s.chars().count() as i64),
        (Method::StrTrim, Value::Str(s), _) => Value::Str(s.trim().into()),
        (Method::StrUpper, Value::Str(s), _) => text(s.to_uppercase()),
        (Method::StrLower, Value::Str(s), _) => text(s.to_lowercase()),
        (Method::StrContains, Value::Str(s), [Value::Str(a)]) => Value::Bool(s.contains(a.as_str())),
        (Method::StrStartsWith, Value::Str(s), [Value::Str(a)]) => Value::Bool(s.starts_with(a.as_str())),
        (Method::StrEndsWith, Value::Str(s), [Value::Str(a)]) => Value::Bool(s.ends_with(a.as_str())),
        (Method::StrSplit, Value::Str(s), [Value::Str(a)]) if a.is_empty() => chars(s),
        (Method::StrSplit, Value::Str(s), [Value::Str(a)]) => {
            list(s.split(a.as_str()).map(|p| Value::Str(p.into())).collect())
        }
        (Method::StrReplace, Value::Str(s), [Value::Str(a), Value::Str(b)]) => text(s.replace(a.as_str(), b)),
        (Method::StrChars, Value::Str(s), _) => chars(s),
        (Method::StrSlice, Value::Str(s), [Value::Int(a), Value::Int(b)]) => {
            let len = s.chars().count();
            if *a < 0 || a > b || *b > len as i64 {
                return fail(span, format!("can't take {a} to {b} of a text with length {len}"));
            }
            text(s.chars().skip(*a as usize).take((b - a) as usize).collect())
        }
        // The position counts characters, like `len` and `slice`.
        (Method::StrFind, Value::Str(s), [Value::Str(a)]) => s
            .find(a.as_str())
            .map_or(Value::None, |i| Value::Some(Rc::new(Value::Int(s[..i].chars().count() as i64)))),
        (Method::StrRepeat, Value::Str(s), [Value::Int(n)]) => {
            let size = usize::try_from(*n).ok().and_then(|n| n.checked_mul(s.len()));
            if size.is_none_or(|size| size > 1 << 30) {
                return fail(span, format!("can't repeat this text {n} times"));
            }
            text(s.repeat(*n as usize))
        }
        (Method::StrLines, Value::Str(s), _) => list(s.lines().map(|l| Value::Str(l.into())).collect()),
        (Method::ListMin, Value::List(l), _) => l
            .iter()
            .min_by(|a, b| total_order(a, b))
            .map_or(Value::None, |v| Value::Some(Rc::new(v.clone()))),
        (Method::ListMax, Value::List(l), _) => l
            .iter()
            .max_by(|a, b| total_order(a, b))
            .map_or(Value::None, |v| Value::Some(Rc::new(v.clone()))),
        (Method::ListLen, Value::List(l), _) => Value::Int(l.len() as i64),
        (Method::ListContains, Value::List(l), [v]) => Value::Bool(l.contains(v)),
        (Method::ListJoin, Value::List(l), [Value::Str(sep)]) => {
            let mut out = String::new();
            for (i, v) in l.iter().enumerate() {
                if i > 0 {
                    out.push_str(sep);
                }
                if let Value::Str(s) = v {
                    out.push_str(s);
                }
            }
            text(out)
        }
        (Method::ListReverse, Value::List(l), _) => list(l.iter().rev().cloned().collect()),
        (Method::ListRepeat, Value::List(l), [Value::Int(n)]) => {
            let n = repeats(l.len(), *n, span)?;
            list(std::iter::repeat_n(l.as_slice(), n).flatten().cloned().collect())
        }
        (Method::ListSort, Value::List(l), _) => {
            let mut l = Vec::clone(l);
            l.sort_by(total_order);
            list(l)
        }
        (Method::ListSlice, Value::List(l), [Value::Int(a), Value::Int(b)]) => {
            if *a < 0 || a > b || *b > l.len() as i64 {
                return fail(span, format!("can't take {a} to {b} of a list with length {}", l.len()));
            }
            list(l[*a as usize..*b as usize].to_vec())
        }
        (Method::IntToHex, Value::Int(i), _) => text(format!("{i:x}")),
        (Method::StrToBytes, Value::Str(s), _) => raw(s.as_bytes().to_vec()),
        (Method::StrFromHex, Value::Str(s), _) => optional(bytes::from_hex(s).map(raw)),
        (Method::StrFromBase64, Value::Str(s), _) => optional(bytes::from_base64(s).map(raw)),
        (Method::BytesToText, Value::Bytes(b), _) => {
            optional(std::str::from_utf8(b).ok().map(|s| Value::Str(s.into())))
        }
        (Method::BytesToHex, Value::Bytes(b), _) => text(bytes::to_hex(b)),
        (Method::BytesToBase64, Value::Bytes(b), _) => text(bytes::to_base64(b)),
        (Method::BytesFind, Value::Bytes(b), [Value::Bytes(part)]) => {
            optional(bytes::find(b, part).map(|i| Value::Int(i as i64)))
        }
        (Method::ToPacked(Packed::Bytes), Value::List(l), _) => {
            let mut out = Vec::with_capacity(l.len());
            for v in l.iter() {
                match v {
                    Value::Int(i @ 0..=255) => out.push(*i as u8),
                    Value::Int(i) => return fail(span, format!("a byte is a number from 0 to 255, not {i}")),
                    v => unreachable!("expected an int, got {v:?}"),
                }
            }
            raw(out)
        }
        (Method::ToPacked(Packed::Floats), Value::List(l), _) => {
            Value::Floats(Rc::new(l.iter().map(|v| if let Value::Float(f) = v { *f } else { 0.0 }).collect()))
        }
        (Method::PackedToList, Value::Bytes(b), _) => Value::Ints(Rc::new(b.iter().map(|b| *b as i64).collect())),
        (Method::PackedToList, Value::Floats(f), _) => Value::Reals(f.clone()),
        (Method::PackedSlice, v, [Value::Int(a), Value::Int(b)]) => {
            let len = match v {
                Value::Bytes(b) => b.len(),
                Value::Floats(f) => f.len(),
                v => unreachable!("expected a packed list, got {v:?}"),
            };
            if *a < 0 || a > b || *b > len as i64 {
                return fail(span, format!("can't take {a} to {b} of a list with length {len}"));
            }
            let range = *a as usize..*b as usize;
            match v {
                Value::Bytes(b) => raw(b[range].to_vec()),
                Value::Floats(f) => Value::Floats(Rc::new(f[range].to_vec())),
                _ => unreachable!("just checked"),
            }
        }
        (Method::IntToFloat, Value::Int(i), _) => Value::Float(*i as f64),
        (Method::IntAbs, Value::Int(i), _) => return checked(i.checked_abs()),
        (Method::FloatToInt, Value::Float(f), _) => {
            // Both limits are exact as floats. NaN fails the test too.
            let fits = *f >= -9223372036854775808.0 && *f < 9223372036854775808.0;
            if !fits {
                return fail(span, format!("{f} doesn't fit in `int`"));
            }
            Value::Int(*f as i64)
        }
        (Method::FloatSqrt, Value::Float(f), _) => Value::Float(f.sqrt()),
        (Method::FloatFloor, Value::Float(f), _) => Value::Float(f.floor()),
        (Method::FloatMath(m), Value::Float(f), _) => Value::Float(m.function()(*f)),
        (Method::FloatPow, Value::Float(a), [Value::Float(b)]) => Value::Float(a.powf(*b)),
        (Method::FloatAtan2, Value::Float(a), [Value::Float(b)]) => Value::Float(a.atan2(*b)),
        (Method::FloatRound, Value::Float(f), _) => Value::Float(f.round()),
        (Method::FloatAbs, Value::Float(f), _) => Value::Float(f.abs()),
        (Method::OptIsSome, v, _) => Value::Bool(matches!(v, Value::Some(_))),
        (Method::MapLen, Value::Map(m), _) => Value::Int(m.len() as i64),
        (Method::MapHas, Value::Map(m), [k]) => Value::Bool(m.has(Key::of(k))),
        (Method::MapGet, Value::Map(m), [k]) => {
            m.get(Key::of(k)).map_or(Value::None, |v| Value::Some(Rc::new(v)))
        }
        (Method::MapKeys, Value::Map(m), _) => list(m.keys().collect()),
        (Method::MapValues, Value::Map(m), _) => list(m.values().collect()),
        (Method::OptIsNone, v, _) => Value::Bool(matches!(v, Value::None)),
        _ => unreachable!("{m:?} doesn't work on {recv:?}"),
    })
}

/// Much faster than the general way, and programs do this a lot.
fn write_int(out: &mut String, i: i64) {
    let mut text = Short::new();
    text.int(i);
    out.push_str(text.as_str());
}

fn write(out: &mut String, text: std::fmt::Arguments) {
    std::fmt::Write::write_fmt(out, text).expect("text can always grow");
}

/// Writes a value as text. `quoted` puts quotes around strings; nested strings always get them.
fn show(p: &Program, v: &Value, quoted: bool, out: &mut String) {
    let items = |vs: &[Value], out: &mut String| {
        for (i, v) in vs.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            show(p, v, true, out);
        }
    };
    match v {
        Value::Int(i) => write_int(out, *i),
        Value::Float(f) => write(out, format_args!("{f:?}")),
        Value::Bool(b) => out.push_str(&b.to_string()),
        Value::Unit => out.push_str("()"),
        Value::None => out.push_str("none"),
        Value::Str(s) if quoted => write(out, format_args!("{s:?}")),
        Value::Str(s) => out.push_str(s),
        Value::Some(v) => {
            out.push_str("some(");
            show(p, v, true, out);
            out.push(')');
        }
        Value::List(l) => {
            out.push('[');
            items(l, out);
            out.push(']');
        }
        Value::Ints(_) | Value::Reals(_) | Value::Bools(_) | Value::Rows(_) => {
            out.push('[');
            for (i, v) in v.items().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                show(p, &v, true, out);
            }
            out.push(']');
        }
        Value::Map(m) if m.is_empty() => out.push_str("[:]"),
        Value::Map(m) => {
            out.push('[');
            for (i, (k, v)) in m.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                show(p, &k.0, true, out);
                out.push_str(": ");
                show(p, &v, true, out);
            }
            out.push(']');
        }
        Value::Fn(_) => out.push_str("<function>"),
        Value::Bytes(b) => write(out, format_args!("bytes({})", bytes::to_hex(b))),
        Value::Floats(f) => write(out, format_args!("floats({f:?})")),
        Value::Struct(id, fields) => {
            let (name, names) = &p.structs[*id as usize];
            out.push_str(name);
            out.push_str(" { ");
            for (i, (n, v)) in names.iter().zip(fields.iter()).enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(n);
                out.push_str(": ");
                show(p, v, true, out);
            }
            out.push_str(" }");
        }
        Value::Variant(i, id, vs) => {
            let (name, variants) = &p.enums[*id as usize];
            write(out, format_args!("{name}.{}", variants[*i as usize]));
            if !vs.is_empty() {
                out.push('(');
                items(vs, out);
                out.push(')');
            }
        }
    }
}
