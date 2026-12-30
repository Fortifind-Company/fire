//! The checked program that `jit.rs` compiles. Names are resolved to numbers here.

use crate::ast::BinOp;
use crate::diag::Span;
use crate::gen::Gen;
use crate::json::Shape;
use std::cell::{Cell, OnceCell};
use std::rc::Rc;

/// Which type a value has, as an index into `Func::types`. 0 is `Unit`.
pub type TypeId = u32;

/// How the machine code holds a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repr {
    Int,
    Float,
    Bool,
    Unit,
    /// A `Value` in memory. Also used when the type is a type parameter.
    Boxed,
}

pub struct Node {
    pub kind: Kind,
    pub span: Span,
    pub ty: TypeId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loc {
    /// A slot in the current function's frame.
    Local(usize),
    /// A variable of the current layer.
    State(usize),
}

pub enum Step {
    Field(usize),
    Index(Node),
    /// Into a map.
    Key(Node),
}

/// Something that can be assigned to, like `a.b[i]`.
pub struct Place {
    pub root: Loc,
    pub steps: Vec<Step>,
    pub span: Span,
    pub ty: TypeId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Builtin {
    Print,
    Panic,
    Str,
    ParseInt,
    ParseFloat,
    ToJson,
    UrlEncode,
    UrlDecode,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    StrLen,
    StrTrim,
    StrUpper,
    StrLower,
    StrContains,
    StrStartsWith,
    StrEndsWith,
    StrSplit,
    StrReplace,
    StrChars,
    StrSlice,
    StrFind,
    StrRepeat,
    StrLines,
    ListLen,
    ListContains,
    ListJoin,
    ListReverse,
    ListSort,
    ListSlice,
    ListMin,
    ListMax,
    IntToFloat,
    IntAbs,
    FloatToInt,
    FloatSqrt,
    FloatFloor,
    FloatRound,
    FloatAbs,
    OptIsSome,
    OptIsNone,
    MapLen,
    MapHas,
    MapGet,
    MapKeys,
    MapValues,
    // These call a function value.
    ListMap,
    ListFilter,
    ListFold,
    ListAny,
    ListAll,
    ListFind,
    ListSortBy,
    OptMap,
}

pub enum Kind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Rc<String>),
    Unit,
    None,
    Some(Box<Node>),
    Load(Loc),
    List(Vec<Node>),
    Map(Vec<(Node, Node)>),
    /// A function value. Each capture is copied from a place into a slot of the new function.
    Lambda(Rc<Func>, Vec<(Loc, usize)>),
    /// A declared function used as a value.
    FnValue(usize),
    CallValue(Box<Node>, Vec<Node>),
    /// Fields in the order they were written, with their positions.
    Struct(usize, Vec<(usize, Node)>),
    Variant(usize, usize, Vec<Node>),
    Interp(Vec<Node>),
    Binary(BinOp, Box<Node>, Box<Node>),
    Not(Box<Node>),
    Neg(Box<Node>),
    Try(Box<Node>),
    If(Box<Node>, Box<Node>, Option<Box<Node>>),
    Match(Box<Node>, Vec<(Pat, Node)>),
    /// The value is the last node's when the flag is set, otherwise unit.
    Block(Vec<Node>, bool),
    CallFn(usize, Vec<Node>),
    CallService(usize, usize, Vec<Node>),
    CallBuiltin(Builtin, Vec<Node>),
    /// The type to read is known once the function around it is checked.
    FromJson(Box<Node>, Rc<OnceCell<Vec<Shape>>>),
    Method(Method, Box<Node>, Vec<Node>),
    Push(Place, Box<Node>),
    Pop(Place),
    Remove(Place, Box<Node>),
    Field(Box<Node>, usize),
    Index(Box<Node>, Box<Node>),
    /// `map[key]`
    Key(Box<Node>, Box<Node>),
    /// Layer number and arguments for each layer, then the body.
    Provide(Vec<(usize, Vec<Node>)>, Box<Node>),
    Return(Option<Box<Node>>),
    Break,
    Continue,
    Let(usize, Box<Node>),
    Assign(Place, Option<BinOp>, Box<Node>),
    While(Box<Node>, Box<Node>),
    ForRange { slot: usize, low: Box<Node>, high: Box<Node>, inclusive: bool, body: Box<Node> },
    ForList { slot: usize, index: Option<usize>, list: Box<Node>, body: Box<Node> },
    ForMap { key: usize, value: usize, map: Box<Node>, body: Box<Node> },
    Assert(Box<Node>),
}

#[derive(Debug, Clone)]
pub enum Pat {
    Wild,
    Bind(usize),
    Int(i64),
    Str(String),
    Bool(bool),
    None,
    Some(Box<Pat>),
    Variant(usize, Vec<Pat>),
}

pub struct Func {
    pub name: String,
    /// The type of each slot. Parameters come first.
    pub slots: Vec<TypeId>,
    pub params: usize,
    /// Slots filled from the function value when it is called.
    pub captured: Vec<usize>,
    pub ret: TypeId,
    pub body: Node,
    /// Known once the function around it is checked.
    pub types: Rc<OnceCell<Vec<Repr>>>,
    /// Keep every variable in memory, so the REPL can read them afterwards.
    pub in_memory: bool,
    /// The machine code, called with the VM and the frame.
    pub entry: Cell<*const u8>,
}

impl Func {
    pub fn repr(&self, t: TypeId) -> Repr {
        self.types.get().expect("set after checking")[t as usize]
    }
}

pub struct Layer {
    pub service: usize,
    /// Starting values of the layer's variables. Parameters come before them.
    pub state: Vec<Func>,
    /// In the order the service declares them.
    pub methods: Vec<Func>,
}

pub struct Test {
    pub func: Func,
    /// Names of the parameters and how to make values for them.
    pub params: Vec<(String, Gen)>,
}

#[derive(Default)]
pub struct Program {
    pub fns: Vec<Rc<Func>>,
    pub layers: Vec<Layer>,
    pub services: usize,
    pub tests: Vec<Test>,
    pub main: Option<usize>,
    /// The services that `main` needs, and where it says so.
    pub main_needs: Vec<(usize, Span)>,
    /// Names used to print values.
    pub structs: Vec<(String, Vec<String>)>,
    pub enums: Vec<(String, Vec<String>)>,
}
