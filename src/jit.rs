//! Turns the checked program into machine code in memory, using Cranelift.
//!
//! Ints, floats and bools live in registers. Everything else is a `Value` in the frame, which has
//! a place for each variable followed by temporaries. The rules for temporaries:
//!
//! - They are used like a stack. `tmp` is the number in use at this point of the code.
//! - Evaluating a node leaves either nothing on it, or its result as the one new temporary.
//! - Every place that isn't in use holds a value without a pointer, so it can be overwritten, and
//!   a called function can put its frame there. Moving a value out leaves `Value::Unit`.
//!
//! When something fails, the helper in `runtime::rt` has stored the error. The code then jumps to
//! the end of the function, which drops everything in the frame and returns 1.

use crate::ahead::{self, List, Plan, User};
use crate::ast::BinOp;
use crate::check::PRELUDE;
use crate::crash::Table;
use crate::diag::Diag;
use crate::foreign::{self, Word};
use crate::known::{Known, ANY, LENGTH};
use crate::moves;
use crate::start::{self, Memory, Start, MOST_HEAT};
use crate::state::{calm, same, State};
use crate::runtime::{rt, Failure, Value, MAX_CALLS, MAX_FRAME};
use crate::ir::*;
use cranelift_codegen::entity::SecondaryMap;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::SourceLoc;
use cranelift_codegen::ir::types::{F32, F64, I64, I8};
use cranelift_codegen::ir::{
    self, AbiParam, BlockArg, InstBuilder, MemFlagsData, SigRef, Signature, TrapCode, Type, Value as V,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, FuncId, Module};
use crate::text::Text;
use crate::values::{Fields, Map};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const FLAGS: MemFlagsData = MemFlagsData::trusted();
const SIZE: i64 = 16;
/// Where a value keeps its number or pointer.
const PAYLOAD: i32 = 8;

const INT: i64 = 0;
const FLOAT: i64 = 1;
const BOOL: i64 = 2;
const UNIT: i64 = 3;
const NONE: i64 = 4;
/// The first tag with a pointer.
const POINTERS: i64 = 5;
const SOME: i64 = 6;
const STRUCT: i64 = 10;
const VARIANT: i64 = 11;
const LIST: i64 = 7;

// The first fields of `Vm`.
const VM_DEPTH: i32 = 0;
const VM_TOP: i32 = 8;
const VM_LIMIT: i32 = 16;
const VM_ERROR: i32 = 24;

/// Longer literals are built one item at a time instead of in the frame.
const MAX_LITERAL: usize = 64;

/// Where the parts of a struct or a variant start, from its pointer.
const PARTS: i32 = Fields::START as i32;
/// How many bytes a field takes in a list of small structs.
const FIELD: i32 = 8;

/// Where the parts of a shared vector are, from the pointer inside a `Value`. Rust doesn't
/// promise an order, so this looks at a real one. The count is at 0.
#[derive(Clone, Copy)]
struct Layout {
    inner: i32,
    data: i32,
    len: i32,
    cap: i32,
}

impl Layout {
    fn find() -> Layout {
        let mut v = Vec::with_capacity(7);
        v.extend([Value::Int(1), Value::Int(2), Value::Int(3)]);
        let (data, len, cap) = (v.as_ptr() as usize, v.len(), v.capacity());
        let rc = Rc::new(v);
        let list = Value::List(rc.clone());
        let words = |p: *const u8, i: usize| unsafe { *p.cast::<usize>().add(i) };
        let start = words((&raw const list).cast(), 1);
        let inner = Rc::as_ptr(&rc) as usize - start;
        let find = |what| {
            let i = (0..3).find(|i| words(Rc::as_ptr(&rc).cast(), *i) == what);
            (inner + 8 * i.expect("a vector is a pointer, a length and a capacity")) as i32
        };
        assert!(words(start as *const u8, 0) == 2 && len != cap, "the reference count comes first");
        assert!(size_of::<Value>() == SIZE as usize);
        // Packed lists look the same from outside.
        let mut b: Vec<u8> = Vec::with_capacity(7);
        b.extend([1, 2, 3]);
        let words_of = |v: &Vec<u8>| [0, 1, 2].map(|i| words((&raw const *v).cast(), i));
        let of_list = [0, 1, 2].map(|i| words(Rc::as_ptr(&rc).cast(), i));
        let place = |all: [usize; 3], x: usize| all.iter().position(|w| *w == x);
        assert!(place(words_of(&b), b.as_ptr() as usize) == place(of_list, data), "all vectors have one layout");
        assert!(place(words_of(&b), b.len()) == place(of_list, len), "all vectors have one layout");
        Layout { inner: inner as i32, data: find(data), len: find(len), cap: find(cap) }
    }
}

/// A value while generating code.
#[derive(Clone, Copy, Debug)]
enum Val {
    Int(V),
    Float(V),
    Bool(V),
    /// A value that is only a tag.
    Tag(i64),
    /// At this address, and owned by something else. Only good until something can change it.
    Borrow(V, i32),
    /// Owned by the frame.
    Temp(usize),
    /// The fields of a struct. Its type can also come as a `Borrow` or a `Temp`.
    Flat([V; Flat::MOST], Flat),
    /// The code here is never reached.
    Never,
}

#[derive(Clone, Copy)]
enum Slot {
    Var(Variable, Repr),
    Flat([Variable; Flat::MOST], Flat),
    Memory,
    /// Holds unit.
    Nothing,
}

/// How a list keeps numbers or bools next to each other, without a tag for each. `Rows` has several
/// for each item, see `rows.rs`.
#[derive(Clone, Copy, PartialEq)]
enum Tight {
    Bytes,
    Floats,
    Ints,
    Reals,
    Bools,
    Rows(Flat),
}

impl Tight {
    /// For lists of a type with this representation.
    fn of(r: Repr) -> Option<Tight> {
        match r {
            Repr::Int => Some(Tight::Ints),
            Repr::Float => Some(Tight::Reals),
            Repr::Bool => Some(Tight::Bools),
            Repr::Flat(f) => Some(Tight::Rows(f)),
            Repr::Unit | Repr::Boxed => None,
        }
    }

    fn repr(self) -> Repr {
        match self {
            Tight::Bytes | Tight::Ints => Repr::Int,
            Tight::Floats | Tight::Reals => Repr::Float,
            Tight::Bools => Repr::Bool,
            Tight::Rows(f) => Repr::Flat(f),
        }
    }

    /// How many bytes one item takes.
    fn size(self) -> i64 {
        match self {
            Tight::Bytes | Tight::Bools => 1,
            Tight::Rows(f) => FIELD as i64 * f.len as i64,
            _ => 8,
        }
    }

    /// The tag of the list.
    fn tag(self) -> i64 {
        match self {
            Tight::Bytes => 12,
            Tight::Floats => 13,
            Tight::Ints => 14,
            Tight::Reals => 15,
            Tight::Bools => 16,
            Tight::Rows(_) => 17,
        }
    }

    /// The tag, and what else `rt::new_list` has to know.
    fn code(self) -> i64 {
        self.tag() | if let Tight::Rows(f) = self { f.code() } else { 0 }
    }
}

impl From<Packed> for Tight {
    fn from(p: Packed) -> Tight {
        match p {
            Packed::Bytes => Tight::Bytes,
            Packed::Floats => Tight::Floats,
        }
    }
}

/// A step into a place, with its index already worked out.
enum Stepped<'p> {
    Field(usize),
    Index(V, &'p Node),
    Item(Tight, V, &'p Node),
    /// A field of an item in a list of small structs: the kind, the field, and the item.
    Part(Flat, usize, V, &'p Node),
    Key(usize, &'p Node),
    /// A key that is an int in a register.
    Number(V, &'p Node),
}

impl<'p> Stepped<'p> {
    /// Where something without a tag is: the list, the item, and how far into the item.
    fn tight(&self) -> Option<(Tight, V, &'p Node, i32)> {
        match *self {
            Stepped::Item(t, i, n) => Some((t, i, n, 0)),
            Stepped::Part(f, field, i, n) => Some((Tight::Rows(f), i, n, FIELD * field as i32)),
            _ => None,
        }
    }
}

/// What `whole[index]` looks into.
#[derive(Clone, Copy, PartialEq)]
enum Whole {
    List,
    /// A list with any kind of items, which is only known when the program runs.
    Open,
    Map,
    Tight(Tight),
}

/// A `map` or `filter` that happens inside the loop of the list function after it.
struct Stage<'p> {
    n: &'p Node,
    /// The node of the function.
    given: &'p Node,
    f: &'p Func,
    captures: &'p [(Loc, usize)],
    is_map: bool,
}

/// A list in a variable that keeps its place while a loop runs, so these don't have to be loaded
/// again for every item.
struct Held {
    slot: usize,
    list: Variable,
    data: Variable,
    len: V,
}

/// What a test before the loop around this code has shown.
#[derive(Default)]
struct Proof<'p> {
    /// Calculations that fit in an int in every round.
    fits: HashSet<*const Node>,
    /// The nodes that ask for items with an index that is always inside.
    inside: HashSet<User>,
    /// The variable and the index of rows that stay the same, with their items and their length.
    rows: Vec<(usize, &'p Node, V, V)>,
}

/// A loop over a range, with what is known about its variable in every round.
struct Range {
    slot: usize,
    low: V,
    high: V,
    inclusive: bool,
    known: Known,
}

struct Loop {
    exit: ir::Block,
    next: ir::Block,
    tmp: usize,
    provides: usize,
}

struct Jit<'p> {
    module: JITModule,
    p: &'p Program,
    layout: Layout,
    ids: HashMap<*const Func, FuncId>,
    /// The fast versions, for the functions that have one.
    fast: HashMap<*const Func, Option<FuncId>>,
    /// What is still to be compiled, and whether as the fast version.
    todo: Vec<(&'p Func, bool)>,
}

fn new_module() -> (JITModule, Start) {
    let mut flags = settings::builder();
    let check = if cfg!(debug_assertions) { "true" } else { "false" };
    for (name, value) in [
        ("opt_level", "speed"),
        ("enable_verifier", check),
        ("probestack_strategy", "inline"),
        ("enable_probestack", "true"),
        // For `start.rs`.
        ("machine_code_cfg_info", "true"),
    ] {
        flags.set(name, value).expect("a known setting");
    }
    let isa = cranelift_native::builder().expect("Fire supports this processor");
    let isa = isa.finish(settings::Flags::new(flags)).expect("the settings go together");
    let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
    let start = Start::default();
    // Other processors need more care with new code.
    if cfg!(target_arch = "x86_64") {
        builder.memory_provider(Box::new(Memory::new(&start)));
    }
    (JITModule::new(builder), start)
}

/// A few small functions with a module of their own. Their code is never freed.
pub struct Small {
    pub module: JITModule,
    start: Start,
    table: Table,
}

impl Small {
    pub fn new() -> Small {
        let (module, start) = new_module();
        Small { module, start, table: Table::default() }
    }

    pub fn add(&mut self, sig: Signature, build: impl FnOnce(&mut FunctionBuilder)) -> FuncId {
        let id = self.module.declare_anonymous_function(&sig).expect("a valid signature");
        let (mut ctx, mut fctx) = (self.module.make_context(), FunctionBuilderContext::new());
        ctx.func.signature = sig;
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
        build(&mut b);
        b.seal_all_blocks();
        b.finalize(self.module.target_config());
        start::define(&mut self.module, &self.start, id, &mut ctx);
        self.table.note(&self.module, id, &ctx);
        id
    }

    /// Where the functions are.
    pub fn finish(mut self, ids: &[FuncId]) -> Vec<*const u8> {
        let frames = self.table.place(&mut self.module);
        self.module.finalize_definitions().expect("memory for the code");
        self.table.register(&self.module, frames);
        ids.iter().map(|id| self.module.get_finalized_function(*id)).collect()
    }
}

/// Makes a function out of finished machine code.
#[cfg(all(unix, target_arch = "x86_64"))]
pub fn raw(code: &[u8]) -> *const u8 {
    let (mut module, _) = new_module();
    let id = module.declare_anonymous_function(&module.make_signature()).expect("a valid signature");
    module.define_function_bytes(id, 16, code, &[]).expect("the code is valid");
    module.finalize_definitions().expect("memory for the code");
    module.get_finalized_function(id)
}

/// Compiles these functions and everything they use. The code is never freed.
pub fn compile<'p>(p: &'p Program, roots: impl Iterator<Item = &'p Func>) -> Result<(), Diag> {
    let (module, start) = new_module();
    let mut table = Table::default();
    // Only a crash in a library looks at the frames.
    let watched = !p.libraries.is_empty();
    let mut jit = Jit { module, p, layout: Layout::find(), ids: HashMap::new(), fast: HashMap::new(), todo: vec![] };
    for f in roots {
        jit.id(f);
    }
    let mut done = Vec::new();
    let mut ctx = jit.module.make_context();
    let mut fctx = FunctionBuilderContext::new();
    while let Some((f, fast)) = jit.todo.pop() {
        let id = if fast { jit.fast_id(f).expect("it has one") } else { jit.id(f) };
        ctx.func.signature = jit.signature(f, fast);
        Gen::new(FunctionBuilder::new(&mut ctx.func, &mut fctx), &mut jit, f, fast).function()?;
        start::define(&mut jit.module, &start, id, &mut ctx);
        if watched {
            table.note(&jit.module, id, &ctx);
        }
        jit.module.clear_context(&mut ctx);
        if fast {
            continue;
        }
        // Rust calls this one, with everything in the frame.
        let mut sig = jit.module.make_signature();
        sig.params = vec![AbiParam::new(I64); 2];
        sig.returns = vec![AbiParam::new(I8)];
        let entry = jit.module.declare_anonymous_function(&sig).expect("a valid signature");
        ctx.func.signature = sig;
        jit.entry(FunctionBuilder::new(&mut ctx.func, &mut fctx), f, id);
        start::define(&mut jit.module, &start, entry, &mut ctx);
        if watched {
            table.note(&jit.module, entry, &ctx);
        }
        jit.module.clear_context(&mut ctx);
        done.push((f, entry));
    }
    let frames = if watched { table.place(&mut jit.module) } else { None };
    jit.module.finalize_definitions().expect("memory for the code");
    table.register(&jit.module, frames);
    for (f, entry) in done {
        f.entry.set(jit.module.get_finalized_function(entry));
    }
    Ok(())
}

fn register(r: Repr) -> Option<Type> {
    match r {
        Repr::Int => Some(I64),
        Repr::Float => Some(F64),
        Repr::Bool => Some(I8),
        Repr::Unit | Repr::Flat(_) | Repr::Boxed => None,
    }
}

/// What one value with this representation is made of, when it isn't in memory.
fn pieces(r: Repr) -> impl Iterator<Item = Repr> {
    let len = if let Repr::Flat(f) = r { f.len } else { register(r).is_some() as usize };
    (0..len).map(move |i| if let Repr::Flat(f) = r { f.field(i) } else { r })
}

fn registers(r: Repr) -> impl Iterator<Item = Type> {
    pieces(r).map(|r| register(r).expect("a scalar"))
}

fn in_registers(r: Repr) -> bool {
    registers(r).next().is_some()
}

fn field_offset(i: usize) -> i32 {
    PARTS + (i as i64 * SIZE) as i32
}

/// The slots that are filled before the function starts.
fn filled(f: &Func) -> impl Iterator<Item = (usize, Repr)> + '_ {
    (0..f.params).chain(f.captured.iter().copied()).map(|i| (i, f.repr(f.slots[i])))
}

fn load_scalar(b: &mut FunctionBuilder, r: Repr, at: V, offset: i32) -> V {
    match r {
        Repr::Bool => b.ins().load(I8, FLAGS, at, offset + 1),
        r => b.ins().load(register(r).expect("a scalar"), FLAGS, at, offset + PAYLOAD),
    }
}

fn store_scalar(b: &mut FunctionBuilder, r: Repr, v: V, at: V, offset: i32) {
    let head = match r {
        Repr::Int => b.ins().iconst(I64, INT),
        Repr::Float => b.ins().iconst(I64, FLOAT),
        _ => {
            let v = b.ins().uextend(I64, v);
            let v = b.ins().ishl_imm_u(v, 8);
            b.ins().bor_imm_u(v, BOOL)
        }
    };
    // All eight bytes, so that a copy can read them at once.
    b.ins().store(FLAGS, head, at, offset);
    if r != Repr::Bool {
        b.ins().store(FLAGS, v, at, offset + PAYLOAD);
    }
}

/// Whether evaluating this can't change any variable. It may fail.
fn quiet(n: &Node) -> bool {
    match &n.kind {
        Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Str(_) | Kind::Unit | Kind::None | Kind::Load(_) => true,
        Kind::Field(x, _) | Kind::Not(x) | Kind::Neg(x) | Kind::Some(x) => quiet(x),
        Kind::Index(a, b) | Kind::Key(a, b) | Kind::Item(_, a, b) | Kind::Binary(_, a, b) => quiet(a) && quiet(b),
        Kind::Method(m, x, args) => !m.calls() && quiet(x) && args.iter().all(quiet),
        _ => false,
    }
}

/// The texts that this one is put together from.
fn texts(n: &Node) -> Option<&[Node]> {
    match &n.kind {
        Kind::Str(_) => Some(std::slice::from_ref(n)),
        Kind::Interp(xs) | Kind::CallBuiltin(Builtin::Str, xs) => Some(xs),
        _ => None,
    }
}

/// Whether the machine code itself adds this to the end of a text.
fn is_short(s: &str) -> bool {
    (1..=8).contains(&s.len())
}

/// How often the body of a loop probably runs, how seldom a version of it is needed that was made for
/// the worst case, and how seldom one of several branches. All as a power of two.
const LOOP: i32 = 4;
const RARE: i32 = 6;
const HALF: i32 = 1;

/// The most work that is done for nothing to save a jump.
const MOST_BOTH: usize = 4;

const MOST_ITEMS: i64 = 1 << 56;

/// The only thing in a block.
fn one(n: &Node) -> &Node {
    match &n.kind {
        Kind::Block(xs, _) if xs.len() == 1 => one(&xs[0]),
        _ => n,
    }
}

/// Finds the calculations and items in a condition that is always evaluated as a whole.
fn always<'a>(n: &'a Node, found: &mut Vec<&'a Node>) {
    match &n.kind {
        Kind::Binary(op, a, b) if !matches!(op, BinOp::And | BinOp::Or | BinOp::Coalesce) => {
            if !op.is_comparison() {
                found.push(n);
            }
            always(a, found);
            always(b, found);
        }
        Kind::Index(list, i) | Kind::Item(_, list, i) => {
            found.push(n);
            always(list, found);
            always(i, found);
        }
        _ => {}
    }
}

/// The items of lists in variables that this condition read when it was true, and the decimal
/// numbers that it multiplied.
fn read_by<'a>(f: &Func, c: &'a Node, found: &mut Vec<&'a Node>) {
    if let Kind::Binary(BinOp::And, a, b) = &c.kind {
        read_by(f, a, found);
        return read_by(f, b, found);
    }
    let mut all = vec![];
    always(c, &mut all);
    found.extend(all.into_iter().filter(|n| match &n.kind {
        Kind::Index(l, _) | Kind::Item(_, l, _) => matches!(l.kind, Kind::Load(Loc::Local(_))),
        Kind::Binary(op, ..) => is_slow(f, n, op),
        _ => false,
    }));
}

/// Whether to keep the result of this calculation for the body of a loop.
fn is_slow(f: &Func, n: &Node, op: &BinOp) -> bool {
    matches!(op, BinOp::Mul | BinOp::Div) && f.repr(n.ty) == Repr::Float
}

/// Something that the condition of a loop reads or calculates, and that the body needs again.
struct Read<'p> {
    first: &'p Node,
    again: Vec<&'p Node>,
    parts: Vec<Variable>,
    /// Whether there already is code that puts it into these variables.
    done: bool,
}

fn has_variable(n: &Node, slot: usize) -> bool {
    let (mut inside, mut here) = (false, false);
    moves::parts(n, &mut |x, _| inside |= has_variable(x, slot), &mut |i| here |= i == slot);
    inside || here
}

/// Finds where the body of a loop reads items that the condition has just read, before anything
/// changes them. Gives the node in the condition and the one in the body.
fn read_again<'a>(f: &Func, c: &'a Node, body: &'a Node) -> Vec<(&'a Node, &'a Node)> {
    fn find<'a>(n: &'a Node, read: &[&'a Node], found: &mut Vec<(&'a Node, &'a Node)>) {
        match read.iter().find(|r| same(r, n)) {
            Some(r) => found.push((r, n)),
            None => moves::parts(n, &mut |x, _| find(x, read, found), &mut |_| {}),
        }
    }
    let (mut read, mut found) = (vec![], vec![]);
    read_by(f, c, &mut read);
    let body = one(body);
    let steps = if let Kind::Block(xs, _) = &body.kind { xs } else { std::slice::from_ref(body) };
    for x in steps {
        let changed = match &x.kind {
            Kind::Let(slot, v) if quiet(v) => {
                find(v, &read, &mut found);
                *slot
            }
            Kind::Assign(Place { root: Loc::Local(slot), steps, .. }, _, v) if quiet(v) => {
                let calm = steps.iter().all(|s| match s {
                    Step::Field(..) => true,
                    Step::Index(i) | Step::Item(_, i) | Step::Key(i) => quiet(i),
                });
                if !calm {
                    break;
                }
                find(v, &read, &mut found);
                *slot
            }
            Kind::If(c, ..) if quiet(c) => {
                find(c, &read, &mut found);
                break;
            }
            _ => break,
        };
        read.retain(|r| !has_variable(r, changed));
    }
    found
}

/// For a number that is some variable times `a` plus `b`: the variable, `a`, `b`, and between which
/// numbers the variable has to be so that everything on the way fits in an int.
fn line(n: &Node) -> Option<(usize, i128, i128, i64, i64)> {
    let whole = |n: &Node| if let Kind::Int(i) = n.kind { Some(i as i128) } else { None };
    let (slot, a, b, low, high) = match &n.kind {
        Kind::Load(Loc::Local(i)) => return Some((*i, 1, 0, i64::MIN, i64::MAX)),
        Kind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), x, y) => {
            let (x, by) = match (whole(x), whole(y)) {
                (_, Some(by)) => (x, by),
                (Some(by), _) if *op != BinOp::Sub => (y, by),
                _ => return None,
            };
            let (slot, a, b, low, high) = line(x)?;
            match op {
                BinOp::Add => (slot, a, b + by, low, high),
                BinOp::Sub => (slot, a, b - by, low, high),
                _ if (1..=1 << 32).contains(&by) => (slot, a.checked_mul(by)?, b.checked_mul(by)?, low, high),
                _ => return None,
            }
        }
        _ => return None,
    };
    // `a` is at least 1.
    let least = (i64::MIN as i128 - b).div_euclid(a) + ((i64::MIN as i128 - b).rem_euclid(a) != 0) as i128;
    let most = (i64::MAX as i128 - b).div_euclid(a);
    let (low, high) = (least.max(low as i128), most.min(high as i128));
    (low <= high && a < 1 << 64).then_some((slot, a, b, low as i64, high as i64))
}

/// Adds everything that is calculated in here.
fn mark(n: &Node, all: &mut HashSet<*const Node>) {
    if let Kind::Binary(_, a, b) = &n.kind {
        all.insert(n);
        mark(a, all);
        mark(b, all);
    }
}

/// Whether this only reads something that is already there.
fn plain(n: &Node) -> bool {
    match &n.kind {
        Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Load(Loc::Local(_)) => true,
        Kind::Struct(_, fields) => fields.iter().all(|(_, x)| plain(x)),
        _ => false,
    }
}

/// How much code this function is, if it is so simple that its code can be used in place of a call:
/// only numbers, bools and structs of them, and nothing that jumps out of it.
fn simple(f: &Func) -> Option<usize> {
    fn all<'a>(f: &Func, ns: impl IntoIterator<Item = &'a Node>) -> Option<usize> {
        ns.into_iter().try_fold(1, |sum, n| Some(sum + size(f, n)?))
    }
    fn size(f: &Func, n: &Node) -> Option<usize> {
        let inside = match &n.kind {
            Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Load(Loc::Local(_)) => Some(1),
            Kind::Binary(_, a, b) => all(f, [&**a, &**b]),
            Kind::Not(x) | Kind::Neg(x) => all(f, [&**x]),
            Kind::If(c, a, Some(b)) => all(f, [&**c, &**a, &**b]),
            Kind::Method(m, x, args) if !m.calls() => all(f, std::iter::once(&**x).chain(args)),
            Kind::CallFn(_, args) => all(f, args),
            Kind::Struct(_, fields) => all(f, fields.iter().map(|(_, x)| x)),
            Kind::Field(x, _) => all(f, [&**x]),
            // These have no value, but the one at the end of a block has.
            Kind::Let(_, x) => return all(f, [&**x]),
            Kind::Assign(Place { root: Loc::Local(_), steps, .. }, _, x)
                if matches!(steps.as_slice(), [] | [Step::Field(..)]) =>
            {
                return all(f, [&**x]);
            }
            Kind::Block(ns, true) => all(f, ns),
            _ => None,
        };
        inside.filter(|_| in_registers(f.repr(n.ty)))
    }
    let numbers = f.slots.iter().all(|t| in_registers(f.repr(*t)));
    if f.in_memory || !numbers || !in_registers(f.repr(f.ret)) {
        return None;
    }
    size(f, &f.body)
}

