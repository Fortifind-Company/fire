//! The checked program that `jit.rs` compiles. Names are resolved to numbers here.

use crate::ast::{BinOp, Item};
use crate::diag::Span;
use crate::gen::Gen;
use crate::json::Shape;
use crate::parallel::Pool;
use crate::runtime::Value;
use crate::text::Text;
use std::cell::{Cell, OnceCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Which type a value has, as an index into `Func::types`. 0 is `Unit`.
pub type TypeId = u32;

/// How the machine code holds a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repr {
    Int,
    Float,
    Bool,
    Unit,
    /// A struct with only a few numbers and bools, which needs no memory while code works on it.
    Flat(Flat),
    /// A `Value` in memory. Also used when the type is a type parameter.
    Boxed,
}

/// Which struct it is and what its fields are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flat {
    pub id: u32,
    pub len: usize,
    /// One bit for each field that is a float, and for each that is a bool.
    floats: u8,
    bools: u8,
}

impl Flat {
    pub const MOST: usize = 8;
    /// A function can return 8 numbers in registers that aren't floats, and one says if it failed.
    const MOST_WHOLE: usize = 7;

    /// None when a field isn't a number or a bool, or when there are too many.
    pub fn new(id: usize, fields: impl Iterator<Item = Repr>) -> Option<Flat> {
        let mut flat = Flat { id: id as u32, len: 0, floats: 0, bools: 0 };
        for r in fields {
            if flat.len == Flat::MOST {
                return None;
            }
            match r {
                Repr::Int => {}
                Repr::Float => flat.floats |= 1 << flat.len,
                Repr::Bool => flat.bools |= 1 << flat.len,
                Repr::Unit | Repr::Flat(_) | Repr::Boxed => return None,
            }
            flat.len += 1;
        }
        let whole = flat.len - flat.floats.count_ones() as usize;
        (flat.len > 0 && whole <= Flat::MOST_WHOLE).then_some(flat)
    }

    /// The same for a struct that exists. Its values say what its type says.
    pub fn of(v: &Value) -> Option<Flat> {
        let Value::Struct(id, fields) = v else { return None };
        if fields.len() > Flat::MOST {
            return None;
        }
        Flat::new(*id as usize, fields.iter().map(|v| match v {
            Value::Int(_) => Repr::Int,
            Value::Float(_) => Repr::Float,
            Value::Bool(_) => Repr::Bool,
            _ => Repr::Boxed,
        }))
    }

    /// Everything about it in one number, with nothing in the lowest 8 bits.
    pub fn code(self) -> i64 {
        (self.id as i64) << 32 | (self.bools as i64) << 24 | (self.floats as i64) << 16 | (self.len as i64) << 8
    }

    pub fn from_code(code: i64) -> Flat {
        let part = |at: i64| (code >> at) as u8;
        Flat { id: (code >> 32) as u32, len: part(8) as usize, floats: part(16), bools: part(24) }
    }

    pub fn field(self, i: usize) -> Repr {
        match (self.floats >> i & 1, self.bools >> i & 1) {
            (1, _) => Repr::Float,
            (_, 1) => Repr::Bool,
            _ => Repr::Int,
        }
    }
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

/// Lists whose items lie next to each other in memory, without a tag for each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Packed {
    Bytes,
    Floats,
}

pub enum Step {
    /// Its number, and the type of the struct.
    Field(usize, TypeId),
    Index(Node),
    /// The number at a place in `bytes` or `floats`. It is always the last step.
    Item(Packed, Node),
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
    ToPng,
    /// As many zeros as the argument says.
    Zeros(Packed),
    /// A struct of C with nothing in it. The argument is its number.
    CZero,
    // The library `crypto` calls these.
    Hash,
    Hmac,
    Same,
    Argon2,
    CheckArgon2,
    Seal,
    Open,
    PublicKey,
    Sign,
    Verify,
    // The library `learn` calls this.
    Product,
    // The library `patterns` calls this.
    IsLetter,
    // The library `database` calls these.
    Db(DbCall, DbTypes),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DbCall {
    /// Makes a `Sql` from a text with values in it.
    PutTogether,
    Insert,
    Update,
    // The first argument of these is the path of the database.
    Run,
    Rows,
    Begin,
    End,
}

/// The numbers of the types `Sql`, `SqlValue`, `Changes` and `Rows`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DbTypes {
    pub sql: u32,
    pub value: u32,
    pub changes: u32,
    pub rows: u32,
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
    ListRepeat,
    ListSort,
    ListSlice,
    ListMin,
    ListMax,
    IntToFloat,
    IntAbs,
    IntWrapAdd,
    IntWrapSub,
    IntWrapMul,
    IntCountOnes,
    IntToHex,
    StrToBytes,
    StrFromHex,
    StrFromBase64,
    BytesToText,
    BytesToHex,
    BytesToBase64,
    BytesFind,
    ToPacked(Packed),
    PackedToList,
    PackedSlice,
    FloatToInt,
    FloatSqrt,
    FloatFloor,
    FloatRound,
    FloatAbs,
    FloatMath(Math),
    FloatPow,
    FloatAtan2,
    OptIsSome,
    OptIsNone,
    MapLen,
    MapHas,
    MapGet,
    MapKeys,
    MapValues,
    // These call a function value. Add new ones to `calls`.
    ListMap,
    ListFilter,
    ListFold,
    ListAny,
    ListAll,
    ListFind,
    ListSortBy,
    ListParallelMap,
    OptMap,
}

