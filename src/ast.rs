//! The syntax tree the parser builds.

use crate::diag::Span;

#[derive(Debug, Clone)]
pub struct Name {
    pub text: String,
    pub span: Span,
    /// Set on declarations that only their own file can use.
    pub private: bool,
}

#[derive(Debug, Clone)]
pub struct TypeExpr {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeKind {
    /// A name with any type arguments, like `Stack<int>`.
    Name(String, Vec<TypeExpr>),
    Map(Box<TypeExpr>, Box<TypeExpr>),
    Fn(Vec<TypeExpr>, Option<Box<TypeExpr>>),
    List(Box<TypeExpr>),
    Opt(Box<TypeExpr>),
    Unit,
    // These three are only for services from a library.
    /// `[u8; 32]`
    Array(Box<TypeExpr>, usize),
    /// `ref Point`, which C reads through its address.
    Ref(Box<TypeExpr>),
    /// `mut Point`, which C changes.
    Mut(Box<TypeExpr>),
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: Name,
    pub ty: TypeExpr,
}

#[derive(Debug, Clone)]
pub struct FnSigAst {
    pub name: Name,
    pub tparams: Vec<Name>,
    /// The limit of each type parameter, like `Ord` in `<T: Ord>`.
    pub limits: Vec<Option<Name>>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub needs: Vec<Name>,
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub sig: FnSigAst,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct LayerDecl {
    pub name: Name,
    pub params: Vec<Param>,
    pub service: Name,
    pub needs: Vec<Name>,
    pub state: Vec<LetStmt>,
    pub methods: Vec<FnDecl>,
}

#[derive(Debug, Clone)]
pub enum Item {
    Fn(FnDecl),
    /// `in_c` is set for one inside a service from a library, whose fields have types of C.
    Struct { name: Name, tparams: Vec<Name>, fields: Vec<Param>, in_c: bool },
    Enum { name: Name, tparams: Vec<Name>, variants: Vec<(Name, Vec<TypeExpr>)> },
    Service { name: Name, methods: Vec<FnSigAst>, library: Option<Library> },
    Layer(LayerDecl),
    /// Replaced by the file's items before checking.
    Import { path: String, span: Span },
    /// With parameters, the test runs many times with made-up values.
    Test { name: String, span: Span, params: Vec<Param>, body: Block },
}

/// Where the functions of a service come from, as in `service Kernel from "kernel32"`.
#[derive(Debug, Clone)]
pub struct Library {
    pub name: String,
    pub span: Span,
    /// What each function is called there, when that is written.
    pub names: Vec<Option<(String, Span)>>,
}

impl Item {
    pub fn name_mut(&mut self) -> Option<&mut Name> {
        match self {
            Item::Fn(f) => Some(&mut f.sig.name),
            Item::Layer(l) => Some(&mut l.name),
            Item::Struct { name, .. } | Item::Enum { name, .. } | Item::Service { name, .. } => Some(name),
            Item::Import { .. } | Item::Test { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// The last statement ended with `;`, so the block has no value.
    pub closed: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct LetStmt {
    pub name: Name,
    pub mutable: bool,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let(LetStmt),
    /// `op` is set for `+=` and friends.
    Assign { target: Expr, op: Option<BinOp>, value: Expr, span: Span },
    While { cond: Expr, body: Block },
    /// `second` is set in `for key, value in map` and `for index, item in list`.
    For { var: Name, second: Option<Name>, iter: Iter, body: Block },
    Assert { cond: Expr, span: Span },
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum Iter {
    Range { low: Expr, high: Expr, inclusive: bool },
    List(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    /// Keeps the sign.
    Shr,
    /// Fills up with zeros.
    ShrZero,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Coalesce,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
            BinOp::ShrZero => ">>>",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
            BinOp::Coalesce => "??",
        }
    }
    /// Works on the bits of whole numbers.
    pub fn is_bits(self) -> bool {
        use BinOp::*;
        matches!(self, BitAnd | BitOr | BitXor | Shl | Shr | ShrZero)
    }

    pub fn is_comparison(self) -> bool {
        matches!(self, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
    }
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StrPiece {
    Lit(String),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Vec<StrPiece>),
    Unit,
    None,
    Name(String),
    /// `.Circle`, whose enum comes from the context.
    DotVariant(Name),
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Lambda(Vec<(Name, Option<TypeExpr>)>, Box<Expr>),
    /// The last part is the value after `..`, which gives the other fields.
    StructLit(Name, Vec<(Name, Expr)>, Option<Box<Expr>>),
    Field(Box<Expr>, Name),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    /// `mut x` as an argument, for a function of C that changes it.
    Mut(Box<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Try(Box<Expr>),
    If(Box<Expr>, Block, Option<Box<Expr>>),
    Match(Box<Expr>, Vec<(Pattern, Expr)>),
    Block(Block),
    Provide(Vec<(Name, Vec<Expr>)>, Block),
    Return(Option<Box<Expr>>),
    Break,
    Continue,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum PatternKind {
    Wild,
    Bind(String),
    Int(i64),
    Str(String),
    Bool(bool),
    None,
    Some(Box<Pattern>),
    /// `Shape.Circle(r)` or `.Circle(r)`.
    Variant(Option<Name>, Name, Vec<Pattern>),
}