/// A function with at most this much code is put in the place of a call, and only so much in one function.
const SMALL: usize = 40;
const MOST_INLINE: usize = 4000;
/// The size of functions of which a loop over a list does several in each round.
const SMALL_ROUND: usize = 16;

/// How much code of itself and others a function may get that calls itself, in how many levels.
const MOST_UNROLL: usize = 600;
const LEVELS: usize = 6;

/// The functions that this node calls by name.
fn calls(n: &Node, found: &mut Vec<usize>) {
    if let Kind::CallFn(id, _) = n.kind {
        found.push(id);
    }
    moves::parts(n, &mut |x, _| calls(x, found), &mut |_| {});
}

/// Whether this function only calculates with numbers, together with all the ones it calls, and
/// calls itself in the end. Running it a second time gives the same, so it has a fast version that
/// only says that something went wrong. Then the exact version finds out what.
fn is_fast(p: &Program, f: &Func) -> bool {
    fn plain(f: &Func, n: &Node) -> bool {
        let number = |n: &Node| matches!(f.repr(n.ty), Repr::Int | Repr::Float | Repr::Bool);
        let mut fine = match &n.kind {
            Kind::Binary(_, a, b) => number(a) && number(b),
            Kind::Not(x) | Kind::Neg(x) => number(x),
            Kind::Method(m, ..) => matches!(
                m,
                Method::IntToFloat | Method::IntWrapAdd | Method::IntWrapSub | Method::IntWrapMul | Method::IntCountOnes
                    | Method::FloatSqrt | Method::FloatAbs | Method::FloatMath(_) | Method::FloatPow | Method::FloatAtan2
            ),
            _ => true,
        };
        moves::parts(n, &mut |x, _| fine = fine && plain(f, x), &mut |_| {});
        fine
    }
    let mut seen: Vec<usize> = vec![];
    let mut todo = vec![];
    if !f.captured.is_empty() || simple(f).is_none() || !plain(f, &f.body) {
        return false;
    }
    calls(&f.body, &mut todo);
    let mut again = false;
    while let Some(id) = todo.pop() {
        let g = &*p.fns[id];
        again |= std::ptr::eq(g, f);
        if !std::ptr::eq(g, f) && !seen.contains(&id) {
            if seen.len() > 20 || simple(g).is_none() || !plain(g, &g.body) {
                return false;
            }
            seen.push(id);
            calls(&g.body, &mut todo);
        }
    }
    again
}

/// In how many levels the code of functions takes the place of calls in the fast version of this
/// one, so that fewer real calls are left.
fn unroll(p: &Program, f: &Func) -> usize {
    let mut level = vec![f];
    let (mut total, mut levels) = (0, 0);
    while levels < LEVELS && !level.is_empty() {
        let mut next = vec![];
        level.iter().for_each(|f| calls(&f.body, &mut next));
        level = next.into_iter().map(|id| &*p.fns[id]).collect();
        total += level.iter().map(|f| simple(f).unwrap_or(MOST_UNROLL)).sum::<usize>();
        if total > MOST_UNROLL {
            break;
        }
        levels += 1;
    }
    levels
}

impl<'p> Jit<'p> {
    /// Scalars are passed in registers and the rest in the frame, which starts with the parameters.
    /// The fast version only gets how many calls are active, and numbers.
    fn signature(&self, f: &Func, fast: bool) -> Signature {
        let mut sig = Signature::new(CallConv::Tail);
        sig.params = vec![AbiParam::new(I64); if fast { 1 } else { 3 }];
        sig.params.extend(filled(f).flat_map(|(_, r)| registers(r)).map(AbiParam::new));
        sig.returns = vec![AbiParam::new(I8)];
        sig.returns.extend(registers(f.repr(f.ret)).map(AbiParam::new));
        sig
    }

    fn id(&mut self, f: &'p Func) -> FuncId {
        if let Some(id) = self.ids.get(&(f as *const Func)) {
            return *id;
        }
        let sig = self.signature(f, false);
        let id = self.module.declare_anonymous_function(&sig).expect("a valid signature");
        self.ids.insert(f, id);
        self.todo.push((f, false));
        id
    }

    /// The fast version of a function, if it has one.
    fn fast_id(&mut self, f: &'p Func) -> Option<FuncId> {
        if let Some(id) = self.fast.get(&(f as *const Func)) {
            return *id;
        }
        if is_fast(self.p, f) {
            return Some(self.make_fast(f));
        }
        self.fast.insert(f, None);
        None
    }

    /// The same for a function that is called by a fast version. It only calculates too.
    fn make_fast(&mut self, f: &'p Func) -> FuncId {
        if let Some(Some(id)) = self.fast.get(&(f as *const Func)) {
            return *id;
        }
        let sig = self.signature(f, true);
        let id = self.module.declare_anonymous_function(&sig).expect("a valid signature");
        self.todo.push((f, true));
        self.fast.insert(f, Some(id));
        id
    }

    fn entry(&mut self, mut b: FunctionBuilder, f: &'p Func, id: FuncId) {
        let start = b.create_block();
        b.append_block_params_for_function_params(start);
        b.switch_to_block(start);
        let (vm, base) = (b.block_params(start)[0], b.block_params(start)[1]);
        let depth = b.ins().load(I64, FLAGS, vm, VM_DEPTH);
        let mut args = vec![vm, base, depth];
        for (i, r) in filled(f) {
            let offset = (i as i64 * SIZE) as i32;
            if let Repr::Flat(flat) = r {
                let fields = b.ins().load(I64, FLAGS, base, offset + PAYLOAD);
                args.extend((0..flat.len).map(|i| load_scalar(&mut b, flat.field(i), fields, field_offset(i))));
                let at = b.ins().iadd_imm_s(base, offset as i64);
                self.helper(&mut b, rt::drop as *const u8, at, None);
            } else if register(r).is_some() {
                args.push(load_scalar(&mut b, r, base, offset));
            }
        }
        let end = self.fast_id(f).map(|fast| {
            let fast = self.module.declare_func_in_func(fast, b.func);
            let call = b.ins().call(fast, &args[2..]);
            let results = b.inst_results(call).to_vec();
            let (exact, end) = (b.create_block(), b.create_block());
            for v in &results {
                let t = b.func.dfg.value_type(*v);
                b.append_block_param(end, t);
            }
            let values: Vec<BlockArg> = results.iter().map(|v| BlockArg::Value(*v)).collect();
            b.set_cold_block(exact);
            b.ins().brif(results[0], exact, &[], end, &values);
            b.switch_to_block(exact);
            end
        });
        let callee = self.module.declare_func_in_func(id, b.func);
        let call = b.ins().call(callee, &args);
        let mut results = b.inst_results(call).to_vec();
        if let Some(end) = end {
            let values: Vec<BlockArg> = results.iter().map(|v| BlockArg::Value(*v)).collect();
            b.ins().jump(end, &values);
            b.switch_to_block(end);
            results = b.block_params(end).to_vec();
        }
        let at = if f.in_memory { f.slots.len() } else { 0 };
        let at = (at as i64 * SIZE) as i32;
        match f.repr(f.ret) {
            Repr::Flat(flat) => {
                // After a failure nothing may be left in the frame.
                let (ok, end) = (b.create_block(), b.create_block());
                b.ins().brif(results[0], end, &[], ok, &[]);
                b.switch_to_block(ok);
                let len = b.ins().iconst(I64, flat.len as i64);
                let fields = self.helper(&mut b, rt::fields as *const u8, len, Some(I64)).expect("returns an address");
                for (i, v) in results[1..].iter().enumerate() {
                    store_scalar(&mut b, flat.field(i), *v, fields, field_offset(i));
                }
                let head = b.ins().iconst(I64, STRUCT | (flat.id as i64) << 32);
                b.ins().store(FLAGS, head, base, at);
                b.ins().store(FLAGS, fields, base, at + PAYLOAD);
                b.ins().jump(end, &[]);
                b.switch_to_block(end);
            }
            r if register(r).is_some() => store_scalar(&mut b, r, results[1], base, at),
            _ => {}
        }
        b.ins().return_(&[results[0]]);
        b.seal_all_blocks();
        b.finalize(self.module.target_config());
    }

    /// Calls a function in `runtime::rt` with one argument.
    fn helper(&mut self, b: &mut FunctionBuilder, f: *const u8, arg: V, ret: Option<Type>) -> Option<V> {
        let mut sig = self.module.make_signature();
        sig.params = vec![AbiParam::new(I64)];
        sig.returns = ret.iter().map(|t| AbiParam::new(*t)).collect();
        let sig = b.import_signature(sig);
        let f = b.ins().iconst(I64, f as i64);
        let call = b.ins().call_indirect(sig, f, &[arg]);
        b.inst_results(call).first().copied()
    }
}

/// A place for a variable.
fn slot(b: &mut FunctionBuilder, r: Repr) -> Slot {
    match r {
        Repr::Boxed => Slot::Memory,
        Repr::Unit => Slot::Nothing,
        Repr::Flat(f) => {
            let mut vars = [Variable::from_u32(0); Flat::MOST];
            for (var, t) in vars.iter_mut().zip(registers(r)) {
                *var = b.declare_var(t);
            }
            Slot::Flat(vars, f)
        }
        r => Slot::Var(b.declare_var(register(r).expect("a scalar")), r),
    }
}

fn variables(s: &Slot) -> &[Variable] {
    match s {
        Slot::Var(var, _) => std::slice::from_ref(var),
        Slot::Flat(vars, f) => &vars[..f.len],
        Slot::Memory | Slot::Nothing => &[],
    }
}

/// What only the fast version of a function has. It has no frame and no `vm`.
struct Fast {
    /// In how many levels the code of functions takes the place of calls.
    levels: usize,
    /// A call of the function itself at its end jumps here, after setting these.
    head: ir::Block,
    depth: Variable,
    params: Vec<Variable>,
}