impl Method {
    /// Whether this method calls a function value, which may do anything.
    pub fn calls(self) -> bool {
        use Method::*;
        matches!(self, ListMap | ListFilter | ListFold | ListAny | ListAll | ListFind | ListSortBy | ListParallelMap | OptMap)
    }
}

/// Functions from a float to a float.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Math {
    Exp,
    Ln,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Tanh,
    Ceil,
}

impl Math {
    pub const ALL: [(&'static str, Math); 10] = [
        ("exp", Math::Exp),
        ("ln", Math::Ln),
        ("sin", Math::Sin),
        ("cos", Math::Cos),
        ("tan", Math::Tan),
        ("asin", Math::Asin),
        ("acos", Math::Acos),
        ("atan", Math::Atan),
        ("tanh", Math::Tanh),
        ("ceil", Math::Ceil),
    ];

    /// For machine code to call.
    pub fn function(self) -> extern "C" fn(f64) -> f64 {
        macro_rules! f {
            ($name:ident) => {{
                extern "C" fn f(x: f64) -> f64 {
                    x.$name()
                }
                f
            }};
        }
        match self {
            Math::Exp => f!(exp),
            Math::Ln => f!(ln),
            Math::Sin => f!(sin),
            Math::Cos => f!(cos),
            Math::Tan => f!(tan),
            Math::Asin => f!(asin),
            Math::Acos => f!(acos),
            Math::Atan => f!(atan),
            Math::Tanh => f!(tanh),
            Math::Ceil => f!(ceil),
        }
    }
}

pub enum Kind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Text),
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
    /// Takes a field out of the struct in a variable that nothing else uses.
    Take(usize, usize),
    CallBuiltin(Builtin, Vec<Node>),
    /// The type to read is known once the function around it is checked. If it has type parameters
    /// in it, their shapes are in the list.
    FromJson(Box<Node>, Rc<OnceCell<Vec<Shape>>>, Vec<Node>),
    /// The number of a shape in the VM, for a function with a type parameter that is read from JSON.
    Shape(Rc<OnceCell<Vec<Shape>>>, Vec<Node>),
    Method(Method, Box<Node>, Vec<Node>),
    /// An item of `bytes` or `floats`.
    Item(Packed, Box<Node>, Box<Node>),
    PushItem(Packed, Place, Box<Node>),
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
    ForList { slot: usize, index: Option<usize>, list: Box<Node>, packed: Option<Packed>, body: Box<Node> },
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
    /// Services that a function value takes from where it was made.
    pub uses: Vec<usize>,
    /// Whether it has copied variables that hold the shape of a type.
    pub takes_shapes: bool,
    /// The place in `Program::function`, which is the same whenever the program is checked.
    pub number: Cell<usize>,
    /// Known once the function around it is checked.
    pub types: Rc<OnceCell<Vec<Kept>>>,
    /// Keep every variable in memory, so the REPL can read them afterwards.
    pub in_memory: bool,
    /// The machine code, called with the VM and the frame.
    pub entry: Cell<*const u8>,
}

impl Func {
    pub fn repr(&self, t: TypeId) -> Repr {
        self.types.get().expect("set after checking")[t as usize].repr
    }

    /// Whether this can be any type, as in `fn first<T>(xs: [T])`.
    pub fn is_open(&self, t: TypeId) -> bool {
        self.types.get().expect("set after checking")[t as usize].is_open
    }