struct Gen<'a, 'p> {
    b: FunctionBuilder<'a>,
    jit: &'a mut Jit<'p>,
    p: &'p Program,
    f: &'p Func,
    layout: Layout,
    vm: V,
    base: V,
    depth: V,
    slots: Vec<Slot>,
    /// The places in `f` that take the value out of a variable.
    moves: HashSet<*const Node>,
    /// Slots in this function's own frame. Temporaries come after them.
    frame: usize,
    /// Functions whose code is being put in the place of a call, and how much of that there is.
    inline: Vec<*const Func>,
    inline_size: usize,
    /// Set for the fast version of a function.
    fast: Option<Fast>,
    /// Whether this is the exact version of a function with a fast one, which has failed.
    exact: bool,
    tmp: usize,
    max_tmp: usize,
    loops: Vec<Loop>,
    held: Vec<Held>,
    /// Where an int was found in the map in a variable. Programs often read `m[k]` and then change it.
    /// This can be wrong, so the key there is always compared.
    looked: Vec<(usize, &'p Node, Variable)>,
    /// How often the code that is being made probably runs, as a power of two.
    heat: i32,
    /// What the conditions of the loops around this read, for use in their bodies.
    read: Vec<Read<'p>>,
    /// Numbers that are another one plus a fixed number, without an overflow.
    moved: HashMap<V, (V, i128)>,
    /// Whether this is the first part of the condition at the end of a loop's round.
    early: bool,
    /// Blocks to which all jumps were there before the end of the function.
    sealed: SecondaryMap<ir::Block, bool>,
    /// Of these, the ones that nothing else shares while the loop runs.
    owned: Vec<usize>,
    proof: Proof<'p>,
    /// Nodes in a condition whose values the code after it can use again.
    seen: Vec<(&'p Node, Val)>,
    /// Set while such a condition is evaluated.
    noted: Option<Vec<(&'p Node, Val)>>,
    /// What is known here about the ints in variables, and about values.
    known: State,
    facts: SecondaryMap<V, Known>,
    /// Where to go when something fails, for each `provide` around this code.
    fails: Vec<ir::Block>,
    /// Blocks that leave a `provide` and go on to the second block.
    leaves: Vec<(ir::Block, ir::Block)>,
    done: ir::Block,
    sigs: Vec<(Vec<Type>, Option<Type>, SigRef)>,
}

impl<'a, 'p> Gen<'a, 'p> {
    fn new(mut b: FunctionBuilder<'a>, jit: &'a mut Jit<'p>, f: &'p Func, fast: bool) -> Self {
        let start = b.create_block();
        b.append_block_params_for_function_params(start);
        b.switch_to_block(start);
        let params = b.block_params(start).to_vec();
        let slots: Vec<Slot> =
            f.slots.iter().map(|t| if f.in_memory { Slot::Memory } else { slot(&mut b, f.repr(*t)) }).collect();
        let (first, regs) = params.split_at(if fast { 1 } else { 3 });
        let vars: Vec<Variable> = filled(f).flat_map(|(i, _)| variables(&slots[i])).copied().collect();
        for (var, x) in vars.iter().zip(regs) {
            b.def_var(*var, *x);
        }
        let (fail, done) = (b.create_block(), b.create_block());
        b.set_cold_block(fail);
        let exact = !fast && jit.fast_id(f).is_some();
        let (mut vm, mut base, mut depth) = (first[0], first[0], first[0]);
        let fast = fast.then(|| {
            let (head, var) = (b.create_block(), b.declare_var(I64));
            b.def_var(var, depth);
            b.ins().jump(head, &[]);
            b.switch_to_block(head);
            depth = b.use_var(var);
            Fast { levels: unroll(jit.p, f), head, depth: var, params: vars }
        });
        if fast.is_none() {
            (vm, base, depth) = (first[0], first[1], first[2]);
        }
        let (p, layout) = (jit.p, jit.layout);
        Gen {
            b,
            jit,
            p,
            f,
            layout,
            vm,
            base,
            depth,
            moves: moves::last_reads(f),
            // Variables in registers need no room.
            frame: if slots.iter().any(|s| matches!(s, Slot::Memory)) { slots.len() } else { 0 },
            inline: vec![f],
            inline_size: 0,
            fast,
            exact,
            slots,
            tmp: 0,
            max_tmp: 0,
            loops: vec![],
            held: vec![],
            looked: vec![],
            heat: 0,
            read: vec![],
            moved: HashMap::new(),
            early: false,
            sealed: SecondaryMap::new(),
            owned: vec![],
            proof: Proof::default(),
            seen: vec![],
            noted: None,
            known: State::new(f.slots.len()),
            facts: SecondaryMap::with_default(ANY),
            fails: vec![fail],
            leaves: vec![],
            done,
            sigs: vec![],
        }
    }

    fn function(mut self) -> Result<(), Diag> {
        let f = self.f;
        let ret = f.repr(f.ret);
        let results: Vec<V> = match ret {
            Repr::Boxed => vec![self.b.append_block_param(self.done, I64), self.b.append_block_param(self.done, I64)],
            r => registers(r).map(|t| self.b.append_block_param(self.done, t)).collect(),
        };
        if let Some(fast) = &self.fast {
            // Close to the limit, the exact version counts. The code of functions in place of calls
            // goes some levels deeper, and `call_fast` one more.
            let most = MAX_CALLS as i64 - fast.levels as i64 - 1;
            let deep = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, self.depth, most);
            self.give_up_if(deep);
            self.last(&f.body);
        } else {
            let v = self.eval(&f.body);
            self.leave(v);
        }

        for (from, to) in std::mem::take(&mut self.leaves) {
            self.b.switch_to_block(from);
            self.rt(rt::pop_env as *const u8, &[self.vm], None);
            self.jump(to, &[]);
        }

        self.b.switch_to_block(self.done);
        if !f.in_memory {
            self.clear_slots();
        }
        let status = self.b.ins().iconst(I8, 0);
        if ret == Repr::Boxed {
            let at = if f.in_memory { f.slots.len() } else { 0 };
            self.put(self.base, (at as i64 * SIZE) as i32, (results[0], results[1]));
            self.b.ins().return_(&[status]);
        } else {
            self.b.ins().return_(&[&[status], results.as_slice()].concat());
        }

        self.b.switch_to_block(self.fails[0]);
        let frame = self.frame + self.max_tmp;
        if self.fast.is_none() {
            let n = self.int(frame as i64);
            self.rt(rt::clear as *const u8, &[self.base, n], None);
        }
        let mut out = vec![self.b.ins().iconst(I8, 1)];
        out.extend(self.in_pieces(Val::Never, ret));
        self.b.ins().return_(&out);
        self.seal();
        let config = self.jit.module.target_config();
        self.b.finalize(config);
        if frame > MAX_FRAME {
            return Err(Diag::new(f.body.span, "this function is too large"));
        }
        Ok(())
    }

    fn clear_slots(&mut self) {
        let boxed: Vec<usize> = (0..self.slots.len()).filter(|i| matches!(self.slots[*i], Slot::Memory)).collect();
        if boxed.len() > 6 {
            let n = self.int(self.slots.len() as i64);
            self.rt(rt::clear as *const u8, &[self.base, n], None);
            return;
        }
        for i in boxed {
            self.drop_at(self.base, (i as i64 * SIZE) as i32);
        }
    }

    // ---- small helpers ----

    fn int(&mut self, i: i64) -> V {
        self.b.ins().iconst(I64, i)
    }

    /// A number to compare with. One that is too large for an instruction would be read from memory
    /// in every round of a loop. On this way it is made once and stays in a register.
    fn limit(&mut self, i: i64) -> V {
        if self.heat < LOOP || i32::try_from(i).is_ok() {
            return self.int(i);
        }
        let v = self.b.ins().f64const(ir::immediates::Ieee64::with_bits(i as u64));
        self.b.ins().bitcast(I64, ir::MemFlagsData::new(), v)
    }

    /// The address of something that outlives the code.
    fn pin<T>(&mut self, x: &T) -> V {
        self.int(x as *const T as i64)
    }

    fn load(&mut self, at: V, offset: i32) -> V {
        self.b.ins().load(I64, FLAGS, at, offset)
    }

    fn jump(&mut self, to: ir::Block, args: &[V]) {
        let args: Vec<BlockArg> = args.iter().map(|v| BlockArg::Value(*v)).collect();
        self.b.ins().jump(to, &args);
    }

    fn branch(&mut self, c: V, yes: ir::Block, no: ir::Block) {
        self.b.ins().brif(c, yes, &[], no, &[]);
    }

    /// Goes on in a new block. Used after a jump away, so it is never reached.
    fn never(&mut self) -> Val {
        let b = self.b.create_block();
        self.b.switch_to_block(b);
        Val::Never
    }

    /// Calls one of the functions in `runtime::rt`.
    fn rt(&mut self, f: *const u8, args: &[V], ret: Option<Type>) -> Option<V> {
        let f = self.int(f as i64);
        self.rt_at(f, args, ret)
    }

    fn rt_at(&mut self, f: V, args: &[V], ret: Option<Type>) -> Option<V> {
        let types: Vec<Type> = args.iter().map(|v| self.b.func.dfg.value_type(*v)).collect();
        let sig = match self.sigs.iter().find(|s| s.0 == types && s.1 == ret) {
            Some(s) => s.2,
            None => {
                let mut sig = self.jit.module.make_signature();
                sig.params = types.iter().map(|t| AbiParam::new(*t)).collect();
                sig.returns = ret.iter().map(|t| AbiParam::new(*t)).collect();
                let sig = self.b.import_signature(sig);
                self.sigs.push((types, ret, sig));
                sig
            }
        };
        let call = self.b.ins().call_indirect(sig, f, args);
        self.b.inst_results(call).first().copied()
    }

    fn fail_block(&self) -> ir::Block {
        *self.fails.last().expect("the function has one")
    }

    /// Goes to the failure block when a helper returned something other than 0.
    fn check(&mut self, status: Option<V>) {
        let ok = self.b.create_block();
        self.branch(status.expect("this helper returns a status"), self.fail_block(), ok);
        self.b.switch_to_block(ok);
    }

    fn fail_if(&mut self, c: V, n: &Node, why: Failure, a: Option<V>, b: Option<V>) {
        if self.fast.is_some() {
            return self.give_up_if(c);
        }
        let (bad, ok) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(bad);
        self.branch(c, bad, ok);
        self.b.switch_to_block(bad);
        self.fail(n, why, a, b);
        self.b.switch_to_block(ok);
    }

    /// Goes to the exact version when this is so. Only for the fast version.
    fn give_up_if(&mut self, c: V) {
        let ok = self.b.create_block();
        self.branch(c, self.fails[0], ok);
        self.b.switch_to_block(ok);
    }

    fn fail(&mut self, n: &Node, why: Failure, a: Option<V>, b: Option<V>) {
        let zero = self.int(0);
        let args = [self.vm, self.pin(n), self.int(why as i64), a.unwrap_or(zero), b.unwrap_or(zero)];
        self.rt(rt::fail as *const u8, &args, None);
        self.jump(self.fail_block(), &[]);
    }

    // ---- values ----

    fn offset(&self, tmp: usize) -> i32 {
        ((self.frame + tmp) as i64 * SIZE) as i32
    }

    fn address(&mut self, at: V, offset: i32) -> V {
        self.b.ins().iadd_imm_s(at, offset as i64)
    }

    fn temp_address(&mut self, tmp: usize) -> V {
        self.address(self.base, self.offset(tmp))
    }

    /// Sets how many temporaries are in use.
    fn set_tmp(&mut self, n: usize) {
        self.tmp = n;
        self.max_tmp = self.max_tmp.max(n);
    }

    fn put(&mut self, at: V, offset: i32, (head, payload): (V, V)) {
        self.b.ins().store(FLAGS, head, at, offset);
        self.b.ins().store(FLAGS, payload, at, offset + PAYLOAD);
    }

    fn is_pointer(&mut self, at: V, offset: i32) -> V {
        let tag = self.b.ins().load(I8, FLAGS, at, offset);
        self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, tag, POINTERS)
    }

    /// Drops a value and leaves one without a pointer.
    fn drop_at(&mut self, at: V, offset: i32) {
        let c = self.is_pointer(at, offset);
        let (yes, last, shared, end) =
            (self.b.create_block(), self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.branch(c, yes, end);
        self.b.switch_to_block(yes);
        let whole = self.load(at, offset + PAYLOAD);
        let count = self.load(whole, 0);
        let c = self.b.ins().icmp_imm_u(IntCC::Equal, count, 1);
        self.branch(c, last, shared);
        self.b.switch_to_block(shared);
        let count = self.b.ins().iadd_imm_s(count, -1);
        self.b.ins().store(FLAGS, count, whole, 0);
        let unit = self.int(UNIT);
        self.b.ins().store(FLAGS, unit, at, offset);
        self.jump(end, &[]);
        self.b.switch_to_block(last);
        let at = self.address(at, offset);
        self.rt(rt::drop as *const u8, &[at], None);
        self.jump(end, &[]);
        self.b.switch_to_block(end);
    }

    /// An owned copy of the value at an address.
    fn copy(&mut self, at: V, offset: i32) -> (V, V) {
        let head = self.load(at, offset);
        let payload = self.load(at, offset + PAYLOAD);
        let tag = self.b.ins().ireduce(I8, head);
        let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, tag, POINTERS);
        let (yes, end) = (self.b.create_block(), self.b.create_block());
        self.branch(c, yes, end);
        self.b.switch_to_block(yes);
        let count = self.load(payload, 0);
        let count = self.b.ins().iadd_imm_s(count, 1);
        self.b.ins().store(FLAGS, count, payload, 0);
        self.jump(end, &[]);
        self.b.switch_to_block(end);
        (head, payload)
    }

    /// Moves a value into registers, which own it then.
    fn take(&mut self, v: Val) -> (V, V) {
        match v {
            Val::Int(x) => (self.int(INT), x),
            Val::Float(x) => (self.int(FLOAT), self.b.ins().bitcast(I64, MemFlagsData::new(), x)),
            Val::Bool(x) => {
                let x = self.b.ins().uextend(I64, x);
                let x = self.b.ins().ishl_imm_u(x, 8);
                (self.b.ins().bor_imm_u(x, BOOL), self.int(0))
            }
            Val::Tag(t) => (self.int(t), self.int(0)),
            Val::Never => (self.int(UNIT), self.int(0)),
            Val::Flat(parts, f) => {
                let len = self.int(f.len as i64);
                let fields = self.rt(rt::fields as *const u8, &[len], Some(I64)).expect("returns an address");
                for (i, v) in parts[..f.len].iter().enumerate() {
                    store_scalar(&mut self.b, f.field(i), *v, fields, field_offset(i));
                }
                (self.int(STRUCT | (f.id as i64) << 32), fields)
            }
            Val::Borrow(at, offset) => self.copy(at, offset),
            Val::Temp(t) => {
                let offset = self.offset(t);
                let pair = (self.load(self.base, offset), self.load(self.base, offset + PAYLOAD));
                let unit = self.int(UNIT);
                self.b.ins().store(FLAGS, unit, self.base, offset);
                self.tmp = t;
                pair
            }
        }
    }

    /// Makes the value a temporary, on top of the ones in use unless it already is one.
    fn to_temp(&mut self, v: Val) -> usize {
        if let Val::Temp(t) = v {
            return t;
        }
        let t = self.tmp;
        if !matches!(v, Val::Never) {
            let pair = self.take(v);
            self.put(self.base, self.offset(t), pair);
        }
        self.set_tmp(t + 1);
        t
    }

    fn free(&mut self, v: Val) {
        if let Val::Temp(t) = v {
            self.drop_at(self.base, self.offset(t));
            self.tmp = t;
        }
    }

    /// The value in a register.
    fn scalar(&mut self, v: Val, r: Repr) -> V {
        match v {
            Val::Int(x) | Val::Float(x) | Val::Bool(x) => x,
            Val::Borrow(at, offset) => load_scalar(&mut self.b, r, at, offset),
            Val::Temp(t) => {
                self.tmp = t;
                let offset = self.offset(t);
                load_scalar(&mut self.b, r, self.base, offset)
            }
            Val::Never | Val::Tag(_) => match r {
                Repr::Float => self.b.ins().f64const(0.0),
                Repr::Bool => self.b.ins().iconst(I8, 0),
                _ => self.int(0),
            },
            Val::Flat(..) => unreachable!("a struct isn't a scalar"),
        }
    }

    /// The registers for this value. Only for values that can be in registers.
    fn in_pieces(&mut self, v: Val, r: Repr) -> Vec<V> {
        match (r, v) {
            (Repr::Flat(f), Val::Flat(parts, _)) => parts[..f.len].to_vec(),
            (Repr::Flat(_), Val::Never | Val::Tag(_)) => pieces(r).map(|r| self.scalar(v, r)).collect(),
            (Repr::Flat(f), v) => {
                let (at, offset) = self.place_of(v);
                let fields = self.load(at, offset + PAYLOAD);
                let parts = (0..f.len).map(|i| load_scalar(&mut self.b, f.field(i), fields, field_offset(i))).collect();
                self.free(v);
                parts
            }
            (Repr::Unit | Repr::Boxed, _) => vec![],
            (r, v) => vec![self.scalar(v, r)],
        }
    }

    fn of_pieces(r: Repr, from: &[V]) -> Val {
        match r {
            Repr::Flat(f) => {
                let mut parts = [from[0]; Flat::MOST];
                parts[..f.len].copy_from_slice(from);
                Val::Flat(parts, f)
            }
            r => Self::of_scalar(r, from[0]),
        }
    }

    fn of_scalar(r: Repr, v: V) -> Val {
        match r {
            Repr::Int => Val::Int(v),
            Repr::Float => Val::Float(v),
            Repr::Bool => Val::Bool(v),
            r => unreachable!("{r:?} isn't a scalar"),
        }
    }

    /// Puts scalars in registers when the type is known to be one.
    fn fit(&mut self, v: Val, r: Repr) -> Val {
        match (r, v) {
            (_, Val::Never) | (Repr::Boxed | Repr::Flat(_), _) => v,
            (Repr::Unit, _) => {
                self.free(v);
                Val::Tag(UNIT)
            }
            _ => {
                let x = self.scalar(v, r);
                Self::of_scalar(r, x)
            }
        }
    }

    /// The address of a value in memory. The other kinds become a temporary first.
    fn place_of(&mut self, v: Val) -> (V, i32) {
        match v {
            Val::Borrow(at, offset) => (at, offset),
            v => {
                let t = self.to_temp(v);
                (self.base, self.offset(t))
            }
        }
    }

    /// A value inside `whole`, which isn't needed any longer.
    fn part(&mut self, whole: Val, at: V, offset: i32, r: Repr) -> Val {
        let Val::Temp(t) = whole else { return self.fit(Val::Borrow(at, offset), r) };
        if register(r).is_some() {
            let x = load_scalar(&mut self.b, r, at, offset);
            self.free(whole);
            return Self::of_scalar(r, x);
        }
        let pair = self.copy(at, offset);
        self.free(whole);
        self.put(self.base, self.offset(t), pair);
        self.set_tmp(t + 1);
        self.fit(Val::Temp(t), r)
    }

    fn constant(&mut self, v: Value) -> Val {
        let at = self.pin(Box::leak(Box::new(v)));
        Val::Borrow(at, 0)
    }

    fn read(&mut self, loc: Loc) -> Val {
        match loc {
            Loc::State(i) => {
                let i = self.int(i as i64);
                let at = self.rt(rt::state as *const u8, &[self.vm, i], Some(I64)).expect("returns an address");
                Val::Borrow(at, 0)
            }
            Loc::Local(i) => match self.slots[i] {
                Slot::Var(var, r) => {
                    let x = self.b.use_var(var);
                    self.facts[x] = self.known.of(i);
                    Self::of_scalar(r, x)
                }
                Slot::Flat(vars, f) => {
                    let parts: Vec<V> = vars[..f.len].iter().map(|var| self.b.use_var(*var)).collect();
                    Self::of_pieces(Repr::Flat(f), &parts)
                }
                Slot::Memory => Val::Borrow(self.base, (i as i64 * SIZE) as i32),
                Slot::Nothing => Val::Tag(UNIT),
            },
        }
    }

    fn set_slot(&mut self, i: usize, v: Val) {
        match self.slots[i] {
            Slot::Var(var, r) => {
                let x = self.scalar(v, r);
                self.b.def_var(var, x);
                self.known.set(i, self.facts[x]);
            }
            Slot::Flat(vars, f) => {
                let parts = self.in_pieces(v, Repr::Flat(f));
                for (var, x) in vars.iter().zip(parts) {
                    self.b.def_var(*var, x);
                }
            }
            Slot::Memory => {
                let pair = self.take(v);
                let offset = (i as i64 * SIZE) as i32;
                self.drop_at(self.base, offset);
                self.put(self.base, offset, pair);
                self.known.changed(i);
            }
            Slot::Nothing => self.free(v),
        }
    }

    // ---- what is known about ints ----

    /// In a build for tests, what is known has to be right.
    fn sure(&mut self, wrong: V) {
        if cfg!(debug_assertions) {
            self.b.ins().trapnz(wrong, TrapCode::unwrap_user(2));
        }
    }

    // ---- control flow ----

    /// Ends one of the branches that come together in `join`. `tmp` is what it was before them.
    fn end_branch(&mut self, v: Val, r: Repr, join: ir::Block, tmp: usize) {
        match r {
            Repr::Unit => {
                self.free(v);
                self.jump(join, &[]);
            }
            Repr::Boxed => {
                let t = self.to_temp(v);
                debug_assert_eq!(t, tmp);
                self.jump(join, &[]);
            }
            r => {
                let parts = self.in_pieces(v, r);
                self.jump(join, &parts);
            }
        }
        self.tmp = tmp;
    }

    fn join_block(&mut self, r: Repr) -> ir::Block {
        let join = self.b.create_block();
        for t in registers(r) {
            self.b.append_block_param(join, t);
        }
        join
    }

    fn joined(&mut self, r: Repr, join: ir::Block) -> Val {
        self.b.switch_to_block(join);
        match r {
            Repr::Unit => Val::Tag(UNIT),
            Repr::Boxed => {
                self.set_tmp(self.tmp + 1);
                Val::Temp(self.tmp - 1)
            }
            r => Self::of_pieces(r, self.b.block_params(join)),
        }
    }

    /// Goes to `yes` or `no`.
    fn cond(&mut self, n: &'p Node, yes: ir::Block, no: ir::Block) {
        match &n.kind {
            Kind::Binary(op @ (BinOp::And | BinOp::Or), l, r) => {
                let more = self.b.create_block();
                if *op == BinOp::And && self.early {
                    // What only the code after the loop needs is worked out on the way there.
                    let out = self.b.create_block();
                    self.cond(l, more, out);
                    self.b.switch_to_block(out);
                    self.jump(no, &[]);
                } else if *op == BinOp::And {
                    self.cond(l, more, no);
                } else {
                    self.cond(l, yes, more);
                }
                self.early = false;
                self.b.switch_to_block(more);
                let before = self.known.clone();
                self.known.assume(self.f, l, *op == BinOp::And);
                self.cond(r, yes, no);
                self.known = before;
                self.known.unsure(r);
            }
            Kind::Not(x) => self.cond(x, no, yes),
            _ => {
                let v = self.eval(n);
                let c = self.scalar(v, Repr::Bool);
                self.branch(c, yes, no);
            }
        }
    }

    /// Returns from the function.
    fn leave(&mut self, v: Val) {
        let args = match self.f.repr(self.f.ret) {
            Repr::Unit => {
                self.free(v);
                vec![]
            }
            Repr::Boxed => {
                let (a, b) = self.take(v);
                vec![a, b]
            }
            r => self.in_pieces(v, r),
        };
        self.unwind(0, 0);
        self.jump(self.done, &args);
    }

    /// Cleans up before jumping out to code with fewer temporaries and `provide`s.
    fn unwind(&mut self, tmp: usize, provides: usize) {
        for t in tmp..self.tmp {
            self.drop_at(self.base, self.offset(t));
        }
        for _ in provides..self.fails.len() - 1 {
            self.rt(rt::pop_env as *const u8, &[self.vm], None);
        }
    }

    /// Says that all jumps are there. Cranelift then finds out which variables stay the same in a
    /// loop, and moves what is made of them out of it. For that the blocks inside have to come
    /// before the start of the loop, and a loop before the one around it.
    fn seal(&mut self) {
        let func = &self.b.func;
        let blocks: Vec<ir::Block> = func.layout.blocks().collect();
        let mut seen: SecondaryMap<ir::Block, bool> = SecondaryMap::new();
        let mut loops: SecondaryMap<ir::Block, bool> = SecondaryMap::new();
        for block in &blocks {
            seen[*block] = true;
            let Some(last) = func.layout.last_inst(*block) else { continue };
            for to in func.dfg.insts[last].branch_destination(&func.dfg.jump_tables, &func.dfg.exception_tables) {
                let to = to.block(&func.dfg.value_lists);
                loops[to] |= seen[to];
            }
        }
        for block in blocks.iter().filter(|b| !loops[**b]).chain(blocks.iter().rev().filter(|b| loops[**b])) {
            if !self.sealed[*block] {
                self.b.seal_block(*block);
            }
        }
        // Blocks that nothing jumps to.
        self.b.seal_all_blocks();
    }

    /// The code from here on runs this much more often, as a power of two.
    fn heat(&mut self, more: i32) {
        self.heat += more;
        self.b.set_srcloc(SourceLoc::new(self.heat.clamp(0, MOST_HEAT as i32) as u32));
    }

    /// Runs the body of a loop. It continues at `next`.
    fn body(&mut self, body: &'p Node, next: ir::Block, exit: ir::Block) {
        self.loops.push(Loop { exit, next, tmp: self.tmp, provides: self.fails.len() - 1 });
        let v = self.eval(body);
        self.free(v);
        self.jump(next, &[]);
        self.loops.pop();
    }

    // ---- calls ----

    /// Prepares for a helper that can run Fire code. `n` temporaries stay in use.
    fn sync(&mut self, n: usize) {
        self.max_tmp = self.max_tmp.max(n);
        let top = self.temp_address(n);
        self.b.ins().store(FLAGS, top, self.vm, VM_TOP);
        self.b.ins().store(FLAGS, self.depth, self.vm, VM_DEPTH);
    }

    /// Lets the runtime do the work of `n` with the `count` temporaries from `first` on.
    fn op(&mut self, n: &'p Node, first: usize, count: usize) -> Val {
        self.sync(first + count.max(1));
        let args = [self.vm, self.pin(n), self.temp_address(first), self.int(count as i64)];
        let status = self.rt(rt::op as *const u8, &args, Some(I8));
        self.check(status);
        self.set_tmp(first + 1);
        Val::Temp(first)
    }

    fn op_with(&mut self, n: &'p Node, parts: impl IntoIterator<Item = &'p Node>) -> Val {
        let first = self.tmp;
        let mut count = 0;
        for x in parts {
            let v = self.eval(x);
            self.to_temp(v);
            count += 1;
        }
        self.op(n, first, count)
    }

    fn call(&mut self, n: &'p Node, id: usize, args: &'p [Node]) -> Val {
        let callee: &'p Func = &self.p.fns[id];
        if self.fits_here(callee) {
            let mut regs = Vec::with_capacity(args.len());
            for (i, x) in args.iter().enumerate() {
                let v = self.eval(x);
                regs.extend(self.in_pieces(v, callee.repr(callee.slots[i])));
            }
            return self.call_inline(n, callee, &regs);
        }
        let first = self.tmp;
        let mut regs = vec![];
        // Whether some of the arguments go into the frame.
        let room = callee.slots[..args.len()].iter().any(|t| callee.repr(*t) == Repr::Boxed);
        for (i, x) in args.iter().enumerate() {
            let v = self.eval(x);
            match callee.repr(callee.slots[i]) {
                Repr::Boxed => {
                    self.to_temp(v);
                }
                Repr::Unit => self.free(v),
                r => regs.extend(self.in_pieces(v, r)),
            }
            if room {
                self.set_tmp(first + i + 1);
            }
        }
        if self.fast.is_some() {
            return self.call_fast(callee, &regs);
        }
        self.check_depth(n, first);
        self.enter(n, callee, first, &regs)
    }

    /// Calls a fast version from another one. When the function starts with a test that can end it
    /// without calls, that happens here, because it takes less time than a call.
    fn call_fast(&mut self, callee: &'p Func, regs: &[V]) -> Val {
        let ret = callee.repr(callee.ret);
        let ends = |n: &Node| {
            let mut found = vec![];
            calls(n, &mut found);
            found.is_empty()
        };
        let mut body = &callee.body;
        while let Kind::Block(xs, true) = &body.kind {
            let [x] = xs.as_slice() else { break };
            body = x;
        }
        let test = match &body.kind {
            Kind::If(c, yes, Some(_)) if ends(c) && ends(yes) => Some((&**c, &**yes, true)),
            Kind::If(c, _, Some(no)) if ends(c) && ends(no) => Some((&**c, &**no, false)),
            _ => None,
        };
        let end = test.map(|(c, short, truth)| {
            let (here, there, end) = (self.b.create_block(), self.b.create_block(), self.join_block(ret));
            let outer = self.go_into(callee, regs);
            if truth { self.cond(c, here, there) } else { self.cond(c, there, here) }
            self.b.switch_to_block(here);
            self.known.assume(self.f, c, truth);
            let v = self.eval(short);
            let parts = self.in_pieces(v, ret);
            self.jump(end, &parts);
            self.come_back(outer);
            self.b.switch_to_block(there);
            end
        });
        let depth = self.b.ins().iadd_imm_s(self.depth, self.inline.len() as i64);
        let id = self.jit.make_fast(callee);
        let f = self.jit.module.declare_func_in_func(id, self.b.func);
        let call = self.b.ins().call(f, &[&[depth], regs].concat());
        let results = self.b.inst_results(call).to_vec();
        self.give_up_if(results[0]);
        match end {
            Some(end) => {
                self.jump(end, &results[1..]);
                self.joined(ret, end)
            }
            None => Self::of_pieces(ret, &results[1..]),
        }
    }

    /// How much code this function is, if it can be used in place of a call here.
    fn size_here(&self, callee: &Func) -> Option<usize> {
        if let Some(fast) = &self.fast {
            return simple(callee).filter(|_| self.inline.len() <= fast.levels);
        }
        if self.inline.len() > 4 || self.inline.contains(&(callee as *const Func)) {
            return None;
        }
        simple(callee).filter(|s| *s <= SMALL && self.inline_size + s <= MOST_INLINE && !is_fast(self.p, callee))
    }

    /// Whether the code of this function should be used in place of a call here.
    fn fits_here(&mut self, callee: &Func) -> bool {
        let size = self.size_here(callee);
        self.inline_size += size.unwrap_or(0);
        size.is_some()
    }

    /// The code of a simple function in the place of a call, with the registers it starts with.
    fn call_inline(&mut self, n: &'p Node, callee: &'p Func, regs: &[V]) -> Val {
        let outer = self.go_into(callee, regs);
        let fast = self.fast.is_some();
        let bad = self.b.create_block();
        if !fast {
            self.fails.push(bad);
        }
        let v = self.eval(&callee.body);
        let ret = callee.repr(callee.ret);
        let parts = self.in_pieces(v, ret);
        self.come_back(outer);
        if !fast {
            self.fails.pop();
            // The trace is the same as after a real call.
            let ok = self.b.create_block();
            self.jump(ok, &[]);
            self.b.set_cold_block(bad);
            self.b.switch_to_block(bad);
            let args = [self.vm, self.pin(n), self.pin(callee)];
            self.rt(rt::trace as *const u8, &args, None);
            self.jump(self.fail_block(), &[]);
            self.b.switch_to_block(ok);
        }
        Self::of_pieces(ret, &parts)
    }

    /// Starts with the code of a function in place of a call. Returns what `come_back` needs.
    fn go_into(&mut self, callee: &'p Func, regs: &[V]) -> (&'p Func, Vec<Slot>, State) {
        let slots: Vec<Slot> = callee.slots.iter().map(|t| slot(&mut self.b, callee.repr(*t))).collect();
        let mut known = self.known.inside(callee.slots.len());
        let mut rest = regs.iter();
        for (i, r) in filled(callee) {
            for var in variables(&slots[i]) {
                let x = *rest.next().expect("one for each register");
                self.b.def_var(*var, x);
                if r == Repr::Int {
                    known.set(i, self.facts[x]);
                }
            }
        }
        self.inline.push(callee);
        let outer = std::mem::replace(&mut self.f, callee);
        (outer, std::mem::replace(&mut self.slots, slots), std::mem::replace(&mut self.known, known))
    }

    fn come_back(&mut self, outer: (&'p Func, Vec<Slot>, State)) {
        self.inline.pop();
        (self.f, self.slots, self.known) = outer;
    }

    /// The value of this node is what the fast version of a function returns. A call of the function
    /// itself starts over instead.
    fn last(&mut self, n: &'p Node) {
        match &n.kind {
            Kind::If(c, t, Some(e)) => {
                let (yes, no) = (self.b.create_block(), self.b.create_block());
                self.cond(c, yes, no);
                let before = self.known.clone();
                for (block, x, truth) in [(yes, t, true), (no, e, false)] {
                    self.b.switch_to_block(block);
                    self.known.clone_from(&before);
                    self.known.assume(self.f, c, truth);
                    self.last(x);
                }
            }
            Kind::Block(xs, true) => {
                let (x, before) = xs.split_last().expect("it has a value");
                for x in before {
                    let v = self.eval(x);
                    self.free(v);
                }
                self.last(x);
            }
            Kind::CallFn(id, args) => {
                let callee: &'p Func = &self.p.fns[*id];
                let itself = std::ptr::eq(self.inline[0], callee);
                if !itself && !self.fits_here(callee) {
                    let v = self.eval(n);
                    return self.leave(v);
                }
                let mut regs = Vec::with_capacity(args.len());
                for (i, x) in args.iter().enumerate() {
                    let v = self.eval(x);
                    regs.extend(self.in_pieces(v, callee.repr(callee.slots[i])));
                }
                if !itself {
                    let outer = self.go_into(callee, &regs);
                    self.last(&callee.body);
                    return self.come_back(outer);
                }
                // It counts as a call, so that it ends when a real one would.
                let depth = self.b.ins().iadd_imm_s(self.depth, self.inline.len() as i64);
                let fast = self.fast.as_ref().expect("only for the fast version");
                self.b.def_var(fast.depth, depth);
                for (var, x) in fast.params.iter().zip(regs) {
                    self.b.def_var(*var, x);
                }
                self.b.ins().jump(fast.head, &[]);
            }
            _ => {
                let v = self.eval(n);
                self.leave(v);
            }
        }
    }

    /// Fails when there are too many calls, or no room for a frame after `first` temporaries.
    fn check_depth(&mut self, n: &Node, first: usize) {
        // A frame in the same place has room.
        let moves = self.offset(first) != 0;
        let base = self.temp_address(first);
        // Functions whose code is in place of a call count too.
        let most = MAX_CALLS as i64 - (self.inline.len() as i64 - 1);
        let deep = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, self.depth, most);
        // Two jumps to one place take less time than working out one answer from both.
        let (bad, more, ok) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(bad);
        self.branch(deep, bad, if moves { more } else { ok });
        if moves {
            self.b.switch_to_block(more);
            let limit = self.load(self.vm, VM_LIMIT);
            let full = self.b.ins().icmp(IntCC::UnsignedGreaterThan, base, limit);
            self.branch(full, bad, ok);
        }
        self.b.switch_to_block(bad);
        self.fail(n, Failure::TooDeep, None, None);
        self.b.switch_to_block(ok);
    }

    /// Calls a function whose frame is at `first` and already has the values that go there.
    fn enter(&mut self, n: &Node, callee: &'p Func, first: usize, scalars: &[V]) -> Val {
        self.max_tmp = self.max_tmp.max(first + 1);
        let depth = self.b.ins().iadd_imm_s(self.depth, self.inline.len() as i64);
        let ret = callee.repr(callee.ret);
        // The fast version first, and after a failure the exact one.
        let end = if let (Some(id), false) = (self.jit.fast_id(callee), self.exact) {
            let f = self.jit.module.declare_func_in_func(id, self.b.func);
            let call = self.b.ins().call(f, &[&[depth], scalars].concat());
            let results = self.b.inst_results(call).to_vec();
            let (exact, end) = (self.b.create_block(), self.join_block(ret));
            self.b.set_cold_block(exact);
            let values: Vec<BlockArg> = results[1..].iter().map(|v| BlockArg::Value(*v)).collect();
            self.b.ins().brif(results[0], exact, &[], end, &values);
            self.b.switch_to_block(exact);
            Some(end)
        } else {
            None
        };
        let mut regs = vec![self.vm, self.temp_address(first), depth];
        regs.extend(scalars);
        let id = self.jit.id(callee);
        let f = self.jit.module.declare_func_in_func(id, self.b.func);
        let call = self.b.ins().call(f, &regs);
        let results = self.b.inst_results(call).to_vec();
        let (bad, ok) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(bad);
        self.branch(results[0], bad, ok);
        self.b.switch_to_block(bad);
        let args = [self.vm, self.pin(n), self.pin(callee)];
        self.rt(rt::trace as *const u8, &args, None);
        self.jump(self.fail_block(), &[]);
        self.b.switch_to_block(ok);
        self.tmp = first;
        if let Some(end) = end {
            self.jump(end, &results[1..]);
            return self.joined(ret, end);
        }
        match ret {
            Repr::Unit => Val::Tag(UNIT),
            Repr::Boxed => {
                self.set_tmp(first + 1);
                Val::Temp(first)
            }
            r => Self::of_pieces(r, &results[1..]),
        }
    }

    /// Calls a function from a library whose values are all numbers, without the runtime. It does
    /// the first call though, and whatever could go wrong.
    fn call_library(&mut self, n: &'p Node, service: usize, method: usize, args: &'p [Node]) -> Val {
        let library: &'p Library = &self.p.libraries[&service];
        let f: &'p CFn = &library.functions[method];
        let tmp = self.tmp;
        let ret = self.f.repr(n.ty);
        let mut values = vec![];
        for x in args {
            let v = self.eval(x);
            values.extend(self.in_pieces(v, self.f.repr(x.ty)));
        }
        let code = if library.has_layers {
            let (service, method) = (self.int(service as i64), self.int(method as i64));
            self.rt(rt::library as *const u8, &[self.vm, service, method], Some(I64)).expect("returns an address")
        } else {
            let at = self.pin(&f.address);
            self.load(at, 0)
        };
        let (mut good, mut words) = (code, vec![]);
        let zero = self.int(0);
        for (c, v) in f.sig.params.iter().zip(&values) {
            let word = Word::of(c);
            let small = match (c, word) {
                (CType::Bool, _) => *v,
                (_, Word::F32) => self.b.ins().fdemote(F32, *v),
                (_, Word::F64 | Word::Int(8, _)) => *v,
                (_, Word::Int(_, signed)) => {
                    let small = self.b.ins().ireduce(word.register(), *v);
                    let back = if signed { self.b.ins().sextend(I64, small) } else { self.b.ins().uextend(I64, small) };
                    // The number is too large if it isn't the same afterwards.
                    let same = self.b.ins().icmp(IntCC::Equal, back, *v);
                    good = self.b.ins().select(same, good, zero);
                    small
                }
                (_, Word::Parts(..) | Word::Copied(_)) => unreachable!("a struct isn't simple"),
            };
            words.push(small);
        }
        let (fast, slow, join) = (self.b.create_block(), self.b.create_block(), self.join_block(ret));
        self.b.set_cold_block(slow);
        self.branch(good, fast, slow);

        self.b.switch_to_block(fast);
        self.sync(tmp);
        let result = if f.sig.ret == CType::Unit { None } else { Some(Word::of(&f.sig.ret)) };
        let sig = foreign::signature(&self.jit.module, f.sig.params.iter().map(Word::of), result);
        let sig = self.b.import_signature(sig);
        let calling = self.int(foreign::CALLING.as_ptr() as i64);
        let node = self.pin(n);
        self.b.ins().store(FLAGS, node, calling, 0);
        let call = self.b.ins().call_indirect(sig, code, &words);
        let results = self.b.inst_results(call).to_vec();
        self.b.ins().store(FLAGS, zero, calling, 0);
        // A function of Fire that C called may have failed.
        let error = self.load(self.vm, VM_ERROR);
        self.check(Some(error));
        let v = match f.sig.ret {
            CType::Unit => Val::Tag(UNIT),
            CType::Bool => {
                let v = self.b.ins().icmp_imm_u(IntCC::NotEqual, results[0], 0);
                Val::Bool(v)
            }
            CType::F32 => Val::Float(self.b.ins().fpromote(F64, results[0])),
            CType::F64 => Val::Float(results[0]),
            CType::Int(8, _) => Val::Int(results[0]),
            CType::Int(_, true) => Val::Int(self.b.ins().sextend(I64, results[0])),
            CType::Int(_, false) => Val::Int(self.b.ins().uextend(I64, results[0])),
            CType::Ptr => {
                let (bad, ok) = (self.b.create_block(), self.b.create_block());
                self.b.set_cold_block(bad);
                self.branch(results[0], ok, bad);
                self.b.switch_to_block(bad);
                self.rt(rt::null as *const u8, &[self.vm, node], None);
                self.jump(self.fail_block(), &[]);
                self.b.switch_to_block(ok);
                Self::of_pieces(ret, &results)
            }
            ref c => unreachable!("{c:?} isn't simple"),
        };
        self.end_branch(v, ret, join, tmp);

        self.b.switch_to_block(slow);
        let mut values = values.into_iter();
        for x in args {
            let r = self.f.repr(x.ty);
            let parts: Vec<V> = values.by_ref().take(pieces(r).count()).collect();
            let v = if parts.is_empty() { Val::Tag(UNIT) } else { Self::of_pieces(r, &parts) };
            self.to_temp(v);
        }
        let v = self.op(n, tmp, args.len());
        self.end_branch(v, ret, join, tmp);
        self.joined(ret, join)
    }

    fn call_value(&mut self, n: &'p Node, f: &'p Node, args: &'p [Node]) -> Val {
        let first = self.tmp;
        for x in std::iter::once(f).chain(args) {
            let v = self.eval(x);
            self.to_temp(v);
        }
        self.sync(first + 1 + args.len().max(1));
        let (value, base) = (self.temp_address(first), self.temp_address(first + 1));
        let code = self.rt(rt::ready as *const u8, &[self.vm, value, base], Some(I64)).expect("returns an address");
        let (direct, other, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(other);
        self.branch(code, direct, other);

        self.b.switch_to_block(direct);
        let status = self.rt_at(code, &[self.vm, base], Some(I8)).expect("returns a status");
        let (bad, ok) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(bad);
        self.branch(status, bad, ok);
        self.b.switch_to_block(bad);
        let what = [self.vm, self.pin(n), value];
        self.rt(rt::trace_value as *const u8, &what, None);
        self.jump(self.fail_block(), &[]);
        self.b.switch_to_block(ok);
        self.set_tmp(first + 2);
        let pair = self.take(Val::Temp(first + 1));
        self.free(Val::Temp(first));
        self.put(self.base, self.offset(first), pair);
        self.jump(end, &[]);

        self.b.switch_to_block(other);
        self.op(n, first, args.len() + 1);
        self.jump(end, &[]);
        self.b.switch_to_block(end);
        self.set_tmp(first + 1);
        Val::Temp(first)
    }

    // ---- operators ----

    /// Evaluates both. The first is copied if the second could change it.
    fn both(&mut self, l: &'p Node, r: &'p Node) -> (Val, Val) {
        let mut a = self.eval(l);
        if matches!(a, Val::Borrow(..)) && !quiet(r) {
            a = Val::Temp(self.to_temp(a));
        }
        (a, self.eval(r))
    }

    fn compare(&mut self, op: &'p BinOp, a: &mut Val, b: &mut Val) -> V {
        let tag = |v: &Val| if let Val::Tag(t) = v { Some(*t) } else { None };
        match (*a, *b) {
            (Val::Never, _) | (_, Val::Never) => return self.b.ins().iconst(I8, 0),
            (Val::Int(x), Val::Int(y)) | (Val::Bool(x), Val::Bool(y)) => {
                let cc = match op {
                    BinOp::Eq => IntCC::Equal,
                    BinOp::Ne => IntCC::NotEqual,
                    BinOp::Lt => IntCC::SignedLessThan,
                    BinOp::Le => IntCC::SignedLessThanOrEqual,
                    BinOp::Gt => IntCC::SignedGreaterThan,
                    _ => IntCC::SignedGreaterThanOrEqual,
                };
                let known = self.facts[y];
                let fixed = known.low == known.high && matches!(*a, Val::Int(_));
                if fixed && self.early {
                    // `i - 1 > 0` is `i > 1`, and `i - 1` can wait until it is needed.
                    let x = self.b.func.dfg.resolve_aliases(x);
                    let before = self.moved.get(&x).map(|(x, by)| (*x, i64::try_from(known.low as i128 - by)));
                    if let Some((x, Ok(i))) = before {
                        let y = self.limit(i);
                        return self.b.ins().icmp(cc, x, y);
                    }
                }
                let y = if fixed { self.limit(known.low) } else { y };
                return self.b.ins().icmp(cc, x, y);
            }
            (Val::Float(x), Val::Float(y)) => {
                let cc = match op {
                    BinOp::Eq => FloatCC::Equal,
                    BinOp::Ne => FloatCC::NotEqual,
                    BinOp::Lt => FloatCC::LessThan,
                    BinOp::Le => FloatCC::LessThanOrEqual,
                    BinOp::Gt => FloatCC::GreaterThan,
                    _ => FloatCC::GreaterThanOrEqual,
                };
                // The processor only has the comparison for larger numbers, so it swaps the sides.
                let (x, y) = match op {
                    BinOp::Lt | BinOp::Le => (x, self.in_register(y, x)),
                    _ => (self.in_register(x, y), y),
                };
                return self.b.ins().fcmp(cc, x, y);
            }
            (Val::Flat(_, f), _) | (_, Val::Flat(_, f)) if matches!(op, BinOp::Eq | BinOp::Ne) => {
                // Later uses see the fields too. The last value goes first, like everywhere.
                for v in [&mut *b, &mut *a] {
                    let parts = self.in_pieces(*v, Repr::Flat(f));
                    *v = Self::of_pieces(Repr::Flat(f), &parts);
                }
                let (Val::Flat(xs, _), Val::Flat(ys, _)) = (*a, *b) else { unreachable!("just made") };
                let mut same = self.b.ins().iconst(I8, 1);
                for i in 0..f.len {
                    let c = if f.field(i) == Repr::Float {
                        self.b.ins().fcmp(FloatCC::Equal, xs[i], ys[i])
                    } else {
                        self.b.ins().icmp(IntCC::Equal, xs[i], ys[i])
                    };
                    same = self.b.ins().band(same, c);
                }
                return if *op == BinOp::Eq { same } else { self.b.ins().bxor_imm_u(same, 1) };
            }
            _ => {}
        }
        let x = self.place_of(*a);
        // Remember the ones that became temporaries, for `free` and `assert`.
        if !matches!(a, Val::Borrow(..) | Val::Temp(_)) {
            *a = Val::Temp(self.tmp - 1);
        }
        // Comparing with `none` only needs the tag.
        if let (Some(t), BinOp::Eq | BinOp::Ne) = (tag(b), op) {
            let found = self.b.ins().load(I8, FLAGS, x.0, x.1);
            let cc = if *op == BinOp::Eq { IntCC::Equal } else { IntCC::NotEqual };
            return self.b.ins().icmp_imm_u(cc, found, t);
        }
        let y = self.place_of(*b);
        if !matches!(b, Val::Borrow(..) | Val::Temp(_)) {
            *b = Val::Temp(self.tmp - 1);
        }
        let args = [self.pin(op), self.address(x.0, x.1), self.address(y.0, y.1)];
        self.rt(rt::compare as *const u8, &args, Some(I8)).expect("returns a bool")
    }

    /// Drops values that aren't on top of the stack in order, back to `tmp` temporaries.
    fn free_both(&mut self, a: Val, b: Val, tmp: usize) {
        self.free(a);
        self.free(b);
        self.tmp = tmp;
    }

    fn arith(&mut self, op: BinOp, n: &Node, r: Repr, a: V, b: V, by: Option<i64>) -> V {
        if r == Repr::Float {
            let a = self.in_register(a, b);
            return match op {
                BinOp::Add => self.b.ins().fadd(a, b),
                BinOp::Sub => self.b.ins().fsub(a, b),
                BinOp::Mul => self.b.ins().fmul(a, b),
                BinOp::Div => self.b.ins().fdiv(a, b),
                _ => self.rt(rt::fmod as *const u8, &[a, b], Some(F64)).expect("returns a float"),
            };
        }
        let (x, y) = (self.facts[a], self.facts[b]);
        let (known, fits) = Known::result(op, x, y);
        let fits = fits || self.proof.fits.contains(&std::ptr::from_ref(n));
        let v = self.int_arith(op, n, (a, x), (b, y), by, fits);
        self.facts[v] = known;
        v
    }

    /// Whether this is `a + (a << k)`.
    fn has_two_parts(&self, v: V) -> bool {
        let dfg = &self.b.func.dfg;
        let parts = |v: V, op: ir::Opcode| {
            let i = dfg.value_def(v).inst().filter(|i| dfg.insts[*i].opcode() == op)?;
            match dfg.inst_args(i) {
                [a, b] => Some((*a, *b)),
                _ => None,
            }
        };
        let Some((a, more)) = parts(v, ir::Opcode::Iadd) else { return false };
        cfg!(target_arch = "x86_64") && parts(more, ir::Opcode::Ishl).is_some_and(|(x, _)| x == a)
    }

    /// The processor can read a fixed number on the right from memory, but on the left it needs a
    /// register. As a constant it would be made again in every round of a loop, and like this once.
    fn in_register(&mut self, a: V, b: V) -> V {
        let dfg = &self.b.func.dfg;
        let fixed = |v: V| match dfg.value_def(v).inst().map(|i| dfg.insts[i]) {
            Some(ir::InstructionData::UnaryIeee64 { imm, .. }) => Some(imm.bits() as i64),
            _ => None,
        };
        match (fixed(a), fixed(b)) {
            (Some(bits), None) if bits != 0 => {
                let v = self.int(bits);
                self.b.ins().bitcast(F64, ir::MemFlagsData::new(), v)
            }
            _ => a,
        }
    }

    fn int_arith(&mut self, op: BinOp, n: &Node, (a, x): (V, Known), (b, y): (V, Known), by: Option<i64>, fits: bool) -> V {
        if op.is_bits() {
            if matches!(op, BinOp::Shl | BinOp::Shr | BinOp::ShrZero) && (y.low < 0 || y.high > 63) {
                let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, b, 64);
                self.fail_if(c, n, Failure::Shift, Some(b), None);
            }
            return match op {
                BinOp::BitAnd => self.b.ins().band(a, b),
                BinOp::BitOr => self.b.ins().bor(a, b),
                BinOp::BitXor => self.b.ins().bxor(a, b),
                BinOp::Shl => self.b.ins().ishl(a, b),
                BinOp::Shr => self.b.ins().sshr(a, b),
                _ => self.b.ins().ushr(a, b),
            };
        }
        if fits && !cfg!(debug_assertions) {
            match op {
                // As in `3 * x + 1`. One instruction for all of it takes longer than two.
                BinOp::Add if y.low == y.high && y.low != 0 && self.has_two_parts(a) => {
                    return self.b.ins().uadd_overflow(a, b).0;
                }
                BinOp::Add | BinOp::Sub => {
                    let add = op == BinOp::Add;
                    let v = if add { self.b.ins().iadd(a, b) } else { self.b.ins().isub(a, b) };
                    if y.low == y.high {
                        self.moved.insert(v, (a, if add { y.low as i128 } else { -(y.low as i128) }));
                    }
                    return v;
                }
                BinOp::Mul => {
                    // A shift and an addition in one step take less time than a multiplication.
                    let small = |k: Known| (k.low == k.high && matches!(k.low, 3 | 5 | 9)).then_some(k.low);
                    let Some((a, by)) = small(y).map(|by| (a, by)).or(small(x).map(|by| (b, by))) else {
                        return self.b.ins().imul(a, b);
                    };
                    let more = self.b.ins().ishl_imm_u(a, (by - 1).trailing_zeros() as i64);
                    return self.b.ins().iadd(a, more);
                }
                _ => {}
            }
        }
        let (v, too_large) = match op {
            BinOp::Add => self.b.ins().sadd_overflow(a, b),
            BinOp::Sub => self.b.ins().ssub_overflow(a, b),
            BinOp::Mul => self.b.ins().smul_overflow(a, b),
            _ => {
                if y.has(0) && by.is_none_or(|by| by == 0) {
                    let c = self.b.ins().icmp_imm_s(IntCC::Equal, b, 0);
                    self.fail_if(c, n, Failure::DivideByZero, None, None);
                }
                // Bits are faster, and the same when nothing is negative.
                if let Some(by) = by.filter(|by| x.low >= 0 && *by > 0 && by.count_ones() == 1) {
                    return match op {
                        BinOp::Rem => self.b.ins().band_imm_s(a, by - 1),
                        _ => self.b.ins().ushr_imm_u(a, by.trailing_zeros() as i64),
                    };
                }
                if op == BinOp::Rem {
                    return self.b.ins().srem(a, b);
                }
                if x.has(i64::MIN) && y.has(-1) && by.is_none_or(|by| by == -1) {
                    let x = self.b.ins().icmp_imm_s(IntCC::Equal, a, i64::MIN);
                    let y = self.b.ins().icmp_imm_s(IntCC::Equal, b, -1);
                    let c = self.b.ins().band(x, y);
                    self.fail_if(c, n, Failure::Overflow, None, None);
                }
                return self.b.ins().sdiv(a, b);
            }
        };
        if fits {
            self.sure(too_large);
        } else {
            self.fail_if(too_large, n, Failure::Overflow, None, None);
        }
        v
    }

    fn binary(&mut self, n: &'p Node, op: &'p BinOp, l: &'p Node, r: &'p Node) -> Val {
        let tmp = self.tmp;
        match op {
            BinOp::And | BinOp::Or => {
                let (yes, no, join) = (self.b.create_block(), self.b.create_block(), self.join_block(Repr::Bool));
                self.cond(n, yes, no);
                for (b, v) in [(yes, 1), (no, 0)] {
                    self.b.switch_to_block(b);
                    let v = self.b.ins().iconst(I8, v);
                    self.jump(join, &[v]);
                }
                return self.joined(Repr::Bool, join);
            }
            BinOp::Coalesce => {
                let r_out = self.f.repr(n.ty);
                if let Kind::Method(Method::MapGet, map, key) = &l.kind {
                    return self.get_or(map, &key[0], r, r_out);
                }
                let v = self.eval(l);
                let (at, offset) = self.place_of(v);
                let v = if let Val::Borrow(..) = v { v } else { Val::Temp(tmp) };
                let c = self.has_tag(at, offset, SOME);
                let (yes, no, join) = (self.b.create_block(), self.b.create_block(), self.join_block(r_out));
                self.branch(c, yes, no);
                let used = self.tmp;
                self.b.switch_to_block(yes);
                let inner = self.load(at, offset + PAYLOAD);
                let x = self.part(v, inner, self.layout.inner, r_out);
                self.end_branch(x, r_out, join, tmp);
                self.tmp = used;
                self.b.switch_to_block(no);
                self.free(v);
                let x = self.eval(r);
                self.known.unsure(r);
                self.end_branch(x, r_out, join, tmp);
                return self.joined(r_out, join);
            }
            _ => {}
        }
        if op.is_comparison() {
            let (mut a, mut b) = self.both(l, r);
            let c = self.compare(op, &mut a, &mut b);
            self.free_both(a, b, tmp);
            return Val::Bool(c);
        }
        let (x, y) = (self.f.repr(l.ty), self.f.repr(r.ty));
        if x == y && matches!(x, Repr::Int | Repr::Float) {
            let a = self.eval(l);
            let a = self.scalar(a, x);
            let b = self.eval(r);
            let b = self.scalar(b, y);
            let by = if let Kind::Int(i) = r.kind { Some(i) } else { None };
            return Self::of_scalar(x, self.arith(*op, n, x, a, b, by));
        }
        self.op_with(n, [l, r])
    }

    /// `map.get(key) ?? other`, without making the optional value.
    fn get_or(&mut self, map: &'p Node, key: &'p Node, other: &'p Node, r: Repr) -> Val {
        let tmp = self.tmp;
        let (whole, i) = self.both(map, key);
        let place = self.place_of(whole);
        let (no, join) = (self.b.create_block(), self.join_block(r));
        let (found, at) = self.find(place, (map, key), i, no);
        let used = tmp + matches!(whole, Val::Temp(_)) as usize;
        self.drop_key(i, at);
        self.tmp = used;
        let x = self.part(whole, found, 0, r);
        self.end_branch(x, r, join, tmp);
        self.b.switch_to_block(no);
        self.drop_key(i, at);
        self.tmp = used;
        self.free(whole);
        let x = self.eval(other);
        self.known.unsure(other);
        self.end_branch(x, r, join, tmp);
        self.joined(r, join)
    }

    fn has_tag(&mut self, at: V, offset: i32, tag: i64) -> V {
        let t = self.b.ins().load(I8, FLAGS, at, offset);
        self.b.ins().icmp_imm_u(IntCC::Equal, t, tag)
    }

    // ---- lists and places ----

    /// The address of an item, after checking the index.
    fn item(&mut self, list: V, i: V, n: &Node) -> V {
        let len = self.load(list, self.layout.len);
        let c = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, i, len);
        self.fail_if(c, n, Failure::Index, Some(i), Some(len));
        let data = self.load(list, self.layout.data);
        let offset = self.b.ins().ishl_imm_u(i, 4);
        self.b.ins().iadd(data, offset)
    }

    /// Looks up the lists that stay where they are in a loop with these parts. Returns how many there
    /// were before, for the end of the loop.
    fn hold(&mut self, own: &[usize], parts: &[&'p Node]) -> usize {
        let before = self.held.len();
        for slot in moves::steady(self.f, own, parts) {
            if !matches!(self.slots[slot], Slot::Memory) || self.held(slot).is_some() {
                continue;
            }
            let list = self.load(self.base, (slot as i64 * SIZE) as i32 + PAYLOAD);
            let (len, data) = (self.load(list, self.layout.len), self.load(list, self.layout.data));
            self.facts[len] = Known { len_of: Some(slot as u32), ..LENGTH };
            let held = Held { slot, list: self.b.declare_var(I64), data: self.b.declare_var(I64), len };
            self.b.def_var(held.list, list);
            self.b.def_var(held.data, data);
            self.held.push(held);
        }
        before
    }

    /// Where the list, its items and their number are, when the list in this variable stays there.
    fn held(&self, slot: usize) -> Option<(Variable, Variable, V)> {
        self.held.iter().find(|h| h.slot == slot).map(|h| (h.list, h.data, h.len))
    }

    /// The same as `held`, for a node that reads a variable.
    fn held_by(&self, n: &Node) -> Option<(Variable, Variable, V)> {
        if let Kind::Load(Loc::Local(slot)) = n.kind { self.held(slot) } else { None }
    }

    /// The address of an item in a list that stays where it is, after checking the index. Without a
    /// `Tight` the items are values.
    fn held_item(&mut self, slot: usize, (_, data, len): (Variable, Variable, V), i: V, n: &Node, changes: bool, t: Option<Tight>) -> V {
        self.check_index(i, len, n, changes, self.facts[i].is_index_of(slot));
        let data = self.b.use_var(data);
        self.item_at(data, i, t)
    }

    /// `n` is what a `User` has.
    fn check_index(&mut self, i: V, len: V, n: &Node, changes: bool, known: bool) {
        let c = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, i, len);
        if known || self.proof.inside.contains(&(std::ptr::from_ref(n), changes)) {
            self.sure(c);
        } else {
            self.fail_if(c, n, Failure::Index, Some(i), Some(len));
        }
    }

    fn item_at(&mut self, data: V, i: V, t: Option<Tight>) -> V {
        self.scaled(data, i, t.map_or(SIZE, Tight::size))
    }

    /// The address `data + i * size`. For `xs[i - 1]` and the like the processor can take away
    /// the 1 itself while it reads the item.
    fn scaled(&mut self, data: V, mut i: V, size: i64) -> V {
        let mut by = 0i64;
        for _ in 0..3 {
            let dfg = &self.b.func.dfg;
            let Some(inst) = dfg.value_def(i).inst().filter(|inst| dfg.first_result(*inst) == i) else { break };
            let ir::InstructionData::Binary { opcode, args: [x, y] } = dfg.insts[inst] else { break };
            let fixed = dfg.value_def(y).inst().map(|i| dfg.insts[i]);
            let Some(ir::InstructionData::UnaryImm { opcode: ir::Opcode::Iconst, imm }) = fixed else { break };
            let more = match opcode {
                ir::Opcode::Iadd | ir::Opcode::SaddOverflow => imm.bits(),
                ir::Opcode::Isub | ir::Opcode::SsubOverflow => imm.bits().wrapping_neg(),
                _ => break,
            };
            if !(-1000..1000).contains(&(by.saturating_add(more))) {
                break;
            }
            (i, by) = (x, by + more);
        }
        let offset = match size {
            1 => i,
            _ if size & (size - 1) == 0 => self.b.ins().ishl_imm_u(i, size.trailing_zeros() as i64),
            _ => self.b.ins().imul_imm_s(i, size),
        };
        let at = self.b.ins().iadd(data, offset);
        if by == 0 { at } else { self.b.ins().iadd_imm_s(at, by * size) }
    }

    /// The items and the length of a row that the loop around this looked up before it started.
    fn row(&self, slot: usize, index: &Node) -> Option<(V, V)> {
        self.proof.rows.iter().find(|r| r.0 == slot && same(r.1, index)).map(|r| (r.2, r.3))
    }

    /// Does `own_held` once before a loop, for the lists that every round changes. In the loop they
    /// can't be shared again, because it only uses their items. Returns how many there were before.
    fn own_first(&mut self, body: &'p Node) -> usize {
        let before = self.owned.len();
        let nodes = if let Kind::Block(nodes, _) = &body.kind { nodes.as_slice() } else { &[] };
        for n in nodes {
            let Kind::Assign(Place { root: Loc::Local(slot), .. }, ..) = n.kind else { continue };
            if let Some(held) = self.held(slot).filter(|_| !self.owned.contains(&slot)) {
                self.own_held(slot, held);
                self.owned.push(slot);
            }
        }
        before
    }

    /// Makes sure that nothing else shares this list, before it changes.
    fn own_held(&mut self, slot: usize, (list, data, _): (Variable, Variable, V)) {
        let whole = self.b.use_var(list);
        let count = self.load(whole, 0);
        let shared = self.b.ins().icmp_imm_u(IntCC::NotEqual, count, 1);
        let (copy, end) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(copy);
        self.branch(shared, copy, end);
        self.b.switch_to_block(copy);
        let offset = (slot as i64 * SIZE) as i32;
        let at = self.address(self.base, offset);
        self.rt(rt::own as *const u8, &[at], None);
        let whole = self.load(self.base, offset + PAYLOAD);
        self.b.def_var(list, whole);
        let to = self.load(whole, self.layout.data);
        self.b.def_var(data, to);
        self.jump(end, &[]);
        self.b.switch_to_block(end);
    }