    /// What `repr` and `is_open` say about the values of a map.
    pub fn values(&self, map: TypeId) -> (Repr, bool) {
        self.types.get().expect("set after checking")[map as usize].values
    }
}

/// How values of a type are kept.
pub struct Kept {
    pub repr: Repr,
    pub is_open: bool,
    pub values: (Repr, bool),
}

pub struct Layer {
    pub service: usize,
    /// Set when this isn't a layer of the program but the library itself.
    pub is_library: bool,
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
    /// All function values in the code.
    pub lambdas: Vec<Rc<Func>>,
    /// What the program was made from, for threads that need one of their own.
    pub items: Option<Arc<Vec<Item>>>,
    pub pool: OnceCell<Pool>,
    pub layers: Vec<Layer>,
    pub services: usize,
    pub service_names: Vec<String>,
    pub tests: Vec<Test>,
    pub main: Option<usize>,
    /// The services that `main` needs, and where it says so.
    pub main_needs: Vec<(usize, Span)>,
    /// Names used to print values.
    pub structs: Vec<(String, Vec<String>)>,
    pub enums: Vec<(String, Vec<String>)>,
    /// The libraries that some services come from, by service.
    pub libraries: BTreeMap<usize, Rc<Library>>,
    /// How C lays out structs, by struct.
    pub c_structs: Rc<BTreeMap<usize, CStruct>>,
}

/// A type as C sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum CType {
    /// How many bytes it has, and whether it has a sign.
    Int(u8, bool),
    F32,
    F64,
    Bool,
    Ptr,
    /// The address of a text with a zero at its end: UTF-8, or UTF-16 if it is wide.
    Text { wide: bool },
    /// The address of what is in `bytes` or `floats`.
    Data(Packed),
    /// The address of the items of a list.
    Items(Box<CType>),
    /// The struct itself, by its number.
    Struct(usize),
    /// So many next to each other.
    Array(Box<CType>, usize),
    /// The address of a value.
    Ref(Box<CType>),
    /// An address that can also be NULL.
    Opt(Box<CType>),
    Fn(Rc<CSig>),
    /// Only as a result.
    Unit,
}

impl CType {
    /// Whether it is an address by itself, so that it can be NULL.
    pub fn is_address(&self) -> bool {
        use CType::*;
        matches!(self, Ptr | Text { .. } | Data(_) | Items(_) | Ref(_) | Fn(_))
    }

    /// Whether machine code can pass it as it is.
    pub fn is_simple(&self) -> bool {
        use CType::*;
        matches!(self, Int(..) | F32 | F64 | Bool | Ptr)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CSig {
    pub params: Vec<CType>,
    pub ret: CType,
}

/// Where each field is.
#[derive(Clone, Debug, Default)]
pub struct CStruct {
    pub fields: Vec<(CType, usize)>,
    pub size: usize,
    pub align: usize,
}

/// A library in another language that a service comes from.
pub struct Library {
    pub service: String,
    pub name: String,
    pub span: Span,
    pub functions: Vec<CFn>,
    /// Whether the program has layers that can take its place.
    pub has_layers: bool,
    /// The layer that stands for the library itself in `provide`.
    pub layer: usize,
    /// Where the file with the service is, if it is on this computer.
    pub folder: OnceCell<Option<PathBuf>>,
}

pub struct CFn {
    /// Its name in the library.
    pub name: String,
    pub span: Span,
    pub sig: CSig,
    pub params: Vec<String>,
    /// The parameters that C changes.
    pub outs: Vec<usize>,
    /// The struct with the result and the new values of `outs`, if there are any.
    pub results: Option<usize>,
    /// Null until the first call.
    pub address: Cell<*const u8>,
    /// What passes the arguments on, after the first call that needs it.
    pub wrapper: Cell<Option<crate::foreign::Wrapper>>,
}

impl CFn {
    /// Whether machine code can call it directly.
    pub fn is_simple(&self) -> bool {
        let ret = self.sig.ret == CType::Unit || self.sig.ret.is_simple();
        ret && self.outs.is_empty() && self.sig.params.iter().all(CType::is_simple)
    }
}

impl Program {
    /// The function with this `number`.
    pub fn function(&self, number: usize) -> &Rc<Func> {
        self.fns.get(number).unwrap_or_else(|| &self.lambdas[number - self.fns.len()])
    }
}