    /// The address of an item that has no tag, after checking the index.
    fn tight_item(&mut self, list: V, i: V, n: &Node, t: Tight) -> V {
        let len = self.load(list, self.layout.len);
        let c = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, i, len);
        self.fail_if(c, n, Failure::Index, Some(i), Some(len));
        let data = self.load(list, self.layout.data);
        self.tight_at(data, i, t)
    }

    fn tight_at(&mut self, data: V, i: V, t: Tight) -> V {
        self.scaled(data, i, t.size())
    }

    fn load_tight(&mut self, at: V, t: Tight) -> Val {
        match t {
            Tight::Bytes => {
                let v = self.b.ins().uload8(I64, FLAGS, at, 0);
                self.facts[v] = Known::between(0, 255);
                Val::Int(v)
            }
            Tight::Ints => Val::Int(self.b.ins().load(I64, FLAGS, at, 0)),
            Tight::Floats | Tight::Reals => Val::Float(self.b.ins().load(F64, FLAGS, at, 0)),
            Tight::Bools => Val::Bool(self.b.ins().load(I8, FLAGS, at, 0)),
            // The code generator leaves out the fields that nothing uses.
            Tight::Rows(f) => {
                let parts: Vec<V> = (0..f.len)
                    .map(|i| self.b.ins().load(register(f.field(i)).expect("a scalar"), FLAGS, at, FIELD * i as i32))
                    .collect();
                Self::of_pieces(Repr::Flat(f), &parts)
            }
        }
    }

    /// The caller checks bytes.
    fn store_tight(&mut self, at: V, t: Tight, parts: &[V]) {
        match t {
            Tight::Bytes => {
                self.b.ins().istore8(FLAGS, parts[0], at, 0);
            }
            Tight::Rows(f) => {
                for (i, v) in parts.iter().enumerate() {
                    self.store_field(at, FIELD * i as i32, f.field(i), *v);
                }
            }
            _ => {
                self.b.ins().store(FLAGS, parts[0], at, 0);
            }
        }
    }

    /// Changes one field in a list of small structs. A bool takes as much room as a number.
    fn store_field(&mut self, at: V, offset: i32, r: Repr, v: V) {
        let v = if r == Repr::Bool { self.b.ins().uextend(I64, v) } else { v };
        self.b.ins().store(FLAGS, v, at, offset);
    }

    /// In debug builds, stops when the list at this address isn't kept in the way its type says.
    fn trust(&mut self, at: V, offset: i32, t: Tight) {
        if cfg!(debug_assertions) {
            let found = self.b.ins().load(I8, FLAGS, at, offset);
            let wrong = self.b.ins().icmp_imm_u(IntCC::NotEqual, found, t.tag());
            let list = self.load(at, offset + PAYLOAD);
            let len = self.load(list, self.layout.len);
            let zero = self.b.ins().iconst(I8, 0);
            let some = self.b.ins().icmp_imm_u(IntCC::NotEqual, len, 0);
            let c = self.b.ins().select(some, wrong, zero);
            self.b.ins().trapnz(c, TrapCode::unwrap_user(2));
        }
    }

    fn check_byte(&mut self, v: V, n: &Node) {
        let c = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, v, 255);
        self.fail_if(c, n, Failure::Byte, Some(v), None);
    }

    /// `whole[index]`, for lists, maps and packed lists.
    fn index(&mut self, n: &'p Node, whole: &'p Node, index: &'p Node, kind: Whole) -> Val {
        if let Some(parts) = self.again(n) {
            if kind == Whole::Tight(Tight::Bytes) {
                self.facts[parts[0]] = Known::between(0, 255);
            }
            return Self::of_pieces(self.f.repr(n.ty), &parts);
        }
        let v = self.find_item(n, whole, index, kind);
        self.keep(n, v)
    }

    /// What the condition of a loop already found out.
    fn again(&mut self, n: &Node) -> Option<Vec<V>> {
        let read = self.read.iter().find(|x| x.again.iter().any(|a| std::ptr::eq(*a, n)) && x.done)?;
        Some(read.parts.iter().map(|v| self.b.use_var(*v)).collect())
    }

    /// Keeps something for the body of a loop when it needs that again.
    fn keep(&mut self, n: &Node, v: Val) -> Val {
        let Some(i) = self.read.iter().position(|x| std::ptr::eq(x.first, n)) else { return v };
        let r = self.f.repr(n.ty);
        let parts = self.in_pieces(v, r);
        for (i, v) in self.read[i].parts.iter().zip(&parts) {
            self.b.def_var(*i, *v);
        }
        self.read[i].done = true;
        Self::of_pieces(r, &parts)
    }

    fn find_item(&mut self, n: &'p Node, whole: &'p Node, index: &'p Node, kind: Whole) -> Val {
        let row = match &whole.kind {
            Kind::Index(list, row) => match list.kind {
                Kind::Load(Loc::Local(slot)) => self.row(slot, row),
                _ => None,
            },
            _ => None,
        };
        let slot = if let Kind::Load(Loc::Local(slot)) = whole.kind { slot } else { usize::MAX };
        if let Whole::Tight(_) | Whole::List = kind {
            let held = self.held(slot);
            if held.is_some() || row.is_some() {
                let i = self.eval(index);
                let i = self.scalar(i, Repr::Int);
                let t = if let Whole::Tight(t) = kind { Some(t) } else { None };
                let at = if let Some((data, len)) = row {
                    self.check_index(i, len, n, false, false);
                    self.item_at(data, i, t)
                } else {
                    let at = self.held_item(slot, held.expect("one of the two"), i, n, false, t);
                    self.known.checked(slot, index);
                    at
                };
                return match t {
                    Some(t) => self.load_tight(at, t),
                    None => self.part(Val::Borrow(at, 0), at, 0, self.f.repr(n.ty)),
                };
            }
        }
        let is_map = kind == Whole::Map;
        let (r, tmp) = (self.f.repr(n.ty), self.tmp);
        let local = matches!(whole.kind, Kind::Load(Loc::Local(_)));
        let key = |g: &mut Self| {
            let v = g.eval(index);
            if is_map {
                v
            } else {
                Val::Int(g.scalar(v, Repr::Int))
            }
        };
        let (v, i);
        if local && !quiet(index) {
            // The index can change the variable, and the changed one is used.
            i = key(self);
            v = self.eval(whole);
        } else {
            let x = self.eval(whole);
            v = if quiet(index) || !matches!(x, Val::Borrow(..)) { x } else { Val::Temp(self.to_temp(x)) };
            i = key(self);
        }
        let (at, offset) = self.place_of(v);
        let found = if is_map {
            let (bad, ok) = (self.b.create_block(), self.b.create_block());
            self.b.set_cold_block(bad);
            let (found, key) = self.find((at, offset), (whole, index), i, bad);
            self.jump(ok, &[]);
            self.b.switch_to_block(bad);
            let used = self.tmp;
            let place = key.unwrap_or_else(|| self.place_of(i));
            let args = [self.vm, self.pin(n), self.address(place.0, place.1)];
            self.rt(rt::no_key as *const u8, &args, None);
            self.jump(self.fail_block(), &[]);
            self.tmp = used;
            self.b.switch_to_block(ok);
            if self.f.is_open(n.ty) {
                // It can be in the place that `find` used for it.
                let pair = self.copy(found, 0);
                self.drop_key(i, key);
                self.free(v);
                self.put(self.base, self.offset(tmp), pair);
                self.set_tmp(tmp + 1);
                return Val::Temp(tmp);
            }
            self.drop_key(i, key);
            found
        } else {
            let i = self.scalar(i, Repr::Int);
            let list = self.load(at, offset + PAYLOAD);
            match kind {
                Whole::Tight(t) => {
                    self.trust(at, offset, t);
                    let at = self.tight_item(list, i, n, t);
                    let x = self.load_tight(at, t);
                    self.free(v);
                    self.tmp = tmp;
                    return x;
                }
                Whole::Open => {
                    let pair = self.open_item((at, offset), list, i, n);
                    self.free(v);
                    self.put(self.base, self.offset(tmp), pair);
                    self.set_tmp(tmp + 1);
                    return Val::Temp(tmp);
                }
                _ => self.item(list, i, n),
            }
        };
        self.tmp = tmp;
        self.part(v, found, 0, r)
    }

    /// A copy of an item from a list with any kind of items.
    fn open_item(&mut self, (at, offset): (V, i32), list: V, i: V, n: &Node) -> (V, V) {
        let (plain, other, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        let out = [self.b.append_block_param(end, I64), self.b.append_block_param(end, I64)];
        let item = self.item(list, i, n);
        let c = self.has_tag(at, offset, LIST);
        self.branch(c, plain, other);
        self.b.switch_to_block(plain);
        let (head, payload) = self.copy(item, 0);
        self.jump(end, &[head, payload]);
        self.b.switch_to_block(other);
        let t = self.tmp;
        self.max_tmp = self.max_tmp.max(t + 1);
        let args = [self.address(at, offset), i, self.temp_address(t)];
        self.rt(rt::item as *const u8, &args, None);
        let (head, payload) = (self.load(self.base, self.offset(t)), self.load(self.base, self.offset(t) + PAYLOAD));
        // It moves out of the temporary.
        let (unit, offset) = (self.int(UNIT), self.offset(t));
        self.b.ins().store(FLAGS, unit, self.base, offset);
        self.jump(end, &[head, payload]);
        self.b.switch_to_block(end);
        (out[0], out[1])
    }

    /// The address of a key's value, for the nodes of the map and the key. Goes to `missing` if there
    /// is none. Also returns where the key is, for `drop_key` in both cases. A number in a register
    /// isn't anywhere.
    fn find(&mut self, map: (V, i32), (whole, index): (&Node, &'p Node), key: Val, missing: ir::Block) -> (V, Option<(V, i32)>) {
        let (r, is_open) = self.f.values(whole.ty);
        if let (Val::Int(k), false) = (key, is_open) {
            let map = self.load(map.0, map.1 + PAYLOAD);
            let name = if let Kind::Load(Loc::Local(slot)) = whole.kind { Some((slot, index)) } else { None };
            return (self.probe(map, k, missing, name, matches!(r, Repr::Int | Repr::Float)), None);
        }
        let key = self.place_of(key);
        let mut args = vec![self.address(map.0, map.1), self.address(key.0, key.1)];
        let f = if is_open {
            self.max_tmp = self.max_tmp.max(self.tmp + 1);
            args.push(self.temp_address(self.tmp));
            rt::map_find_any as *const u8
        } else {
            rt::map_find as *const u8
        };
        let found = self.rt(f, &args, Some(I64)).expect("returns an address");
        let yes = self.b.create_block();
        self.branch(found, yes, missing);
        self.b.switch_to_block(yes);
        (found, Some(key))
    }

    fn drop_key(&mut self, key: Val, place: Option<(V, i32)>) {
        if let (Some((at, offset)), false) = (place, matches!(key, Val::Borrow(..))) {
            self.drop_at(at, offset);
        }
    }

    /// Finds an int in a map without calling anything, like `Table::find` in `values.rs`. `numbers`
    /// says that the values are numbers. They have no tags there. `name` is the map in a variable and
    /// the key.
    fn probe(&mut self, map: V, key: V, missing: ir::Block, name: Option<(usize, &'p Node)>, numbers: bool) -> V {
        let which = !numbers as usize;
        let table = self.layout.inner + Map::TABLES[which] as i32;
        let start = self.load(map, table + Map::START as i32);
        let mask = self.load(map, table + Map::MASK as i32);
        let [search, look, other, next, found] = [(); 5].map(|_| self.b.create_block());
        let i = self.b.append_block_param(look, I64);
        let out = self.b.append_block_param(found, I64);
        // This one marks free places, and has its own place behind the others.
        let c = self.b.ins().icmp_imm_s(IntCC::Equal, key, Map::FREE);
        let (special, usual) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(special);
        self.branch(c, special, usual);
        self.b.switch_to_block(special);
        let end = self.b.ins().iadd_imm_s(mask, 1);
        let end = self.scaled(start, end, Map::SLOTS[which] as i64);
        let c = self.b.ins().load(I8, FLAGS, map, table + Map::HAS_FREE as i32);
        self.b.ins().brif(c, found, &[BlockArg::Value(end)], missing, &[]);
        self.b.switch_to_block(usual);
        let before = name.and_then(|(slot, n)| self.looked.iter().find(|l| l.0 == slot && same(l.1, n)).map(|l| l.2));
        if let Some(before) = before {
            let i = self.b.use_var(before);
            let i = self.b.ins().band(i, mask);
            let at = self.scaled(start, i, Map::SLOTS[which] as i64);
            let k = self.load(at, 0);
            let c = self.b.ins().icmp(IntCC::Equal, k, key);
            self.b.ins().brif(c, found, &[BlockArg::Value(at)], search, &[]);
        } else {
            self.jump(search, &[]);
        }
        self.b.switch_to_block(search);
        let (seed, mix) = (self.int(Map::seed() as i64), self.int(Map::MIX as i64));
        let x = self.b.ins().bxor(key, seed);
        let (low, high) = (self.b.ins().imul(x, mix), self.b.ins().umulhi(x, mix));
        let hash = self.b.ins().bxor(low, high);
        let home = self.b.ins().band(hash, mask);
        self.jump(look, &[home]);
        self.b.switch_to_block(look);
        let at = self.scaled(start, i, Map::SLOTS[which] as i64);
        let k = self.load(at, 0);
        if let Some((slot, n)) = name {
            let place = before.unwrap_or_else(|| {
                let place = self.b.declare_var(I64);
                self.looked.push((slot, n, place));
                place
            });
            self.b.def_var(place, i);
        }
        let c = self.b.ins().icmp(IntCC::Equal, k, key);
        self.b.ins().brif(c, found, &[BlockArg::Value(at)], other, &[]);
        self.b.switch_to_block(other);
        let c = self.b.ins().icmp_imm_s(IntCC::Equal, k, Map::FREE);
        self.branch(c, missing, next);
        self.b.switch_to_block(next);
        let i = self.b.ins().iadd_imm_s(i, 1);
        let i = self.b.ins().band(i, mask);
        self.jump(look, &[i]);
        self.b.switch_to_block(found);
        if numbers { out } else { self.b.ins().iadd_imm_s(out, Map::VALUE as i64) }
    }

    fn steps(&mut self, place: &'p Place) -> Vec<Stepped<'p>> {
        let last = place.steps.len().wrapping_sub(1);
        let item = Tight::of(self.f.repr(place.ty));
        let small = |s: Option<&Step>| match s {
            Some(Step::Field(i, whole)) => if let Repr::Flat(f) = self.f.repr(*whole) { Some((f, *i)) } else { None },
            _ => None,
        };
        // A field of a small struct in a list is one step together with the item.
        let part = match place.steps.split_last() {
            Some((field, [.., Step::Index(_)])) => small(Some(field)),
            _ => None,
        };
        let steps = if part.is_some() { &place.steps[..last] } else { &place.steps[..] };
        (steps.iter().enumerate())
            .map(|(k, s)| match s {
                Step::Field(i, _) => Stepped::Field(*i),
                Step::Index(n) => {
                    let v = self.eval(n);
                    let i = self.scalar(v, Repr::Int);
                    match (item.filter(|_| k == last), part.filter(|_| k + 1 == last)) {
                        (_, Some((f, field))) => Stepped::Part(f, field, i, n),
                        (Some(t), _) => Stepped::Item(t, i, n),
                        _ => Stepped::Index(i, n),
                    }
                }
                Step::Item(p, n) => {
                    let v = self.eval(n);
                    Stepped::Item((*p).into(), self.scalar(v, Repr::Int), n)
                }
                Step::Key(n) => {
                    let v = self.eval(n);
                    if let Val::Int(k) = v { Stepped::Number(k, n) } else { Stepped::Key(self.to_temp(v), n) }
                }
            })
            .collect()
    }

    /// The list or struct at an address, after making sure that nothing else shares it.
    fn own(&mut self, at: V, offset: i32) -> V {
        let list = self.load(at, offset + PAYLOAD);
        let count = self.load(list, 0);
        let shared = self.b.ins().icmp_imm_u(IntCC::NotEqual, count, 1);
        let (copy, end) = (self.b.create_block(), self.b.create_block());
        let out = self.b.append_block_param(end, I64);
        self.b.set_cold_block(copy);
        self.b.ins().brif(shared, copy, &[], end, &[BlockArg::Value(list)]);
        self.b.switch_to_block(copy);
        let v = self.address(at, offset);
        self.rt(rt::own as *const u8, &[v], None);
        let list = self.load(at, offset + PAYLOAD);
        self.jump(end, &[list]);
        self.b.switch_to_block(end);
        out
    }

    /// The address of a place that is about to change. With `insert`, a missing key at the end is added.
    fn walk(&mut self, place: &'p Place, steps: &[Stepped<'p>], insert: bool) -> (V, i32) {
        if let (Loc::Local(slot), Some((last, outer))) = (place.root, steps.split_last()) {
            match (last.tight(), outer) {
                (Some((t, i, n, more)), []) => {
                    if let Some(held) = self.held(slot) {
                        if !self.owned.contains(&slot) {
                            self.own_held(slot, held);
                        }
                        return (self.held_item(slot, held, i, n, true, Some(t)), more);
                    }
                }
                (Some((t, i, n, more)), [Stepped::Index(_, row)]) => {
                    if let Some((data, len)) = self.row(slot, row) {
                        self.check_index(i, len, n, true, false);
                        return (self.tight_at(data, i, t), more);
                    }
                }
                _ => {}
            }
        }
        let Val::Borrow(mut at, mut offset) = self.read(place.root) else {
            unreachable!("variables in registers have no parts")
        };
        for (i, s) in steps.iter().enumerate() {
            (at, offset) = match s {
                Stepped::Field(i) => {
                    let fields = self.own(at, offset);
                    (fields, field_offset(*i))
                }
                Stepped::Index(i, n) => {
                    let list = self.own(at, offset);
                    (self.item(list, *i, n), 0)
                }
                Stepped::Item(..) | Stepped::Part(..) => {
                    let (t, i, n, more) = s.tight().expect("one of these");
                    self.trust(at, offset, t);
                    let list = self.own(at, offset);
                    (self.tight_item(list, i, n, t), more)
                }
                Stepped::Key(key, n) => {
                    let insert = self.b.ins().iconst(I8, (insert && i + 1 == steps.len()) as i64);
                    let args = [self.vm, self.pin(*n), self.address(at, offset), self.temp_address(*key), insert];
                    let at = self.rt(rt::map_place as *const u8, &args, Some(I64)).expect("returns an address");
                    let missing = self.b.ins().icmp_imm_u(IntCC::Equal, at, 0);
                    self.check(Some(missing));
                    self.drop_at(self.base, self.offset(*key));
                    (at, 0)
                }
                Stepped::Number(key, n) => {
                    let map = self.own(at, offset);
                    let (add, end) = (self.b.create_block(), self.b.create_block());
                    let out = self.b.append_block_param(end, I64);
                    let name = if let (Loc::Local(slot), 0) = (place.root, i) { Some((slot, *n)) } else { None };
                    let is_last = i + 1 == steps.len();
                    let tag = match self.f.repr(place.ty) {
                        Repr::Int if is_last => INT,
                        Repr::Float if is_last => FLOAT,
                        _ => UNIT,
                    };
                    let found = self.probe(map, *key, add, name, tag != UNIT);
                    self.jump(end, &[found]);
                    self.b.switch_to_block(add);
                    let insert = self.b.ins().iconst(I8, (insert && is_last) as i64);
                    let args = [self.vm, self.pin(*n), self.address(at, offset), *key, insert, self.int(tag)];
                    let new = self.rt(rt::map_add as *const u8, &args, Some(I64)).expect("returns an address");
                    let missing = self.b.ins().icmp_imm_u(IntCC::Equal, new, 0);
                    self.check(Some(missing));
                    self.jump(end, &[new]);
                    self.b.switch_to_block(end);
                    (out, 0)
                }
            };
        }
        (at, offset)
    }

    fn assign(&mut self, n: &'p Node, place: &'p Place, op: Option<BinOp>, x: &'p Node) {
        let tmp = self.tmp;
        let r = self.f.repr(place.ty);
        let by = if let Kind::Int(i) = x.kind { Some(i) } else { None };
        if let Loc::Local(i) = place.root {
            if let Slot::Var(var, r) = self.slots[i] {
                let v = self.eval(x);
                let mut v = self.scalar(v, r);
                if let Some(op) = op {
                    let old = self.b.use_var(var);
                    self.facts[old] = self.known.of(i);
                    v = self.arith(op, n, r, old, v, by);
                }
                self.b.def_var(var, v);
                return self.known.set(i, self.facts[v]);
            }
            if let Slot::Nothing = self.slots[i] {
                let v = self.eval(x);
                return self.free(v);
            }
            if let Slot::Flat(vars, f) = self.slots[i] {
                let v = self.eval(x);
                let Some(Step::Field(field, _)) = place.steps.first() else { return self.set_slot(i, v) };
                let (var, r) = (vars[*field], f.field(*field));
                let mut v = self.scalar(v, r);
                if let Some(op) = op {
                    let old = self.b.use_var(var);
                    v = self.arith(op, n, r, old, v, by);
                }
                return self.b.def_var(var, v);
            }
        }
        if let (Some(BinOp::Add), Some(texts)) = (op, texts(x)) {
            // Looking up a place can fail, and then there may be nothing in the frame that isn't counted.
            if place.steps.is_empty() || matches!(texts, [Node { kind: Kind::Str(s), .. }] if is_short(s)) {
                return self.append_texts(n, place, texts);
            }
        }
        // Indexes are worked out before the value, in reading order.
        let steps = self.steps(place);
        let v = self.eval(x);
        self.known.unsure(n);
        if let (Some((Stepped::Index(i, at), outer)), true) = (steps.split_last(), self.f.is_open(place.ty)) {
            // The list can have any kind of items.
            let t = self.to_temp(v);
            let whole = self.walk(place, outer, false);
            let list = self.own(whole.0, whole.1);
            self.item(list, *i, at);
            let args = [self.vm, self.pin(n), self.address(whole.0, whole.1), *i, self.temp_address(t)];
            let status = self.rt(rt::set_item as *const u8, &args, Some(I8));
            self.check(status);
            self.tmp = tmp;
            return;
        }
        if let ([outer @ .., Stepped::Index(i, at), Stepped::Field(k)], Some(Step::Field(_, whole))) = (steps.as_slice(), place.steps.last()) {
            if self.f.is_open(*whole) {
                // With other types the same struct can be one that lists keep without a tag.
                let t = self.to_temp(v);
                let whole = self.walk(place, outer, false);
                let list = self.own(whole.0, whole.1);
                self.item(list, *i, at);
                let field = self.int(*k as i64);
                let args = [self.vm, self.pin(n), self.address(whole.0, whole.1), *i, field, self.temp_address(t)];
                let status = self.rt(rt::set_part as *const u8, &args, Some(I8));
                self.check(status);
                self.tmp = tmp;
                return;
            }
        }
        let (number, whole) = (matches!(r, Repr::Int | Repr::Float), self.f.is_open(place.ty));
        if let Some((last @ (Stepped::Key(..) | Stepped::Number(..)), outer)) = steps.split_last() {
            // Maps keep ints with numbers in another way than the rest.
            let any_key = matches!(last, Stepped::Key(_, k) if self.f.is_open(k.ty));
            if whole || (any_key && number && op.is_none()) {
                let t = self.to_temp(v);
                let (key, at) = match *last {
                    Stepped::Number(k, at) => (self.to_temp(Val::Int(k)), at),
                    Stepped::Key(key, at) => (key, at),
                    _ => unreachable!("one of these"),
                };
                let map = self.walk(place, outer, false);
                self.own(map.0, map.1);
                let args = [self.vm, self.pin(n), self.pin(at), self.address(map.0, map.1), self.temp_address(key), self.temp_address(t)];
                let status = self.rt(rt::map_set as *const u8, &args, Some(I8));
                self.check(status);
                self.drop_at(self.base, self.offset(key));
                self.tmp = tmp;
                return;
            }
        }
        // The place can be inside what `v` borrows from.
        let v = match v {
            Val::Borrow(..) if in_registers(r) => {
                let parts = self.in_pieces(v, r);
                Self::of_pieces(r, &parts)
            }
            Val::Borrow(..) => Val::Temp(self.to_temp(v)),
            v => v,
        };
        if let Some((t, _, i, _)) = steps.last().and_then(Stepped::tight) {
            let mut parts = self.in_pieces(v, r);
            let (at, offset) = self.walk(place, &steps, false);
            if let (Loc::Local(slot), 1, true) = (place.root, steps.len(), calm(x)) {
                self.known.checked(slot, i);
            }
            let field = matches!(steps.last(), Some(Stepped::Part(..)));
            if let Some(op) = op {
                let old = if field { Self::of_scalar(r, self.b.ins().load(register(r).expect("a scalar"), FLAGS, at, offset)) } else { self.load_tight(at, t) };
                let old = self.scalar(old, r);
                parts[0] = self.arith(op, n, r, old, parts[0], by);
            }
            if t == Tight::Bytes {
                self.check_byte(parts[0], n);
            }
            if field {
                self.store_field(at, offset, r, parts[0]);
            } else {
                self.store_tight(at, t, &parts);
            }
            self.tmp = tmp;
            return;
        }
        match op {
            Some(op) if matches!(r, Repr::Int | Repr::Float) => {
                let v = self.scalar(v, r);
                let (at, offset) = self.walk(place, &steps, false);
                let old = load_scalar(&mut self.b, r, at, offset);
                let v = self.arith(op, n, r, old, v, by);
                self.b.ins().store(FLAGS, v, at, offset + PAYLOAD);
            }
            Some(_) => {
                let t = self.to_temp(v);
                let (at, offset) = self.walk(place, &steps, false);
                let args = [self.vm, self.pin(n), self.address(at, offset), self.temp_address(t)];
                let status = self.rt(rt::update as *const u8, &args, Some(I8));
                self.check(status);
            }
            None => {
                let (at, offset) = self.walk(place, &steps, true);
                if let Val::Flat(parts, f) = v {
                    self.put_fields(at, offset, parts, f);
                } else if let (Some(Stepped::Number(..)), true) = (steps.last(), number) {
                    let v = self.scalar(v, r);
                    self.b.ins().store(FLAGS, v, at, offset + PAYLOAD);
                } else {
                    let pair = self.take(v);
                    if !matches!(r, Repr::Int | Repr::Float | Repr::Bool) {
                        self.drop_at(at, offset);
                    }
                    self.put(at, offset, pair);
                }
            }
        }
        self.tmp = tmp;
    }

    /// `text += ...`, without making the text on the right first.
    fn append_texts(&mut self, n: &'p Node, place: &'p Place, texts: &'p [Node]) {
        let tmp = self.tmp;
        let steps = self.steps(place);
        let first = self.tmp;
        let short = match texts {
            [Node { kind: Kind::Str(s), .. }] if is_short(s) => Some(s),
            _ => None,
        };
        let lent = if short.is_some() { 0 } else { self.texts(texts) };
        self.known.unsure(n);
        let (at, offset) = self.walk(place, &steps, false);
        let end = self.b.create_block();
        if let Some(s) = short {
            // There is room, and nothing else shares it.
            let text = self.load(at, offset + PAYLOAD);
            let (count, len, room) = (self.load(text, 0), self.load(text, Text::LEN), self.load(text, Text::ROOM));
            let a = self.b.ins().icmp_imm_u(IntCC::Equal, count, 1);
            let more = self.b.ins().iadd_imm_s(len, 8);
            let c = self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, more, room);
            let c = self.b.ins().band(a, c);
            let (fits, other) = (self.b.create_block(), self.b.create_block());
            self.b.set_cold_block(other);
            self.branch(c, fits, other);
            self.b.switch_to_block(fits);
            let mut bytes = [0; 8];
            bytes[..s.len()].copy_from_slice(s.as_bytes());
            let bytes = self.int(i64::from_le_bytes(bytes));
            let to = self.b.ins().iadd(text, len);
            self.b.ins().store(FLAGS, bytes, to, Text::BYTES);
            let len = self.b.ins().iadd_imm_s(len, s.len() as i64);
            self.b.ins().store(FLAGS, len, text, Text::LEN);
            let zero = self.int(0);
            self.b.ins().store(FLAGS, zero, text, Text::HASH);
            self.jump(end, &[]);
            self.b.switch_to_block(other);
            let args = [self.address(at, offset), self.pin(s)];
            self.rt(rt::append_text as *const u8, &args, None);
        } else {
            let args = [self.vm, self.address(at, offset), self.temp_address(first), self.int(texts.len() as i64), self.int(lent)];
            self.rt(rt::append as *const u8, &args, None);
        }
        self.jump(end, &[]);
        self.b.switch_to_block(end);
        self.tmp = tmp;
    }

    /// Puts the parts of a text in temporaries. Returns which ones aren't counted, as bits.
    fn texts(&mut self, xs: &'p [Node]) -> i64 {
        // Texts in the code are there for good, so they don't have to be counted. They only
        // go into the frame when nothing can fail anymore, because then all of it is dropped.
        let (mut lent, mut fixed) = (0, vec![]);
        for (i, x) in xs.iter().enumerate() {
            let v = self.eval(x);
            if let (Kind::Str(_), Val::Borrow(at, offset), true) = (&x.kind, v, i < 64) {
                lent |= 1 << i;
                fixed.push((self.tmp, at, offset));
                self.set_tmp(self.tmp + 1);
            } else {
                self.to_temp(v);
            }
        }
        for (t, at, offset) in fixed {
            let pair = (self.load(at, offset), self.load(at, offset + PAYLOAD));
            self.put(self.base, self.offset(t), pair);
        }
        lent
    }

    /// Puts a struct in a place, which has another one or is new. The memory of a struct that
    /// nothing else uses is used again.
    fn put_fields(&mut self, at: V, offset: i32, parts: [V; Flat::MOST], f: Flat) {
        let (there, reuse, new, end) =
            (self.b.create_block(), self.b.create_block(), self.b.create_block(), self.b.create_block());
        let c = self.has_tag(at, offset, STRUCT);
        self.branch(c, there, new);
        self.b.switch_to_block(there);
        let fields = self.load(at, offset + PAYLOAD);
        let count = self.load(fields, 0);
        let c = self.b.ins().icmp_imm_u(IntCC::Equal, count, 1);
        self.branch(c, reuse, new);
        self.b.switch_to_block(reuse);
        for (i, v) in parts[..f.len].iter().enumerate() {
            store_scalar(&mut self.b, f.field(i), *v, fields, field_offset(i));
        }
        self.jump(end, &[]);
        self.b.switch_to_block(new);
        let pair = self.take(Val::Flat(parts, f));
        self.drop_at(at, offset);
        self.put(at, offset, pair);
        self.jump(end, &[]);
        self.b.switch_to_block(end);
    }

    fn push(&mut self, place: &'p Place, x: &'p Node) {
        let tmp = self.tmp;
        let v = self.eval(x);
        if let Some(t) = Tight::of(self.f.repr(x.ty)) {
            let parts = self.in_pieces(v, t.repr());
            return self.push_tight(place, t, &parts);
        }
        let open = self.f.is_open(x.ty);
        let v = if matches!(v, Val::Borrow(..)) || open { Val::Temp(self.to_temp(v)) } else { v };
        let steps = self.steps(place);
        let (at, offset) = self.walk(place, &steps, false);
        if let (Val::Temp(t), true) = (v, open) {
            self.push_open(at, offset, t);
        } else {
            self.append(at, offset, v);
        }
        self.tmp = tmp;
    }

    /// Moves an item of any type from a temporary to the end of the list at an address.
    fn push_open(&mut self, at: V, offset: i32, t: usize) {
        let args = [self.address(at, offset), self.temp_address(t)];
        self.rt(rt::push as *const u8, &args, None);
    }

    fn push_tight(&mut self, place: &'p Place, t: Tight, parts: &[V]) {
        let tmp = self.tmp;
        let steps = self.steps(place);
        let (at, offset) = self.walk(place, &steps, false);
        self.append_tight(at, offset, t, parts);
        self.tmp = tmp;
    }

    /// Adds a number, a bool or a small struct to the end of the list at an address.
    fn append_tight(&mut self, at: V, offset: i32, t: Tight, parts: &[V]) {
        let list = self.load(at, offset + PAYLOAD);
        let count = self.load(list, 0);
        let len = self.load(list, self.layout.len);
        let cap = self.load(list, self.layout.cap);
        // It is kept in the right way, nothing else shares it, and there is room.
        let a = self.has_tag(at, offset, t.tag());
        let b = self.b.ins().icmp_imm_u(IntCC::Equal, count, 1);
        let c = self.b.ins().icmp(IntCC::UnsignedLessThan, len, cap);
        let c = self.b.ins().band(b, c);
        let c = self.b.ins().band(a, c);
        let (fits, other, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(other);
        self.branch(c, fits, other);
        self.b.switch_to_block(fits);
        let data = self.load(list, self.layout.data);
        let to = self.tight_at(data, len, t);
        self.store_tight(to, t, parts);
        let len = self.b.ins().iadd_imm_s(len, 1);
        self.b.ins().store(FLAGS, len, list, self.layout.len);
        self.jump(end, &[]);
        self.b.switch_to_block(other);
        let helper = match t {
            Tight::Bytes => rt::push_byte as *const u8,
            Tight::Floats => rt::push_float as *const u8,
            Tight::Ints => rt::push_int as *const u8,
            Tight::Reals => rt::push_real as *const u8,
            Tight::Bools => rt::push_bool as *const u8,
            Tight::Rows(_) => std::ptr::null(),
        };
        if helper.is_null() {
            let used = self.tmp;
            let v = self.to_temp(Self::of_pieces(t.repr(), parts));
            self.push_open(at, offset, v);
            self.tmp = used;
        } else {
            let args = [self.address(at, offset), parts[0]];
            self.rt(helper, &args, None);
        }
        self.jump(end, &[]);
        self.b.switch_to_block(end);
    }

    /// Adds a value to the end of the list at an address, when its type isn't open.
    fn append(&mut self, at: V, offset: i32, v: Val) {
        let list = self.own(at, offset);
        let len = self.load(list, self.layout.len);
        let cap = self.load(list, self.layout.cap);
        let c = self.b.ins().icmp(IntCC::UnsignedLessThan, len, cap);
        let (fits, grow, end) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(grow);
        self.branch(c, fits, grow);
        let used = self.tmp;
        self.b.switch_to_block(fits);
        let data = self.load(list, self.layout.data);
        let to = self.b.ins().ishl_imm_u(len, 4);
        let to = self.b.ins().iadd(data, to);
        let pair = self.take(v);
        self.put(to, 0, pair);
        let len = self.b.ins().iadd_imm_s(len, 1);
        self.b.ins().store(FLAGS, len, list, self.layout.len);
        self.jump(end, &[]);
        self.tmp = used;
        self.b.switch_to_block(grow);
        let t = self.to_temp(v);
        self.push_open(at, offset, t);
        self.jump(end, &[]);
        self.b.switch_to_block(end);
        self.tmp = used;
    }

    // ---- patterns ----

    /// Which variant this is, if the patterns ask for that.
    fn variant(&mut self, p: &Pat, v: Val) -> Option<V> {
        match (p, v) {
            (Pat::Variant(..), Val::Borrow(at, offset)) => {
                if cfg!(debug_assertions) {
                    let c = self.has_tag(at, offset, VARIANT);
                    self.b.ins().trapz(c, TrapCode::unwrap_user(2));
                }
                // The processor needs longer to read comparisons of 16 bits.
                Some(self.b.ins().uload16(ir::types::I32, FLAGS, at, offset + 2))
            }
            _ => None,
        }
    }

    /// Goes to `no` when the value doesn't match. Binds variables on the way. `variant` is known
    /// when an earlier pattern asked for it.
    fn pattern(&mut self, p: &'p Pat, v: Val, variant: Option<V>, no: ir::Block) {
        let tag = |g: &mut Self, tag| {
            let Val::Borrow(at, offset) = v else { unreachable!("not a scalar") };
            let c = g.has_tag(at, offset, tag);
            g.need(c, no);
            (at, offset)
        };
        match p {
            _ if matches!(v, Val::Never) => {}
            Pat::Wild => {}
            Pat::Bind(slot) => self.set_slot(*slot, v),
            Pat::Int(i) => {
                let x = self.scalar(v, Repr::Int);
                let c = self.b.ins().icmp_imm_s(IntCC::Equal, x, *i);
                self.need(c, no);
            }
            Pat::Bool(want) => {
                let x = self.scalar(v, Repr::Bool);
                let c = self.b.ins().icmp_imm_u(IntCC::Equal, x, *want as i64);
                self.need(c, no);
            }
            Pat::Str(s) => {
                let Val::Borrow(at, offset) = v else { unreachable!("text is in memory") };
                let args = [self.address(at, offset), self.pin(s)];
                let c = self.rt(rt::is_str as *const u8, &args, Some(I8)).expect("returns a bool");
                self.need(c, no);
            }
            Pat::None => {
                tag(self, NONE);
            }
            Pat::Some(p) => {
                let (at, offset) = tag(self, SOME);
                let inner = self.load(at, offset + PAYLOAD);
                let v = Val::Borrow(inner, self.layout.inner);
                let variant = self.variant(p, v);
                self.pattern(p, v, variant, no);
            }
            Pat::Variant(i, ps) => {
                let (Val::Borrow(at, offset), Some(found)) = (v, variant) else { unreachable!("not a scalar") };
                let c = self.b.ins().icmp_imm_u(IntCC::Equal, found, *i as i64);
                self.need(c, no);
                if ps.is_empty() {
                    return;
                }
                let parts = self.load(at, offset + PAYLOAD);
                for (i, p) in ps.iter().enumerate() {
                    let v = Val::Borrow(parts, field_offset(i));
                    let variant = self.variant(p, v);
                    self.pattern(p, v, variant, no);
                }
            }
        }
    }

    fn need(&mut self, c: V, no: ir::Block) {
        let ok = self.b.create_block();
        self.branch(c, ok, no);
        self.b.switch_to_block(ok);
    }

    // ---- nodes ----

    fn eval(&mut self, n: &'p Node) -> Val {
        if let Some((_, v)) = self.seen.iter().find(|(seen, _)| same(seen, n)) {
            return *v;
        }
        let tmp = self.tmp;
        let v = match &n.kind {
            // Parts of `"..."` have no type of their own.
            Kind::Str(s) => return self.constant(Value::Str(s.clone())),
            Kind::None => return Val::Tag(NONE),
            _ => self.node(n),
        };
        let v = self.fit(v, self.f.repr(n.ty));
        self.note(n, v);
        debug_assert!(self.tmp == tmp + matches!(v, Val::Temp(_)) as usize || matches!(v, Val::Never));
        if let Val::Never = v {
            self.tmp = tmp;
        }
        v
    }

    /// Remembers what a node is while a condition is evaluated.
    fn note(&mut self, n: &'p Node, v: Val) {
        if let Some(noted) = &mut self.noted {
            if matches!(v, Val::Int(_) | Val::Float(_) | Val::Bool(_)) {
                noted.push((n, v));
            }
        }
    }

    fn node(&mut self, n: &'p Node) -> Val {
        let (tmp, p) = (self.tmp, self.p);
        let r = self.f.repr(n.ty);
        match &n.kind {
            Kind::Int(i) => {
                let v = self.int(*i);
                self.facts[v] = Known::between(*i, *i);
                Val::Int(v)
            }
            Kind::Float(f) => Val::Float(self.b.ins().f64const(*f)),
            Kind::Bool(b) => Val::Bool(self.b.ins().iconst(I8, *b as i64)),
            Kind::Unit => Val::Tag(UNIT),
            Kind::Str(_) | Kind::None => unreachable!("handled by `eval`"),
            Kind::Load(Loc::Local(i)) if matches!(self.slots[*i], Slot::Memory) && self.moves.contains(&std::ptr::from_ref(n)) => {
                let from = (*i as i64 * SIZE) as i32;
                let pair = (self.load(self.base, from), self.load(self.base, from + PAYLOAD));
                let unit = self.int(UNIT);
                self.b.ins().store(FLAGS, unit, self.base, from);
                self.put(self.base, self.offset(tmp), pair);
                self.set_tmp(tmp + 1);
                Val::Temp(tmp)
            }
            Kind::Load(loc) => self.read(*loc),
            Kind::Some(x) => {
                let v = self.eval(x);
                let pair = self.take(v);
                let pair = self.some(pair);
                self.set_tmp(tmp + 1);
                self.put(self.base, self.offset(tmp), pair);
                Val::Temp(tmp)
            }
            Kind::List(xs) if xs.len() > MAX_LITERAL => {
                self.op(n, tmp, 0);
                for x in xs {
                    let v = self.eval(x);
                    let t = self.to_temp(v);
                    let args = [self.temp_address(tmp), self.temp_address(t)];
                    self.rt(rt::push as *const u8, &args, None);
                    self.tmp = t;
                }
                Val::Temp(tmp)
            }
            Kind::Map(xs) if xs.len() > MAX_LITERAL => {
                self.op(n, tmp, 0);
                for (k, v) in xs {
                    let key = self.eval(k);
                    let key = self.to_temp(key);
                    let v = self.eval(v);
                    let t = self.to_temp(v);
                    let args = [self.temp_address(tmp), self.temp_address(key), self.temp_address(t)];
                    self.rt(rt::map_put as *const u8, &args, None);
                    self.drop_at(self.base, self.offset(key));
                    self.tmp = tmp + 1;
                }
                Val::Temp(tmp)
            }
            Kind::List(xs) => self.op_with(n, xs),
            Kind::Interp(xs) => {
                let lent = self.texts(xs);
                let args = [self.vm, self.temp_address(tmp), self.int(xs.len() as i64), self.int(lent)];
                self.rt(rt::interp as *const u8, &args, None);
                self.set_tmp(tmp + 1);
                Val::Temp(tmp)
            }
            Kind::Map(xs) => self.op_with(n, xs.iter().flat_map(|(k, v)| [k, v])),
            Kind::Struct(_, fields) if matches!(r, Repr::Flat(_)) => {
                let mut parts = vec![None; fields.len()];
                for (i, x) in fields {
                    let v = self.eval(x);
                    parts[*i] = Some(self.scalar(v, self.f.repr(x.ty)));
                }
                let parts: Vec<V> = parts.into_iter().map(|x| x.expect("every field has a value")).collect();
                Self::of_pieces(r, &parts)
            }
            Kind::Struct(id, fields) => {
                let head = STRUCT | (*id as i64) << 32;
                self.make(head, fields.len(), fields.iter().map(|(i, x)| (*i, x)))
            }
            Kind::Variant(id, i, xs) if xs.is_empty() => {
                self.constant(Value::Variant(*i as u16, *id as u32, vec![].into()))
            }
            Kind::Variant(id, i, xs) => {
                let head = VARIANT | (*i as i64) << 16 | (*id as i64) << 32;
                self.make(head, xs.len(), xs.iter().enumerate())
            }
            Kind::Lambda(f, captures) => {
                self.jit.id(f);
                for (loc, _) in captures {
                    let v = self.read(*loc);
                    self.to_temp(v);
                }
                self.op(n, tmp, captures.len())
            }
            Kind::FnValue(id) => {
                self.jit.id(&p.fns[*id]);
                self.op(n, tmp, 0)
            }
            Kind::CallValue(f, args) => self.call_value(n, f, args),
            Kind::CallService(s, m, args) if self.p.libraries.get(s).is_some_and(|l| l.functions[*m].is_simple()) => {
                self.call_library(n, *s, *m, args)
            }
            Kind::CallService(_, _, args) | Kind::CallBuiltin(_, args) => self.op_with(n, args),
            Kind::Take(i, field) => {
                let r = self.f.repr(n.ty);
                if let Slot::Flat(vars, f) = self.slots[*i] {
                    let x = self.b.use_var(vars[*field]);
                    return Self::of_scalar(f.field(*field), x);
                }
                let fields = self.load(self.base, (*i as i64 * SIZE) as i32 + PAYLOAD);
                let at = field_offset(*field);
                if register(r).is_some() {
                    let x = load_scalar(&mut self.b, r, fields, at);
                    return Self::of_scalar(r, x);
                }
                let pair = (self.load(fields, at), self.load(fields, at + PAYLOAD));
                let unit = self.int(UNIT);
                self.b.ins().store(FLAGS, unit, fields, at);
                let t = self.tmp;
                self.put(self.base, self.offset(t), pair);
                self.set_tmp(t + 1);
                self.fit(Val::Temp(t), r)
            }
            Kind::FromJson(x, _, shapes) => self.op_with(n, std::iter::once(&**x).chain(shapes)),
            Kind::Shape(_, shapes) => self.op_with(n, shapes),
            Kind::CallFn(id, args) => self.call(n, *id, args),
            Kind::Method(m, x, args) => self.method(n, *m, x, args),
            Kind::Binary(op, a, b) if !self.read.is_empty() && is_slow(self.f, n, op) => match self.again(n) {
                Some(parts) => Val::Float(parts[0]),
                None => {
                    let v = self.binary(n, op, a, b);
                    self.keep(n, v)
                }
            },
            Kind::Binary(op, a, b) => self.binary(n, op, a, b),
            Kind::Not(x) => {
                let v = self.eval(x);
                let v = self.scalar(v, Repr::Bool);
                Val::Bool(self.b.ins().bxor_imm_u(v, 1))
            }
            Kind::Neg(x) => match self.f.repr(x.ty) {
                Repr::Int => {
                    let v = self.eval(x);
                    let v = self.scalar(v, Repr::Int);
                    let known = self.facts[v];
                    if known.has(i64::MIN) {
                        let c = self.b.ins().icmp_imm_s(IntCC::Equal, v, i64::MIN);
                        self.fail_if(c, n, Failure::Overflow, None, None);
                    }
                    let v = self.b.ins().ineg(v);
                    self.facts[v] = Known::between(known.high.saturating_neg(), known.low.saturating_neg());
                    Val::Int(v)
                }
                Repr::Float => {
                    let v = self.eval(x);
                    let v = self.scalar(v, Repr::Float);
                    Val::Float(self.b.ins().fneg(v))
                }
                _ => self.op_with(n, [&**x]),
            },
            Kind::Try(x) => {
                let v = self.eval(x);
                let (at, offset) = self.place_of(v);
                let v = if let Val::Borrow(..) = v { v } else { Val::Temp(tmp) };
                let whole = self.address(at, offset);
                let inner = self.rt(rt::inside as *const u8, &[whole], Some(I64)).expect("returns an address");
                let (go, stop) = (self.b.create_block(), self.b.create_block());
                self.branch(inner, go, stop);
                let used = self.tmp;
                self.b.switch_to_block(stop);
                self.leave(v);
                self.tmp = used;
                self.b.switch_to_block(go);
                self.part(v, inner, 0, r)
            }
            Kind::If(c, t, e) => match self.choose(n, c, t, e.as_deref()) {
                Some(v) => v,
                None => self.branches(c, t, e.as_deref(), r),
            },
            Kind::Match(x, arms) => {
                let join = self.join_block(r);
                let v = self.eval(x);
                // What patterns look at. Scalars stay in registers.
                let (whole, look) = match v {
                    Val::Int(_) | Val::Float(_) | Val::Bool(_) | Val::Flat(..) | Val::Borrow(..) | Val::Never => (v, v),
                    v => {
                        let t = self.to_temp(v);
                        (Val::Temp(t), Val::Borrow(self.base, self.offset(t)))
                    }
                };
                let used = self.tmp;
                let before = self.known.clone();
                let mut after: Option<State> = None;
                let variant = arms.iter().find_map(|(pat, _)| self.variant(pat, look));
                for (i, (pat, body)) in arms.iter().enumerate() {
                    let next = self.b.create_block();
                    // Each arm is as likely as the others. The later ones are tested less often.
                    let (test, arm) = ((arms.len() / (arms.len() - i)).ilog2() as i32, arms.len().ilog2() as i32);
                    self.heat(-test);
                    self.pattern(pat, look, variant, next);
                    self.free(whole);
                    self.heat(test - arm);
                    let v = self.eval(body);
                    // After an arm that jumps away, only the other ones count.
                    let known = std::mem::replace(&mut self.known, before.clone());
                    match &mut after {
                        _ if matches!(v, Val::Never) => {}
                        Some(after) => after.meet(&known),
                        None => after = Some(known),
                    }
                    self.end_branch(v, r, join, tmp);
                    self.heat(arm);
                    self.tmp = used;
                    self.b.switch_to_block(next);
                }
                self.known = after.unwrap_or(before);
                // The checker makes sure every case is handled.
                self.b.ins().trap(TrapCode::unwrap_user(1));
                self.tmp = tmp;
                self.joined(r, join)
            }
            Kind::Block(xs, has_value) => {
                let mut last = Val::Tag(UNIT);
                let mut left = false;
                for (i, x) in xs.iter().enumerate() {
                    last = self.eval(x);
                    left |= matches!(last, Val::Never);
                    if i + 1 < xs.len() || !has_value {
                        self.free(last);
                        last = Val::Tag(UNIT);
                    }
                }
                if left && !has_value { Val::Never } else { last }
            }
            Kind::Push(place, x) => {
                self.push(place, x);
                self.known.unsure(n);
                Val::Tag(UNIT)
            }
            Kind::Pop(place) => {
                let steps = self.steps(place);
                let (at, offset) = self.walk(place, &steps, false);
                self.set_tmp(tmp + 1);
                let args = [self.address(at, offset), self.temp_address(tmp)];
                self.rt(rt::pop as *const u8, &args, None);
                self.known.unsure(n);
                Val::Temp(tmp)
            }
            Kind::Remove(place, key) => {
                let v = self.eval(key);
                let t = self.to_temp(v);
                let steps = self.steps(place);
                let (at, offset) = self.walk(place, &steps, false);
                let args = [self.address(at, offset), self.temp_address(t)];
                self.rt(rt::remove as *const u8, &args, None);
                self.known.unsure(n);
                self.tmp = tmp + 1;
                Val::Temp(t)
            }
            Kind::Field(x, i) => {
                let v = self.eval(x);
                if let Val::Flat(parts, f) = v {
                    return Self::of_scalar(f.field(*i), parts[*i]);
                }
                let (at, offset) = self.place_of(v);
                let fields = self.load(at, offset + PAYLOAD);
                self.part(v, fields, field_offset(*i), r)
            }
            Kind::Index(x, i) => {
                let kind = if self.f.is_open(n.ty) { Whole::Open } else { Tight::of(r).map_or(Whole::List, Whole::Tight) };
                self.index(n, x, i, kind)
            }
            Kind::Key(x, i) => self.index(n, x, i, Whole::Map),
            Kind::Item(p, x, i) => self.index(n, x, i, Whole::Tight((*p).into())),
            Kind::PushItem(p, place, x) => {
                let t = Tight::from(*p);
                let v = self.eval(x);
                let v = self.scalar(v, t.repr());
                if t == Tight::Bytes {
                    self.check_byte(v, n);
                }
                self.push_tight(place, t, &[v]);
                self.known.unsure(n);
                Val::Tag(UNIT)
            }
            Kind::Provide(layers, body) => {
                self.rt(rt::push_env as *const u8, &[self.vm], None);
                let fail = self.b.create_block();
                self.b.set_cold_block(fail);
                self.leaves.push((fail, self.fail_block()));
                self.fails.push(fail);
                for (id, args) in layers {
                    let layer = &p.layers[*id];
                    for f in layer.state.iter().chain(&layer.methods) {
                        self.jit.id(f);
                    }
                    for x in args {
                        let v = self.eval(x);
                        self.to_temp(v);
                    }
                    self.sync(self.tmp);
                    let args =
                        [self.vm, self.int(*id as i64), self.temp_address(tmp), self.int(args.len() as i64)];
                    let status = self.rt(rt::layer as *const u8, &args, Some(I8));
                    self.check(status);
                    self.tmp = tmp;
                }
                let v = self.eval(body);
                self.rt(rt::pop_env as *const u8, &[self.vm], None);
                self.fails.pop();
                v
            }
            Kind::Return(x) => {
                let v = x.as_ref().map_or(Val::Tag(UNIT), |x| self.eval(x));
                self.leave(v);
                self.never()
            }
            Kind::Break | Kind::Continue => {
                let l = self.loops.last().expect("the checker saw a loop");
                let (to, tmp, provides) =
                    (if matches!(n.kind, Kind::Break) { l.exit } else { l.next }, l.tmp, l.provides);
                self.unwind(tmp, provides);
                self.jump(to, &[]);
                self.never()
            }
            Kind::Let(slot, x) => {
                let v = self.eval(x);
                self.set_slot(*slot, v);
                Val::Tag(UNIT)
            }
            Kind::Assign(place, op, x) => {
                self.assign(n, place, *op, x);
                Val::Tag(UNIT)
            }
            Kind::While(c, body) => {
                let (head, inside, exit) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
                let held = self.hold(&[], &[&**c, &**body]);
                let after = self.known.every_round(self.f, Some(&**c), body, &[]);
                self.heat(LOOP);
                let round = self.known.clone();
                if quiet(c) {
                    // Testing at the end of each round takes one jump less.
                    let start = self.b.create_block();
                    let read = self.read.len();
                    for (first, n) in read_again(self.f, c, body) {
                        if let Some(r) = self.read[read..].iter_mut().find(|r| std::ptr::eq(r.first, first)) {
                            r.again.push(n);
                        } else if in_registers(self.f.repr(n.ty)) {
                            let parts = registers(self.f.repr(n.ty)).map(|t| self.b.declare_var(t)).collect();
                            self.read.push(Read { first, again: vec![n], parts, done: false });
                        }
                    }
                    self.cond(c, start, exit);
                    self.b.switch_to_block(start);
                    let owned = self.own_first(body);
                    self.jump(inside, &[]);
                    self.b.switch_to_block(inside);
                    self.known.assume(self.f, c, true);
                    self.body(body, head, exit);
                    self.owned.truncate(owned);
                    self.b.switch_to_block(head);
                    // All jumps to it are there, so the variables in it can be looked at.
                    self.b.seal_block(head);
                    self.sealed[head] = true;
                    self.known.clone_from(&round);
                    let done = self.read[read..].iter_mut().map(|r| std::mem::take(&mut r.done)).collect::<Vec<_>>();
                    self.early = matches!(c.kind, Kind::Binary(BinOp::And, ..));
                    self.cond(c, inside, exit);
                    self.early = false;
                    let again = self.read.drain(read..).map(|r| r.done);
                    assert!(again.eq(done), "both read the same");
                } else {
                    self.jump(head, &[]);
                    self.b.switch_to_block(head);
                    self.cond(c, inside, exit);
                    self.b.switch_to_block(inside);
                    self.known.assume(self.f, c, true);
                    self.body(body, head, exit);
                }
                self.heat(-LOOP);
                self.known = after;
                self.held.truncate(held);
                self.b.switch_to_block(exit);
                Val::Tag(UNIT)
            }
            Kind::ForRange { slot, low, high, inclusive, body } => {
                let low = self.eval(low);
                let low = self.scalar(low, Repr::Int);
                let high = self.eval(high);
                let high = self.scalar(high, Repr::Int);
                let held = self.hold(&[*slot], &[&**body]);
                // The number of rounds stays the same, but the body may change the list that it came from.
                let mut most = self.facts[high];
                moves::changes(body, &mut |i, _| most = most.without(i));
                let (op, cc) = match inclusive {
                    true => (BinOp::Le, IntCC::SignedLessThanOrEqual),
                    false => (BinOp::Lt, IntCC::SignedLessThan),
                };
                let known = Known::between(self.facts[low].low, i64::MAX).when(op, most);
                let after = self.known.every_round(self.f, None, body, &[(*slot, known)]);
                let c = self.b.ins().icmp(cc, low, high);
                let (start, exit) = (self.b.create_block(), self.b.create_block());
                self.branch(c, start, exit);
                self.b.switch_to_block(start);
                let range = Range { slot: *slot, low, high, inclusive: *inclusive, known };
                let mut round = self.known.clone();
                round.set(*slot, known);
                if let Some(plan) = ahead::plan(self.f, *slot, body, round, &|slot| self.held(slot).is_some()) {
                    let normal = self.b.create_block();
                    let proof = self.prove(&range, &plan, normal);
                    let outer = std::mem::replace(&mut self.proof, proof);
                    self.rounds(&range, body, exit);
                    self.proof = outer;
                    self.b.switch_to_block(normal);
                    self.heat(-RARE);
                    self.rounds(&range, body, exit);
                    self.heat(RARE);
                } else {
                    self.rounds(&range, body, exit);
                }
                self.known = after;
                self.held.truncate(held);
                self.b.switch_to_block(exit);
                Val::Tag(UNIT)
            }
            Kind::ForList { slot, index, list, packed, body } => {
                let v = self.eval(list);
                self.to_temp(v);
                let item = self.f.slots[*slot];
                let kind = packed.map(Tight::from).or(Tight::of(self.f.repr(item)));
                self.get_items(tmp, kind, self.f.is_open(item));
                self.for_list(tmp, *index, &[*slot], kind, body);
                self.free(Val::Temp(tmp));
                Val::Tag(UNIT)
            }
            Kind::ForMap { key, value, map, body } => {
                let v = self.eval(map);
                self.to_temp(v);
                self.set_tmp(tmp + 2);
                let map = self.temp_address(tmp);
                self.rt(rt::map_items as *const u8, &[map], None);
                self.for_list(tmp, None, &[*key, *value], None, body);
                self.free(Val::Temp(tmp + 1));
                self.free(Val::Temp(tmp));
                Val::Tag(UNIT)
            }
            Kind::Assert(c) => {
                self.assert(n, c);
                Val::Tag(UNIT)
            }
        }
    }

    /// An `if` with a jump to one of its two parts.
    fn branches(&mut self, c: &'p Node, t: &'p Node, e: Option<&'p Node>, r: Repr) -> Val {
        let tmp = self.tmp;
        let (yes, no) = (self.b.create_block(), self.b.create_block());
        let join = if e.is_some() { self.join_block(r) } else { no };
        self.cond(c, yes, no);
        self.b.switch_to_block(yes);
        let before = self.known.clone();
        self.known.assume(self.f, c, true);
        self.heat(-HALF);
        let v = self.eval(t);
        // After a branch that jumps away, only the other one counts.
        let first = (!matches!(v, Val::Never)).then(|| std::mem::take(&mut self.known));
        self.known = before;
        self.known.assume(self.f, c, false);
        let Some(e) = e else {
            self.end_branch(v, Repr::Unit, join, tmp);
            self.heat(HALF);
            first.iter().for_each(|s| self.known.meet(s));
            return self.joined(Repr::Unit, join);
        };
        let of = |g: &Self, v: &Val| if let Val::Int(v) = v { Some(g.facts[*v]) } else { None };
        let mut value = of(self, &v);
        self.end_branch(v, r, join, tmp);
        self.b.switch_to_block(no);
        let v = self.eval(e);
        match (value, of(self, &v)) {
            (Some(a), Some(b)) => value = Some(a.or(b)),
            _ => value = None,
        }
        let left = first.is_none() && matches!(v, Val::Never);
        if let Val::Never = v {
            self.known = first.unwrap_or_default();
        } else {
            first.iter().for_each(|s| self.known.meet(s));
        }
        self.end_branch(v, r, join, tmp);
        self.heat(HALF);
        let v = self.joined(r, join);
        if left {
            return Val::Never;
        }
        if let (Val::Int(v), Some(known)) = (&v, value) {
            self.facts[*v] = known;
        }
        v
    }

    /// An `if` between two numbers that are easy to work out, or that gives a variable such a
    /// number. Both are worked out and one is taken, because a jump that the processor doesn't
    /// expect takes far longer. Returns none when this isn't one.
    fn choose(&mut self, n: &'p Node, c: &'p Node, t: &'p Node, e: Option<&'p Node>) -> Option<Val> {
        let changes = match (&one(t).kind, e) {
            (Kind::Assign(Place { root: Loc::Local(slot), steps, .. }, op, x), None) if steps.is_empty() => Some((*slot, *op, &**x)),
            (_, None) => return None,
            _ => None,
        };
        let (yes, no) = (changes.map_or(one(t), |(_, _, x)| one(x)), e.map(one));
        let r = self.f.repr(yes.ty);
        if !matches!(r, Repr::Int | Repr::Bool) || changes.is_some_and(|c| !matches!(self.slots[c.0], Slot::Var(..))) {
            return None;
        }
        let easy = match &c.kind {
            Kind::Binary(op, a, b) if op.is_comparison() => {
                let number = |n: &Node| matches!(self.f.repr(n.ty), Repr::Int | Repr::Float | Repr::Bool);
                quiet(c) && number(a) && number(b)
            }
            Kind::Index(..) | Kind::Load(Loc::Local(_)) => quiet(c),
            _ => false,
        };
        if !easy {
            return None;
        }
        let mut seen = vec![];
        always(c, &mut seen);
        let arms = [Some((yes, true)), no.map(|no| (no, false))];
        let mut cost = changes.is_some_and(|(_, op, _)| op.is_some()) as usize;
        // What the variables have to be so that nothing overflows.
        let mut limits: Vec<(usize, i64, i64)> = vec![];
        for (x, truth) in arms.into_iter().flatten() {
            cost += self.effort(x, &seen)?;
            let mut known = self.known.clone();
            known.assume(self.f, c, truth);
            if !self.fits(x, &known, &seen) {
                let (slot, _, _, low, high) = line(x)?;
                limits.push((slot, low, high));
            }
            if let Some((slot, Some(op), _)) = changes {
                let by = known.about(x);
                if !Known::result(op, known.of(slot), by).1 {
                    // Only steps like `count += 1`.
                    let by = if by.low == by.high { by.low as i128 } else { return None };
                    let by = match op {
                        BinOp::Add => by,
                        BinOp::Sub => -by,
                        _ => return None,
                    };
                    let (low, high) = ((i64::MIN as i128 - by).max(i64::MIN as i128), (i64::MAX as i128 - by).min(i64::MAX as i128));
                    limits.push((slot, low as i64, high as i64));
                }
            }
        }
        if cost > MOST_BOTH || limits.iter().any(|l| !matches!(self.slots[l.0], Slot::Var(..))) {
            return None;
        }
        let before = self.known.clone();
        let mut other = None;
        for (slot, low, high) in limits {
            let known = self.known.of(slot);
            if known.low >= low && known.high <= high {
                continue;
            }
            let v = self.read(Loc::Local(slot));
            let v = self.scalar(v, Repr::Int);
            let bad = if known.low >= low {
                let high = self.limit(high);
                self.b.ins().icmp(IntCC::SignedGreaterThan, v, high)
            } else if known.high <= high {
                let low = self.limit(low);
                self.b.ins().icmp(IntCC::SignedLessThan, v, low)
            } else {
                let v = self.b.ins().iadd_imm_s(v, low.wrapping_neg());
                self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, v, high.wrapping_sub(low))
            };
            let other = *other.get_or_insert_with(|| self.b.create_block());
            self.b.set_cold_block(other);
            self.unless(bad, other);
            let known = known.when(BinOp::Ge, Known::between(low, low)).when(BinOp::Le, Known::between(high, high));
            self.known.learn(slot, known);
        }
        let outer = self.noted.replace(vec![]);
        let v = self.eval(c);
        let truth = self.scalar(v, Repr::Bool);
        // These are worked out already, and nothing has changed since.
        let noted = std::mem::replace(&mut self.noted, outer).unwrap_or_default();
        let mut values = vec![];
        let start = self.known.clone();
        for (x, is) in arms.into_iter().flatten() {
            self.known.assume(self.f, c, is);
            let again = noted.iter().filter(|(n, _)| seen.iter().any(|x| std::ptr::eq(*x, *n))).copied().collect();
            let outer = std::mem::replace(&mut self.seen, again);
            let v = self.eval(x);
            let mut v = self.scalar(v, r);
            self.seen = outer;
            if let Some((slot, Some(op), _)) = changes {
                let old = self.read(Loc::Local(slot));
                let old = self.scalar(old, r);
                v = self.arith(op, n, r, old, v, None);
            }
            values.push(v);
            self.known.clone_from(&start);
        }
        if let Some((slot, ..)) = changes {
            let old = self.read(Loc::Local(slot));
            values.push(self.scalar(old, r));
        }
        let v = self.b.ins().select(truth, values[0], values[1]);
        self.facts[v] = self.facts[values[0]].or(self.facts[values[1]]);
        if let Some((slot, ..)) = changes {
            self.set_slot(slot, Self::of_scalar(r, v));
        }
        let Some(other) = other else {
            return Some(if changes.is_some() { Val::Tag(UNIT) } else { Self::of_scalar(r, v) });
        };
        let r = if changes.is_some() { Repr::Unit } else { r };
        let join = self.join_block(r);
        let tmp = self.tmp;
        let mut known = self.facts[v];
        self.end_branch(if changes.is_some() { Val::Tag(UNIT) } else { Self::of_scalar(r, v) }, r, join, tmp);
        self.b.switch_to_block(other);
        let after = std::mem::replace(&mut self.known, before);
        let first = self.b.func.dfg.num_blocks();
        let v = self.branches(c, t, e, r);
        for i in first..self.b.func.dfg.num_blocks() {
            self.b.set_cold_block(ir::Block::from_u32(i as u32));
        }
        if let Val::Int(v) = v {
            known = known.or(self.facts[v]);
        }
        self.known.meet(&after);
        self.end_branch(v, r, join, tmp);
        let v = self.joined(r, join);
        if let Val::Int(v) = v {
            self.facts[v] = known;
        }
        Some(v)
    }

    /// How much work this number is, if it is little and nothing can go wrong except that it
    /// overflows. The nodes in `seen` are worked out already.
    fn effort(&self, n: &Node, seen: &[&Node]) -> Option<usize> {
        if seen.iter().any(|x| same(x, n)) {
            return Some(0);
        }
        match &n.kind {
            Kind::Int(_) | Kind::Bool(_) => Some(0),
            Kind::Load(Loc::Local(i)) => matches!(self.slots[*i], Slot::Var(..)).then_some(0),
            Kind::Field(x, _) => match x.kind {
                Kind::Load(Loc::Local(i)) => matches!(self.slots[i], Slot::Flat(..)).then_some(0),
                _ => None,
            },
            Kind::Binary(op, a, b) if self.f.repr(a.ty) == Repr::Int && self.f.repr(b.ty) == Repr::Int => {
                let by = if let Kind::Int(i) = b.kind { i } else { 0 };
                let own = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => 1,
                    BinOp::Shl | BinOp::Shr if (1..64).contains(&by) => 1,
                    BinOp::Div | BinOp::Rem if by > 0 && by.count_ones() == 1 => 1,
                    op if op.is_comparison() => 1,
                    _ => return None,
                };
                Some(own + self.effort(a, seen)? + self.effort(b, seen)?)
            }
            _ => None,
        }
    }

    /// Whether nothing in here overflows, for a node that has an `effort`.
    fn fits(&self, n: &Node, known: &State, seen: &[&Node]) -> bool {
        match &n.kind {
            _ if seen.iter().any(|x| same(x, n)) => true,
            Kind::Binary(op, a, b) => {
                let fine = !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul)
                    || Known::result(*op, known.about(a), known.about(b)).1;
                fine && self.fits(a, known, seen) && self.fits(b, known, seen)
            }
            _ => true,
        }
    }

    /// The rounds of a loop over a range that isn't empty.
    fn rounds(&mut self, r: &Range, body: &'p Node, exit: ir::Block) {
        let before = self.known.clone();
        let i = self.b.declare_var(I64);
        self.b.def_var(i, r.low);
        let owned = self.own_first(body);
        let (inside, next) = (self.b.create_block(), self.b.create_block());
        self.jump(inside, &[]);
        self.heat(LOOP);
        self.b.switch_to_block(inside);
        let x = self.b.use_var(i);
        self.facts[x] = r.known;
        self.set_slot(r.slot, Val::Int(x));
        self.body(body, next, exit);
        self.known = before;
        self.owned.truncate(owned);
        self.b.switch_to_block(next);
        // Testing before the last step means that `i` can't overflow.
        let x = self.b.use_var(i);
        let after = self.b.ins().iadd_imm_s(x, 1);
        self.b.def_var(i, after);
        let c = if r.inclusive { x } else { after };
        let c = self.b.ins().icmp(IntCC::SignedLessThan, c, r.high);
        self.branch(c, inside, exit);
        self.heat(-LOOP);
    }

    /// Goes on when this isn't so, and to another block when it is.
    fn unless(&mut self, c: V, other: ir::Block) {
        let next = self.b.create_block();
        self.branch(c, other, next);
        self.b.switch_to_block(next);
    }

    /// Tests everything in the plan for the first round and the last, and goes to `normal` when
    /// something isn't right.
    fn prove(&mut self, r: &Range, plan: &Plan<'p>, normal: ir::Block) -> Proof<'p> {
        let last = if r.inclusive { r.high } else { self.b.ins().iadd_imm_s(r.high, -1) };
        self.facts[last] = Known::between(r.known.low, r.known.high);
        // For fewer rounds the tests take longer than they save.
        let more = self.b.ins().isub(last, r.low);
        let few = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, more, 3);
        self.unless(few, normal);
        let mut proof = Proof::default();
        let mut done = vec![];
        // First everything that changes gets rows of its own, because that can move them.
        let mut places = vec![];
        for row in &plan.rows {
            let i = self.at(r, plan, row.index, r.low, normal, &mut done);
            mark(row.index, &mut proof.fits);
            let offset = (row.slot as i64 * SIZE) as i32;
            let mut list = self.load(self.base, offset + PAYLOAD);
            let len = self.load(list, self.layout.len);
            let c = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, i, len);
            self.unless(c, normal);
            if row.changes {
                list = self.own(self.base, offset);
                let data = self.load(list, self.layout.data);
                let at = self.item_at(data, i, None);
                self.own(at, 0);
            }
            places.push(i);
        }
        for (row, i) in plan.rows.iter().zip(places) {
            let list = self.load(self.base, (row.slot as i64 * SIZE) as i32 + PAYLOAD);
            let data = self.load(list, self.layout.data);
            let at = self.item_at(data, i, None);
            let items = self.load(at, PAYLOAD);
            let (data, len) = (self.load(items, self.layout.data), self.load(items, self.layout.len));
            proof.rows.push((row.slot, row.index, data, len));
        }
        for n in &plan.fits {
            for x in [r.low, last] {
                self.at(r, plan, n, x, normal, &mut done);
            }
            mark(n, &mut proof.fits);
        }
        for (list, n, user) in &plan.inside {
            let len = match list {
                List::Variable(slot) => self.held(*slot).expect("the plan asked").2,
                List::Row(i) => proof.rows[*i].3,
            };
            let ends = [r.low, last].map(|x| self.at(r, plan, n, x, normal, &mut done));
            for (k, i) in ends.iter().enumerate() {
                if k == 0 || ends[0] != *i {
                    let c = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, *i, len);
                    self.unless(c, normal);
                }
            }
            mark(n, &mut proof.fits);
            proof.inside.insert(*user);
        }
        proof
    }

    /// What this node is in the round where the loop's variable is `x`.
    fn at(&mut self, r: &Range, plan: &Plan<'p>, n: &'p Node, x: V, normal: ir::Block, done: &mut Vec<(&'p Node, V, V)>) -> V {
        if let Some((_, _, v)) = done.iter().find(|(m, y, _)| *y == x && same(m, n)) {
            return *v;
        }
        let v = match &n.kind {
            Kind::Load(Loc::Local(i)) if *i == r.slot => x,
            Kind::Load(Loc::Local(i)) => match plan.lets.iter().find(|(slot, _)| slot == i) {
                Some((_, n)) => self.at(r, plan, n, x, normal, done),
                None => {
                    let v = self.read(Loc::Local(*i));
                    self.scalar(v, Repr::Int)
                }
            },
            Kind::Binary(op, a, b) => {
                let (a, b) = (self.at(r, plan, a, x, normal, done), self.at(r, plan, b, x, normal, done));
                let (known, fits) = Known::result(*op, self.facts[a], self.facts[b]);
                let v = match op {
                    BinOp::Add if fits => self.b.ins().iadd(a, b),
                    BinOp::Sub if fits => self.b.ins().isub(a, b),
                    BinOp::Mul if fits => self.b.ins().imul(a, b),
                    _ => {
                        let (v, too_large) = match op {
                            BinOp::Add => self.b.ins().sadd_overflow(a, b),
                            BinOp::Sub => self.b.ins().ssub_overflow(a, b),
                            _ => self.b.ins().smul_overflow(a, b),
                        };
                        self.unless(too_large, normal);
                        v
                    }
                };
                self.facts[v] = known;
                v
            }
            _ => {
                let v = self.eval(n);
                self.scalar(v, Repr::Int)
            }
        };
        done.push((n, x, v));
        v
    }

    fn some(&mut self, pair: (V, V)) -> (V, V) {
        let inner = self.rt(rt::some as *const u8, &[], Some(I64)).expect("returns an address");
        self.put(inner, 0, pair);
        (self.int(SOME), self.address(inner, -self.layout.inner))
    }

    /// A struct or a variant. The parts come with their positions, in the order to evaluate them.
    fn make(&mut self, head: i64, len: usize, parts: impl Iterator<Item = (usize, &'p Node)>) -> Val {
        let tmp = self.tmp;
        let mut values = Vec::with_capacity(len);
        for (i, x) in parts {
            let mut v = self.eval(x);
            if let Val::Borrow(..) = v {
                v = Val::Temp(self.to_temp(v));
            }
            values.push((i, v));
        }
        let n = self.int(len as i64);
        let whole = self.rt(rt::fields as *const u8, &[n], Some(I64)).expect("returns an address");
        for (i, v) in values {
            let pair = self.take(v);
            self.put(whole, field_offset(i), pair);
        }
        self.set_tmp(tmp + 1);
        let head = self.int(head);
        self.put(self.base, self.offset(tmp), (head, whole));
        Val::Temp(tmp)
    }

    /// Prepares the list in a temporary for a loop over its items.
    fn get_items(&mut self, t: usize, kind: Option<Tight>, open: bool) {
        if open {
            let list = self.temp_address(t);
            self.rt(rt::unpack as *const u8, &[list], None);
        } else if let Some(kind) = kind {
            let offset = self.offset(t);
            self.trust(self.base, offset, kind);
        }
    }

    /// Goes over lists of the same length at once. They are temporaries from `first` on, one for
    /// each slot. Nothing can change them, because changing a shared list copies it.
    fn for_list(&mut self, first: usize, index: Option<usize>, slots: &[usize], kind: Option<Tight>, body: &'p Node) {
        let mut data = Vec::new();
        let mut len = self.vm;
        for k in 0..slots.len() {
            let list = self.load(self.base, self.offset(first + k) + PAYLOAD);
            len = self.load(list, self.layout.len);
            data.push(self.load(list, self.layout.data));
        }
        let held = self.hold(slots, &[body]);
        let begin: Vec<(usize, Known)> =
            index.map(|i| (i, LENGTH)).into_iter().chain(slots.iter().map(|i| (*i, ANY))).collect();
        let after = self.known.every_round(self.f, None, body, &begin);
        let i = self.b.declare_var(I64);
        let zero = self.int(0);
        self.b.def_var(i, zero);
        let (inside, next, exit) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        self.branch(len, inside, exit);
        self.heat(LOOP);
        self.b.switch_to_block(inside);
        let x = self.b.use_var(i);
        if let Some(index) = index {
            self.facts[x] = LENGTH;
            self.set_slot(index, Val::Int(x));
        }
        for (slot, data) in slots.iter().zip(data) {
            let item = match kind {
                Some(t) => {
                    let at = self.tight_at(data, x, t);
                    self.load_tight(at, t)
                }
                None => {
                    let offset = self.b.ins().ishl_imm_u(x, 4);
                    Val::Borrow(self.b.ins().iadd(data, offset), 0)
                }
            };
            self.set_slot(*slot, item);
        }
        self.body(body, next, exit);
        self.known = after;
        self.held.truncate(held);
        self.b.switch_to_block(next);
        let x = self.b.use_var(i);
        let x = self.b.ins().iadd_imm_s(x, 1);
        self.b.def_var(i, x);
        let c = self.b.ins().icmp(IntCC::UnsignedLessThan, x, len);
        self.branch(c, inside, exit);
        self.heat(-LOOP);
        self.b.switch_to_block(exit);
    }

    /// The function when it is known here, with its captures. Then it can be called directly: it
    /// was made in this place, so it has the services that are available now.
    fn known(&self, f: &'p Node) -> Option<(&'p Func, &'p [(Loc, usize)])> {
        match &f.kind {
            Kind::Lambda(f, captures) => Some((f, captures)),
            Kind::FnValue(id) => Some((&self.p.fns[*id], &[])),
            _ => None,
        }
    }

    /// The function of a `map`, `filter` or `fold` that can do its work together with the ones
    /// before it: nobody can tell, because the functions only calculate. The work is the same too,
    /// just in another order.
    fn stage(&self, n: &'p Node) -> Option<(Stage<'p>, &'p Node)> {
        let Kind::Method(m, x, args) = &n.kind else { return None };
        match (m, args.as_slice()) {
            (Method::ListMap | Method::ListFilter, _) => {}
            (Method::ListFold, [first, _]) if plain(first) => {}
            _ => return None,
        }
        let given = args.last()?;
        let (f, captures) = self.known(given)?;
        self.size_here(f)?;
        let local = captures.iter().all(|(loc, _)| matches!(loc, Loc::Local(_)));
        local.then_some((Stage { n, given, f, captures, is_map: *m == Method::ListMap }, x))
    }

    /// The list that this node starts from, and the steps before its own.
    fn stages(&self, n: &'p Node, x: &'p Node) -> (&'p Node, Vec<Stage<'p>>) {
        let (mut x, mut stages) = (x, vec![]);
        if self.stage(n).is_some() {
            while let Some((stage, before)) = self.stage(x).filter(|_| stages.len() < 8) {
                stages.insert(0, stage);
                x = before;
            }
        }
        (x, stages)
    }

    /// The ends of a `range`, whose list nobody needs when a loop goes over the numbers.
    fn numbers(&self, n: &'p Node) -> Option<(&'p Func, &'p [Node])> {
        let Kind::CallFn(id, ends) = &n.kind else { return None };
        let f: &'p Func = &self.p.fns[*id];
        (f.name == "range" && f.body.span.src == PRELUDE).then_some((f, ends))
    }

    /// How many numbers there are from the first up to the second. There is no memory for a list of
    /// `MOST_ITEMS`, and a loop over them takes years, so more don't have to be counted.
    fn count(&mut self, from: V, to: V) -> V {
        let (a, b) = (self.facts[from], self.facts[to]);
        // As a number without a sign this is right even if it is too large for an int.
        let mut len = self.b.ins().isub(to, from);
        let (known, fits) = Known::result(BinOp::Sub, b, a);
        if !fits || known.high > MOST_ITEMS {
            let most = self.int(MOST_ITEMS);
            len = self.b.ins().umin(len, most);
        }
        let none = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, to, from);
        let zero = self.int(0);
        self.b.ins().select(none, zero, len)
    }

    /// Does the steps one after the other to find the first error, after one of them failed.
    fn repeat(&mut self, n: &'p Node, stages: &[Stage<'p>], list: usize) {
        self.set_tmp(list + 1);
        let steps = stages.iter().map(|s| (s.n, std::slice::from_ref(s.given)));
        let Kind::Method(_, _, args) = &n.kind else { unreachable!("it is a list function") };
        for (n, args) in steps.chain([(n, args.as_slice())]) {
            for x in args {
                let v = self.eval(x);
                self.to_temp(v);
            }
            self.op(n, list, args.len() + 1);
        }
        self.jump(self.fail_block(), &[]);
    }

    /// `map`, `filter` and so on with a known function, as a loop. With `count`, only how many
    /// items a `filter` finds.
    fn each(&mut self, n: &'p Node, args: &'p [Node], f: &'p Func, captures: &[(Loc, usize)], count: bool) -> Val {
        let Kind::Method(m, x, _) = &n.kind else { unreachable!("it is a list function") };
        let m = *m;
        // Temporaries: the list, the result, then copies of captures and the called function's frame.
        let tmp = self.tmp;
        let (x, stages) = self.stages(n, x);
        let range = self.numbers(x).map(|(f, ends)| {
            let ends = [&ends[0], &ends[1]].map(|x| {
                let v = self.eval(x);
                self.scalar(v, Repr::Int)
            });
            self.check_depth(x, tmp);
            (f, ends)
        });
        // There is a list only when it has to be made after all.
        let v = if range.is_some() { Val::Tag(UNIT) } else { self.eval(x) };
        let list = self.to_temp(v);
        let out = tmp + 1;
        let param = |i: usize| f.repr(f.slots[i]);
        // The total of a `fold`, in registers if it fits there.
        let mut total = None;
        if m == Method::ListFold {
            let v = self.eval(&args[0]);
            if in_registers(param(0)) {
                let vars: Vec<Variable> = registers(param(0)).map(|t| self.b.declare_var(t)).collect();
                for (var, x) in vars.iter().zip(self.in_pieces(v, param(0))) {
                    self.b.def_var(*var, x);
                }
                total = Some(vars);
            } else {
                self.to_temp(v);
            }
        }
        self.set_tmp(out + 1);
        let captured: Vec<(usize, Val)> = (captures.iter())
            .map(|(loc, slot)| {
                let v = self.read(*loc);
                // The function can change the layer it is in, but keeps what it captured.
                match (loc, v) {
                    (Loc::State(_), v) => {
                        let t = self.to_temp(v);
                        (*slot, Val::Borrow(self.base, self.offset(t)))
                    }
                    _ => (*slot, v),
                }
            })
            .collect();
        let first = self.tmp;
        let steps: Vec<Vec<V>> = (stages.iter())
            .map(|s| {
                s.captures.iter().flat_map(|(loc, slot)| {
                    let v = self.read(*loc);
                    self.in_pieces(v, s.f.repr(s.f.slots[*slot]))
                }).collect()
            })
            .collect();
        let sieved = stages.iter().any(|s| !s.is_map);
        // How the items are kept that go in, and those that come out.
        let item = f.slots[(m == Method::ListFold) as usize];
        let kind = Tight::of(f.repr(item));
        let (kind_out, open_out) = match m {
            Method::ListMap => (Tight::of(f.repr(f.ret)), f.is_open(f.ret)),
            _ => (kind, f.is_open(item)),
        };
        let kind = stages.first().map_or(kind, |s| Tight::of(s.f.repr(s.f.slots[0])));
        let tag_out = self.int(kind_out.map_or(LIST, Tight::code));
        let (len, data) = match range {
            Some((_, [from, to])) => (self.count(from, to), from),
            None => {
                self.get_items(list, kind, f.is_open(item));
                let whole = self.load(self.base, self.offset(list) + PAYLOAD);
                (self.load(whole, self.layout.len), self.load(whole, self.layout.data))
            }
        };
        let to = self.temp_address(out);
        match m {
            Method::ListMap if !sieved => {
                self.rt(rt::new_list as *const u8, &[to, len, tag_out], None);
            }
            Method::ListFilter if count => {}
            Method::ListMap | Method::ListFilter => {
                let none = self.int(0);
                self.rt(rt::new_list as *const u8, &[to, none, tag_out], None);
            }
            Method::ListFind => {
                let none = self.int(NONE);
                let offset = self.offset(out);
                self.b.ins().store(FLAGS, none, self.base, offset);
            }
            _ => {}
        }
        // Where the items of a new list go. Its length is set at the end, because numbers need no cleaning up.
        let direct = kind_out.filter(|_| m == Method::ListMap && !sieved).map(|t| {
            let result = self.load(self.base, self.offset(out) + PAYLOAD);
            (t, result, self.load(result, self.layout.data))
        });
        let i = self.b.declare_var(I64);
        let found_so_far = self.b.declare_var(I64);
        let zero = self.int(0);
        self.b.def_var(i, zero);
        self.b.def_var(found_so_far, zero);
        let again = (!stages.is_empty()).then(|| self.b.create_block());
        if let Some(again) = again {
            self.b.set_cold_block(again);
            self.fails.push(again);
        }
        let (start, exit) = (self.b.create_block(), self.b.create_block());
        // What `any` and `all` give when they stop early, or when they don't.
        let answer = matches!(m, Method::ListAny | Method::ListAll).then(|| self.b.append_block_param(exit, I8));
        let stop_at = m != Method::ListAll;
        let mut end = vec![];
        if answer.is_some() {
            end.push(BlockArg::Value(self.b.ins().iconst(I8, !stop_at as i64)));
        }
        self.b.ins().brif(len, start, &[], exit, &end);
        self.b.switch_to_block(start);
        self.check_depth(n, first);
        // Several items in each round while there are enough, then the rest one by one.
        let small = (stages.iter().map(|s| s.f).chain([f]))
            .try_fold(0, |all, f| Some(all + simple(f)?)).is_some_and(|size| size <= SMALL_ROUND);
        let stores = match m {
            Method::ListMap => direct.is_some(),
            Method::ListFilter => count,
            Method::ListFold => total.is_some(),
            _ => true,
        };
        let rounds: &[i64] = if small && stores && kind.is_some() { &[4, 1] } else { &[1] };
        let inline_size = self.inline_size;
        for many in rounds {
            let inside = self.b.create_block();
            let (after, args) = if *many == 1 { (exit, end.as_slice()) } else { (self.b.create_block(), [].as_slice()) };
            let most = self.b.ins().iadd_imm_s(len, 1 - many);
            if rounds.len() > 1 {
                let at = self.b.use_var(i);
                let c = self.b.ins().icmp(IntCC::SignedLessThan, at, most);
                self.b.ins().brif(c, inside, &[], after, args);
            } else {
                self.jump(inside, &[]);
            }
            // At most three rounds are left after the others.
            let heat = if rounds.len() > 1 && *many == 1 { 0 } else { LOOP };
            self.heat(heat);
            self.b.switch_to_block(inside);
            let begin = self.b.use_var(i);
            for k in 0..*many {
                let next = self.b.create_block();
                self.inline_size = inline_size;
                let at = if k == 0 { begin } else { self.b.ins().iadd_imm_s(begin, k) };
                let item = match kind {
                    _ if let Some((_, [from, to])) = range => {
                        let x = self.b.ins().iadd(from, at);
                        let (low, high) = (self.facts[from].low, self.facts[to].high);
                        self.facts[x] = Known::between(low, high.saturating_sub(1).max(low));
                        Val::Int(x)
                    }
                    Some(t) => {
                        let at = self.tight_at(data, begin, t);
                        let at = self.b.ins().iadd_imm_s(at, k * t.size());
                        self.load_tight(at, t)
                    }
                    None => {
                        let offset = self.b.ins().ishl_imm_u(at, 4);
                        Val::Borrow(self.b.ins().iadd(data, offset), 0)
                    }
                };
                let mut item = item;
                for (s, captured) in stages.iter().zip(&steps) {
                    let mut regs = self.in_pieces(item, s.f.repr(s.f.slots[0]));
                    regs.extend(captured);
                    self.inline_size += simple(s.f).unwrap_or(0);
                    let v = self.call_inline(s.n, s.f, &regs);
                    if s.is_map {
                        item = v;
                    } else {
                        let c = self.scalar(v, Repr::Bool);
                        let go_on = self.b.create_block();
                        self.branch(c, go_on, next);
                        self.b.switch_to_block(go_on);
                    }
                }
                let mut given = Vec::new();
                if m == Method::ListFold {
                    given.push((0, match &total {
                        Some(vars) => {
                            let parts: Vec<V> = vars.iter().map(|var| self.b.use_var(*var)).collect();
                            Self::of_pieces(param(0), &parts)
                        }
                        None => Val::Temp(out),
                    }));
                }
                given.push((given.len(), item));
                given.extend(captured.iter().copied());
                let mut regs = vec![];
                for (slot, v) in given {
                    match param(slot) {
                        Repr::Unit => {}
                        Repr::Boxed => {
                            let pair = self.take(v);
                            self.put(self.base, self.offset(first + slot), pair);
                            self.max_tmp = self.max_tmp.max(first + slot + 1);
                        }
                        r => regs.extend(self.in_pieces(v, r)),
                    }
                }
                self.set_tmp(first);
                let v = if self.fits_here(f) { self.call_inline(n, f, &regs) } else { self.enter(n, f, first, &regs) };
                match m {
                    Method::ListMap if direct.is_some() => {
                        let (t, _, to) = direct.expect("just checked");
                        let parts = self.in_pieces(v, t.repr());
                        let to = self.tight_at(to, begin, t);
                        let to = self.b.ins().iadd_imm_s(to, k * t.size());
                        self.store_tight(to, t, &parts);
                        self.jump(next, &[]);
                    }
                    Method::ListMap if sieved => {
                        match kind_out {
                            Some(t) => {
                                let parts = self.in_pieces(v, t.repr());
                                self.append_tight(self.base, self.offset(out), t, &parts);
                            }
                            None => self.append(self.base, self.offset(out), v),
                        }
                        self.jump(next, &[]);
                    }
                    Method::ListMap => {
                        // There is room for all of them.
                        let result = self.load(self.base, self.offset(out) + PAYLOAD);
                        let to = self.load(result, self.layout.data);
                        let pair = self.take(v);
                        let offset = self.b.ins().ishl_imm_u(at, 4);
                        let to = self.b.ins().iadd(to, offset);
                        self.put(to, 0, pair);
                        let len = self.b.ins().iadd_imm_s(at, 1);
                        self.b.ins().store(FLAGS, len, result, self.layout.len);
                        self.jump(next, &[]);
                    }
                    Method::ListFold => {
                        match &total {
                            Some(vars) => {
                                for (var, x) in vars.iter().zip(self.in_pieces(v, param(0))) {
                                    self.b.def_var(*var, x);
                                }
                            }
                            None => {
                                let pair = self.take(v);
                                self.put(self.base, self.offset(out), pair);
                            }
                        }
                        self.jump(next, &[]);
                    }
                    // Without a jump, because the processor can't guess what the items are.
                    Method::ListFilter if count => {
                        let c = self.scalar(v, Repr::Bool);
                        let c = self.b.ins().uextend(I64, c);
                        let found = self.b.use_var(found_so_far);
                        let found = self.b.ins().iadd(found, c);
                        self.b.def_var(found_so_far, found);
                        self.jump(next, &[]);
                    }
                    _ => {
                        let c = self.scalar(v, Repr::Bool);
                        let found = self.b.create_block();
                        if stop_at {
                            self.branch(c, found, next);
                        } else {
                            self.branch(c, next, found);
                        }
                        self.b.switch_to_block(found);
                        match m {
                            Method::ListFilter => {
                                match (kind_out, item) {
                                    (Some(t), v) => {
                                        let parts = self.in_pieces(v, t.repr());
                                        self.append_tight(self.base, self.offset(out), t, &parts);
                                    }
                                    (None, v) if open_out => {
                                        let t = self.to_temp(v);
                                        self.push_open(self.base, self.offset(out), t);
                                        self.tmp = t;
                                    }
                                    (None, v) => self.append(self.base, self.offset(out), v),
                                }
                                self.jump(next, &[]);
                            }
                            m => {
                                if m == Method::ListFind {
                                    let pair = self.take(item);
                                    let pair = self.some(pair);
                                    self.put(self.base, self.offset(out), pair);
                                }
                                if answer.is_some() {
                                    let answer = self.b.ins().iconst(I8, stop_at as i64);
                                    self.jump(exit, &[answer]);
                                } else {
                                    self.jump(exit, &[]);
                                }
                            }
                        }
                    }
                }
                self.tmp = first;
                self.b.switch_to_block(next);
            }
            let at = self.b.ins().iadd_imm_s(begin, *many);
            self.b.def_var(i, at);
            let c = self.b.ins().icmp(IntCC::SignedLessThan, at, most);
            self.b.ins().brif(c, inside, &[], after, args);
            self.heat(-heat);
            if *many > 1 {
                self.b.switch_to_block(after);
            }
        }
        if let Some(again) = again {
            self.fails.pop();
            self.b.switch_to_block(again);
            self.drop_at(self.base, self.offset(out));
            if let Some((f, ends)) = range {
                let v = self.enter(x, f, first, &ends);
                let pair = self.take(v);
                self.put(self.base, self.offset(list), pair);
            }
            self.repeat(n, &stages, list);
            self.tmp = first;
        }

        self.b.switch_to_block(exit);
        if let Some((_, result, _)) = direct {
            self.b.ins().store(FLAGS, len, result, self.layout.len);
        }
        for t in out + 1..first {
            self.drop_at(self.base, self.offset(t));
        }
        let result = match (m, total) {
            (Method::ListAny | Method::ListAll, _) => Val::Bool(answer.expect("it has one")),
            (Method::ListFilter, _) if count => Val::Int(self.b.use_var(found_so_far)),
            (_, Some(vars)) => {
                let parts: Vec<V> = vars.iter().map(|var| self.b.use_var(*var)).collect();
                Self::of_pieces(param(0), &parts)
            }
            _ => Val::Temp(out),
        };
        if open_out && m == Method::ListMap {
            let list = self.temp_address(out);
            self.rt(rt::pack as *const u8, &[list], None);
        }
        let Val::Temp(_) = result else {
            self.free(Val::Temp(list));
            return result;
        };
        let pair = self.take(result);
        self.free(Val::Temp(list));
        self.put(self.base, self.offset(tmp), pair);
        self.set_tmp(tmp + 1);
        Val::Temp(tmp)
    }

    fn method(&mut self, n: &'p Node, m: Method, x: &'p Node, args: &'p [Node]) -> Val {
        if let Method::ListMap | Method::ListFilter | Method::ListFold | Method::ListAny | Method::ListAll | Method::ListFind = m {
            if let Some((f, captures)) = args.last().and_then(|f| self.known(f)) {
                return self.each(n, args, f, captures, false);
            }
        }
        if let (Method::ListLen, Kind::Method(Method::ListFilter, _, args)) = (m, &x.kind) {
            // Nobody needs the list.
            if let Some((f, captures)) = self.known(&args[0]) {
                return self.each(x, args, f, captures, true);
            }
        }
        match m {
            Method::ListLen => {
                if let Some((_, _, len)) = self.held_by(x) {
                    self.facts[len] = self.known.length_of(x);
                    return Val::Int(len);
                }
                let v = self.eval(x);
                let (at, offset) = self.place_of(v);
                let list = self.load(at, offset + PAYLOAD);
                let len = self.load(list, self.layout.len);
                self.free(v);
                self.facts[len] = self.known.length_of(x);
                Val::Int(len)
            }
            Method::StrLen | Method::MapLen => {
                let v = self.eval(x);
                let (at, offset) = self.place_of(v);
                let f = if m == Method::StrLen { rt::str_len as *const u8 } else { rt::map_len as *const u8 };
                let at = self.address(at, offset);
                let len = self.rt(f, &[at], Some(I64)).expect("returns a number");
                self.free(v);
                self.facts[len] = LENGTH;
                Val::Int(len)
            }
            Method::MapHas => {
                let tmp = self.tmp;
                let (map, key) = self.both(x, &args[0]);
                let place = self.place_of(map);
                let (no, end) = (self.b.create_block(), self.b.create_block());
                let c = self.b.append_block_param(end, I8);
                self.find(place, (x, &args[0]), key, no);
                let yes = self.b.ins().iconst(I8, 1);
                self.jump(end, &[yes]);
                self.b.switch_to_block(no);
                let zero = self.b.ins().iconst(I8, 0);
                self.jump(end, &[zero]);
                self.b.switch_to_block(end);
                for t in tmp..self.tmp {
                    self.drop_at(self.base, self.offset(t));
                }
                self.tmp = tmp;
                Val::Bool(c)
            }
            Method::OptIsSome | Method::OptIsNone => {
                let tmp = self.tmp;
                let v = self.eval(x);
                let (at, offset) = self.place_of(v);
                let c = self.has_tag(at, offset, if m == Method::OptIsSome { SOME } else { NONE });
                self.free(v);
                self.tmp = tmp;
                Val::Bool(c)
            }
            Method::IntToFloat => {
                let v = self.eval(x);
                let v = self.scalar(v, Repr::Int);
                Val::Float(self.b.ins().fcvt_from_sint(F64, v))
            }
            Method::IntWrapAdd | Method::IntWrapSub | Method::IntWrapMul => {
                let a = self.eval(x);
                let a = self.scalar(a, Repr::Int);
                let b = self.eval(&args[0]);
                let b = self.scalar(b, Repr::Int);
                Val::Int(match m {
                    Method::IntWrapAdd => self.b.ins().iadd(a, b),
                    Method::IntWrapSub => self.b.ins().isub(a, b),
                    _ => self.b.ins().imul(a, b),
                })
            }
            Method::IntCountOnes => {
                let v = self.eval(x);
                let v = self.scalar(v, Repr::Int);
                Val::Int(self.b.ins().popcnt(v))
            }
            Method::FloatSqrt | Method::FloatAbs => {
                let v = self.eval(x);
                let v = self.scalar(v, Repr::Float);
                Val::Float(if m == Method::FloatSqrt { self.b.ins().sqrt(v) } else { self.b.ins().fabs(v) })
            }
            Method::FloatMath(_) | Method::FloatPow | Method::FloatAtan2 => {
                let f = match m {
                    Method::FloatMath(f) => f.function() as *const u8,
                    Method::FloatPow => rt::pow as *const u8,
                    _ => rt::atan2 as *const u8,
                };
                let mut parts = vec![];
                for x in std::iter::once(x).chain(args) {
                    let v = self.eval(x);
                    parts.push(self.scalar(v, Repr::Float));
                }
                Val::Float(self.rt(f, &parts, Some(F64)).expect("gives a float"))
            }
            _ => self.op_with(n, std::iter::once(x).chain(args)),
        }
    }

    fn assert(&mut self, n: &'p Node, c: &'p Node) {
        let tmp = self.tmp;
        if let Kind::Binary(op, l, r) = &c.kind {
            if op.is_comparison() {
                let (mut a, mut b) = self.both(l, r);
                let c = self.compare(op, &mut a, &mut b);
                let (ok, bad) = (self.b.create_block(), self.b.create_block());
                self.b.set_cold_block(bad);
                self.branch(c, ok, bad);
                let used = self.tmp;
                self.b.switch_to_block(bad);
                let x = self.place_of(a);
                let y = self.place_of(b);
                let args =
                    [self.vm, self.pin(n), self.pin(op), self.address(x.0, x.1), self.address(y.0, y.1)];
                self.rt(rt::assert_compare as *const u8, &args, None);
                self.jump(self.fail_block(), &[]);
                self.tmp = used;
                self.b.switch_to_block(ok);
                self.free_both(a, b, tmp);
                return;
            }
        }
        let (ok, bad) = (self.b.create_block(), self.b.create_block());
        self.cond(c, ok, bad);
        self.b.switch_to_block(bad);
        let one = self.b.ins().iconst(I8, 1);
        self.fail_if(one, n, Failure::Assert, None, None);
        self.jump(ok, &[]);
        self.b.switch_to_block(ok);
    }
}
