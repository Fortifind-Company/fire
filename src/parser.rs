//! Tokens to syntax tree. Recursive descent, stopping at the first error in each declaration.

use crate::ast::*;
use crate::diag::{habit, Diag, Res, Span};
use crate::lexer::{StrPart, Tok, Token};

const MAX_DEPTH: u32 = 200;

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    depth: u32,
    /// Off in `if x {` and similar, where `x {` must not start a struct literal.
    struct_ok: bool,
    /// Inside a service from a library, where types can also be the ones of C.
    in_c: bool,
    /// Structs that were declared inside a service.
    inner: Vec<Item>,
}

impl Parser {
    pub fn new(toks: Vec<Token>) -> Parser {
        Parser { toks, pos: 0, depth: 0, struct_ok: true, in_c: false, inner: vec![] }
    }

    // ---- token helpers ----

    fn tok(&self) -> &Token {
        &self.toks[self.pos]
    }

    fn span(&self) -> Span {
        self.tok().span
    }

    fn prev_span(&self) -> Span {
        self.toks[self.pos.saturating_sub(1)].span
    }

    fn next(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn at(&self, s: &str) -> bool {
        matches!(self.tok().tok, Tok::Sym(k) if k == s)
    }

    pub fn at_eof(&self) -> bool {
        self.tok().tok == Tok::Eof
    }

    fn eat(&mut self, s: &str) -> bool {
        let hit = self.at(s);
        if hit {
            self.next();
        }
        hit
    }

    fn unexpected<T>(&self, wanted: &str) -> Res<T> {
        let found = match &self.tok().tok {
            Tok::Int(_) | Tok::Float(_) => "a number".into(),
            Tok::Str(_) => "a string".into(),
            Tok::Ident(s) => format!("`{s}`"),
            Tok::Sym(s) => format!("`{s}`"),
            Tok::Eof => "the end".into(),
        };
        let mut d = Diag::new(self.span(), format!("expected {wanted}, found {found}"));
        d.at_eof = self.at_eof();
        d.help = self.habit(wanted).and_then(habit).map(String::from);
        Err(d)
    }

    /// Something from another language that would explain an error here.
    fn habit(&self, wanted: &str) -> Option<&str> {
        let at = |i: Option<usize>| match i.and_then(|i| self.toks.get(i)).map(|t| &t.tok) {
            Some(Tok::Sym(s)) => *s,
            Some(Tok::Ident(s)) => s.as_str(),
            Some(Tok::Int(_) | Tok::Float(_)) => "0",
            Some(Tok::Str(_)) => "\"",
            _ => "",
        };
        let text = |back: usize| at(self.pos.checked_sub(back));
        let next = at(Some(self.pos + 1));
        let is_name = matches!(self.tok().tok, Tok::Ident(_));
        let is_name_or_number = |s: &str| s.starts_with(|c: char| c.is_alphanumeric());
        let is_type = |s: &str| {
            matches!(s, "int" | "float" | "bool" | "str" | "string" | "String" | "double" | "long" | "char" | "auto" | "boolean")
        };
        // Whether the code from here back to the start of the line or of a `{` starts like this.
        let mut start = self.pos;
        while start > 0 && !self.toks[start].nl && !matches!(self.toks[start - 1].tok, Tok::Sym("{" | ";")) {
            start -= 1;
        }
        let first = text(self.pos - start);
        Some(match (text(2), text(1), text(0)) {
            (_, "HashMap" | "Map" | "BTreeMap" | "Dict", ":") if next == ":" => "{:",
            (_, _, ":") if next == ":" => "::",
            (_, _, ":") if next == "=" => ":=",
            (_, _, ":") if wanted == "`]`" => "[:",
            (_, _, ":") if wanted == "`=>`" => "case",
            (_, _, ":") if wanted == "`{`" && first == "fn" => "fn:",
            (_, _, ":") if wanted == "`{`" => "if:",
            (_, _, ":") if is_type(next) => "x:",
            (_, "\"" | "0", ":") if first != "{" && text(2) != "{" && wanted.contains(")") => "{:",
            (_, _, ":") if wanted == "`,` or `)`" => "f(a:",
            (_, _, "for") if wanted.contains(']') => "[for",
            (_, _, ";") if wanted == "`]`" => "[int; 2]",
            (_, _, ";") if wanted == "`,` or `]`" => "[0; 5]",
            (_, _, "0") if wanted == "a field or method name" => "x.0",
            (_, ".", "none") => ".none",
            (_, "f" | "F" | "r" | "b" | "u", "\"") => "f\"",
            (_, "print" | "println" | "echo" | "puts", "\"" | "0") => "println",
            (_, "vec", "!") => "Vec",
            (_, "format", "!") => "format",
            (_, _, "!") if next == "(" => "x!",
            (_, _, "=") if wanted == "`{`" => "if =",
            (_, _, "=") if first != "let" && wanted.contains("new line or `}`") => "x: int =",
            (_, _, ")" | ",") if first == "fn" && wanted == "`:`" => "fn(x)",
            (_, "==", "=") => "===",
            (_, "!=", "=") => "!==",
            (_, "for", "(") => "for (",
            (_, "let" | "mut", "(" | "[" | "{") => "(,",
            (_, _, "mut") if first == "fn" => "fn mut",
            (_, _, "fn") if wanted == "a name" => "class",
            (_, word, "[") if is_type(word) => "int[]",
            (_, word, _) if is_type(word) && is_name && wanted == "`:`" => "int x:",
            (_, word, _) if is_type(word) && is_name && wanted.contains('}') => "",
            (_, word, _) if is_type(word) && is_name => "var",
            (_, _, "const" | "var" | "val" | "static" | "final") if wanted.starts_with("`fn`") => "top let",
            (_, _, "..=" | "..") if wanted == "`=>`" => "0.. =>",
            (_, _, "is") => "is",
            (_, "if" | "while", "let") => "if let",
            (_, "+", "+") => "++",
            (_, "-", "-") => "--",
            (_, "*", "*") => "**",
            (_, _, "/") => "/*",
            (_, "{", "..") => "{ ..",
            (_, _, "..") => "0..",
            ("{", _, ":") => "{:",
            (_, "?", _) => "?:",
            (_, _, "if") => "=> if",
            (_, _, "=") if first == "fn" => "a =",
            (_, _, ",") if first == "assert" => "assert,",
            ("(", _, ",") => "(,",
            (_, word @ ("not" | "loop" | "var" | "const" | "val" | "def" | "func" | "function" | "class" | "try" | "throw" | "raise" | "await" | "async" | "elif" | "lambda" | "switch" | "case" | "default" | "pass" | "del" | "foreach" | "unless" | "until" | "do"), _) => word,
            (_, _, "let") => "top let",
            (_, before, _) if self.tok().noted && (is_name_or_number(before) || matches!(before, ")" | "]")) => "//",
            (_, _, word) => word,
        })
    }

    fn expect(&mut self, s: &str) -> Res<Span> {
        if self.at(s) {
            Ok(self.next().span)
        } else {
            self.unexpected(&format!("`{s}`"))
        }
    }

    fn name(&mut self, what: &str) -> Res<Name> {
        match self.tok().tok.clone() {
            Tok::Ident(text) => Ok(Name { text, span: self.next().span, private: false }),
            _ => self.unexpected(what),
        }
    }

    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        if self.depth >= MAX_DEPTH {
            return Err(Diag::new(self.span(), "this code is nested too deeply"));
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn with_structs<T>(&mut self, ok: bool, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let old = std::mem::replace(&mut self.struct_ok, ok);
        let r = f(self);
        self.struct_ok = old;
        r
    }

    /// Comma-separated values up to `close`. The opening bracket is already eaten.
    fn list<T>(&mut self, close: &str, mut f: impl FnMut(&mut Self) -> Res<T>) -> Res<Vec<T>> {
        let mut out = Vec::new();
        while !self.at(close) {
            out.push(f(self)?);
            if !self.eat(",") {
                break;
            }
        }
        if !self.at(close) {
            return self.unexpected(&format!("`,` or `{close}`"));
        }
        self.next();
        Ok(out)
    }

    /// Entries in braces, separated by commas or line breaks.
    fn entries<T>(&mut self, mut f: impl FnMut(&mut Self) -> Res<T>) -> Res<Vec<T>> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat("}") {
            out.push(f(self)?);
            if !self.eat(",") && !self.at("}") && !self.tok().nl {
                return self.unexpected("`,`, a new line or `}`");
            }
        }
        Ok(out)
    }

    // ---- items ----

    pub fn at_item(&self) -> bool {
        ["fn", "struct", "enum", "service", "layer", "test", "import", "private"].iter().any(|k| self.at(k))
    }

    /// Everything in a file. After an error it goes on at the next line that starts with a declaration,
    /// so that whoever repairs the file sees more than one mistake at a time.
    pub fn items(&mut self) -> Result<Vec<Item>, Vec<Diag>> {
        let (mut out, mut errs) = (Vec::new(), Vec::new());
        while !self.at_eof() {
            let start = self.pos;
            // Left over from the declaration with the mistake.
            if !errs.is_empty() && self.eat("}") {
                continue;
            }
            match self.item() {
                Ok(item) => {
                    out.append(&mut self.inner);
                    out.push(item);
                }
                Err(d) => {
                    errs.push(d);
                    let in_library = self.in_c;
                    (self.pos, self.depth, self.struct_ok, self.in_c) = (start, 0, true, false);
                    self.inner.clear();
                    // What is inside means nothing to the rest of the parser.
                    if in_library && self.skip_braces() {
                        continue;
                    }
                    self.next();
                    while !self.at_eof() && !(self.tok().edge && self.at_item()) {
                        self.next();
                    }
                }
            }
        }
        if errs.is_empty() { Ok(out) } else { Err(errs) }
    }

    /// Goes on after the next `{ ... }`, or stays here if it has no end.
    fn skip_braces(&mut self) -> bool {
        let start = self.pos;
        let mut open = 0;
        while !self.at_eof() {
            if self.at("{") {
                open += 1;
            } else if self.at("}") {
                open -= 1;
            }
            let ends = self.at("}") && open == 0;
            self.next();
            if ends {
                return true;
            }
        }
        self.pos = start;
        false
    }

    fn item(&mut self) -> Res<Item> {
        if self.at("private") {
            let span = self.next().span;
            let mut item = if self.at("private") { return self.unexpected("a declaration") } else { self.item()? };
            for i in &mut self.inner {
                i.name_mut().expect("only structs are inside").private = true;
            }
            match item.name_mut() {
                Some(n) => n.private = true,
                None => return Err(Diag::new(span, "only functions, types, services and layers can be private")),
            }
            return Ok(item);
        }
        if self.at("fn") {
            return Ok(Item::Fn(self.fn_decl()?));
        }
        if self.eat("import") {
            let span = self.span();
            return match self.next().tok {
                Tok::Str(parts) => match parts.as_slice() {
                    [StrPart::Lit(path)] => Ok(Item::Import { path: path.clone(), span }),
                    _ => Err(Diag::new(span, "an import can't contain `${ }`")),
                },
                _ => Err(Diag::new(span, "expected a file name in quotes").help("for example `import \"dates\"` for something that comes with Fire, or `import \"shapes.fire\"` for another file")),
            };
        }
        if self.at("struct") {
            return self.struct_decl();
        }
        if self.eat("enum") {
            let name = self.name("an enum name")?;
            let tparams = self.tparams()?;
            let variants = self.entries(|p| {
                let v = p.name("a variant name")?;
                let tys = if p.eat("(") { p.list(")", Self::ty)? } else { vec![] };
                Ok((v, tys))
            })?;
            if variants.is_empty() {
                return Err(Diag::new(name.span, "an enum needs at least one variant"));
            }
            return Ok(Item::Enum { name, tparams, variants });
        }
        if self.eat("service") {
            let name = self.name("a service name")?;
            if self.at_word("from") {
                return self.library(name);
            }
            self.expect("{")?;
            let mut methods = Vec::new();
            while !self.eat("}") {
                methods.push(self.fn_sig()?);
                let _ = self.eat(",") || self.eat(";");
            }
            return Ok(Item::Service { name, methods, library: None });
        }
        if self.eat("layer") {
            return self.layer();
        }
        if self.eat("test") {
            let span = self.span();
            let name = match self.next().tok {
                Tok::Str(parts) => match parts.as_slice() {
                    [StrPart::Lit(s)] => s.clone(),
                    _ => return Err(Diag::new(span, "a test name can't contain `${ }`")),
                },
                _ => return Err(Diag::new(span, "expected a test name in quotes")),
            };
            let params = if self.eat("(") { self.list(")", Self::param)? } else { vec![] };
            return Ok(Item::Test { name, span, params, body: self.block()? });
        }
        self.unexpected("`fn`, `struct`, `enum`, `service`, `layer`, `test` or `import`")
    }

    /// Whether a word is next that is only special in some places.
    fn at_word(&self, s: &str) -> bool {
        matches!(&self.tok().tok, Tok::Ident(w) if w == s)
    }

    fn struct_decl(&mut self) -> Res<Item> {
        self.expect("struct")?;
        let name = self.name("a struct name")?;
        let tparams = self.tparams()?;
        Ok(Item::Struct { name, tparams, fields: self.entries(Self::param)?, in_c: self.in_c })
    }

    /// The rest of `service Kernel from "kernel32" { ... }`.
    fn library(&mut self, name: Name) -> Res<Item> {
        self.next();
        let (library, span) = self.plain_str("the name of a library in quotes, like \"kernel32\"")?;
        self.expect("{")?;
        self.in_c = true;
        let (mut methods, mut names) = (vec![], vec![]);
        while !self.eat("}") {
            if self.at("struct") {
                let item = self.struct_decl()?;
                self.inner.push(item);
            } else if self.at("fn") {
                methods.push(self.fn_sig()?);
                names.push(if self.eat("=") { Some(self.plain_str("the name of the function in the library, in quotes")?) } else { None });
            } else {
                return self.unexpected("`fn`, `struct` or `}`");
            }
            let _ = self.eat(",") || self.eat(";");
        }
        self.in_c = false;
        Ok(Item::Service { name, methods, library: Some(Library { name: library, span, names }) })
    }

    /// A text without values in it.
    fn plain_str(&mut self, what: &str) -> Res<(String, Span)> {
        let span = self.span();
        match &self.tok().tok {
            Tok::Str(parts) => match parts.as_slice() {
                [StrPart::Lit(s)] => {
                    let s = s.clone();
                    self.next();
                    Ok((s, span))
                }
                [] => Err(Diag::new(span, "this name is empty")),
                _ => Err(Diag::new(span, "a name here can't contain `${ }`")),
            },
            _ => self.unexpected(what),
        }
    }

    /// `<T, U>` after a declared name.
    fn tparams(&mut self) -> Res<Vec<Name>> {
        if self.eat("<") {
            self.list(">", |p| p.name("a type parameter"))
        } else {
            Ok(vec![])
        }
    }

    /// `<T: Ord, U>` after a function's name.
    fn limited_tparams(&mut self) -> Res<(Vec<Name>, Vec<Option<Name>>)> {
        if !self.eat("<") {
            return Ok((vec![], vec![]));
        }
        let all = self.list(">", |p| {
            let name = p.name("a type parameter")?;
            let limit = if p.eat(":") { Some(p.name("`Ord` or `Num`")?) } else { None };
            Ok((name, limit))
        })?;
        Ok(all.into_iter().unzip())
    }

    fn param(&mut self) -> Res<Param> {
        if self.in_c && self.at("..") {
            return Err(Diag::new(self.span(), "a function with `...` can't be declared as it is")
                .help("declare it with what you pass: `fn printf(format: str, value: i32) -> i32`. This works for whole numbers and texts, and `= \"printf\"` after it allows more than one name"));
        }
        let name = self.name("a name")?;
        self.expect(":")?;
        Ok(Param { name, ty: self.ty()? })
    }

    fn needs(&mut self) -> Res<Vec<Name>> {
        if !self.eat("needs") {
            return Ok(vec![]);
        }
        self.expect("{")?;
        self.list("}", |p| p.name("a service name"))
    }

    fn fn_sig(&mut self) -> Res<FnSigAst> {
        self.expect("fn")?;
        let name = self.name("a function name")?;
        let (tparams, limits) = self.limited_tparams()?;
        self.expect("(")?;
        let params = self.list(")", Self::param)?;
        let ret = if self.eat("->") { Some(self.ty()?) } else { None };
        Ok(FnSigAst { name, tparams, limits, params, ret, needs: self.needs()? })
    }

    fn fn_decl(&mut self) -> Res<FnDecl> {
        Ok(FnDecl { sig: self.fn_sig()?, body: self.block()? })
    }

    fn layer(&mut self) -> Res<Item> {
        let name = self.name("a layer name")?;
        let params = if self.eat("(") { self.list(")", Self::param)? } else { vec![] };
        self.expect(":")?;
        let service = self.name("a service name")?;
        let needs = self.needs()?;
        self.expect("{")?;
        let (mut state, mut methods) = (vec![], vec![]);
        while !self.eat("}") {
            if self.at("let") {
                state.push(self.let_stmt()?);
                self.eat(";");
            } else if self.at("fn") {
                methods.push(self.fn_decl()?);
            } else {
                return self.unexpected("`let`, `fn` or `}`");
            }
        }
        Ok(Item::Layer(LayerDecl { name, params, service, needs, state, methods }))
    }

    fn ty(&mut self) -> Res<TypeExpr> {
        self.deeper(|p| {
            let start = p.span();
            if p.in_c && (p.at("mut") || p.at_word("ref")) {
                let is_mut = p.at("mut");
                p.next();
                let inner = Box::new(p.ty()?);
                let kind = if is_mut { TypeKind::Mut(inner) } else { TypeKind::Ref(inner) };
                return Ok(TypeExpr { kind, span: start.to(p.prev_span()) });
            }
            let kind = if p.eat("[") {
                let inner = Box::new(p.ty()?);
                if p.in_c && p.eat(";") {
                    let span = p.span();
                    let count = match p.next().tok {
                        Tok::Int(n) if (1..=1 << 24).contains(&n) => n as usize,
                        _ => return Err(Diag::new(span, "expected how many there are, as a number above 0")),
                    };
                    p.expect("]")?;
                    TypeKind::Array(inner, count)
                } else {
                    let value = if p.eat(":") { Some(Box::new(p.ty()?)) } else { None };
                    p.expect("]")?;
                    match value {
                        Some(v) => TypeKind::Map(inner, v),
                        None => TypeKind::List(inner),
                    }
                }
            } else if p.eat("(") {
                if p.eat(")") {
                    TypeKind::Unit
                } else {
                    let inner = p.ty()?;
                    p.expect(")")?;
                    inner.kind
                }
            } else if p.eat("fn") {
                p.expect("(")?;
                let params = p.list(")", Self::ty)?;
                // A `?` after the result belongs to the result.
                let ret = if p.eat("->") { Some(Box::new(p.ty()?)) } else { None };
                TypeKind::Fn(params, ret)
            } else {
                let name = p.name("a type")?.text;
                let args = if p.eat("<") { p.list(">", Self::ty)? } else { vec![] };
                TypeKind::Name(name, args)
            };
            let mut ty = TypeExpr { kind, span: start.to(p.prev_span()) };
            loop {
                let levels = if p.eat("?") {
                    1
                } else if p.eat("??") {
                    2
                } else {
                    return Ok(ty);
                };
                for _ in 0..levels {
                    let span = start.to(p.prev_span());
                    ty = TypeExpr { kind: TypeKind::Opt(Box::new(ty)), span };
                }
            }
        })
    }

    // ---- statements ----

    pub fn block(&mut self) -> Res<Block> {
        let start = self.expect("{")?;
        let mut b = self.with_structs(true, |p| p.stmts("}"))?;
        b.span = start.to(self.expect("}")?);
        Ok(b)
    }

    /// Statements up to `close`, or up to the end of input when `close` is empty.
    pub fn stmts(&mut self, close: &str) -> Res<Block> {
        let start = self.span();
        let mut stmts = Vec::new();
        let mut closed = false;
        while !self.at_eof() && !self.at(close) {
            stmts.push(self.deeper(Self::stmt)?);
            closed = self.eat(";");
            if !closed && !self.at_eof() && !self.at(close) && !self.tok().nl {
                return self.unexpected("a new line or `;`");
            }
        }
        Ok(Block { stmts, closed, span: start.to(self.prev_span()) })
    }

    fn let_stmt(&mut self) -> Res<LetStmt> {
        self.expect("let")?;
        let mutable = self.eat("mut");
        let name = self.name("a variable name")?;
        let ty = if self.eat(":") { Some(self.ty()?) } else { None };
        self.expect("=")?;
        Ok(LetStmt { name, mutable, ty, value: self.expr()? })
    }

    fn stmt(&mut self) -> Res<Stmt> {
        let start = self.span();
        if self.at("let") {
            return Ok(Stmt::Let(self.let_stmt()?));
        }
        if self.eat("while") {
            let cond = self.with_structs(false, Self::expr)?;
            return Ok(Stmt::While { cond, body: self.block()? });
        }
        if self.eat("for") {
            let var = self.name("a variable name")?;
            let second = if self.eat(",") { Some(self.name("a variable name")?) } else { None };
            self.expect("in")?;
            let iter = self.with_structs(false, |p| {
                let low = p.expr()?;
                let inclusive = p.at("..=");
                if inclusive || p.at("..") {
                    p.next();
                    return Ok(Iter::Range { low, high: p.expr()?, inclusive });
                }
                Ok(Iter::List(low))
            })?;
            return Ok(Stmt::For { var, second, iter, body: self.block()? });
        }
        if self.eat("assert") {
            let cond = self.expr()?;
            return Ok(Stmt::Assert { span: start.to(cond.span), cond });
        }
        if self.at_item() {
            return Err(Diag::new(start, "functions, types and tests can only be declared at the top level")
                .help("for a small function inside another, write `let double = (x: int) => x * 2`"));
        }
        let target = self.expr()?;
        let op = match self.tok().tok {
            Tok::Sym("=") => None,
            Tok::Sym("+=") => Some(BinOp::Add),
            Tok::Sym("-=") => Some(BinOp::Sub),
            Tok::Sym("*=") => Some(BinOp::Mul),
            Tok::Sym("/=") => Some(BinOp::Div),
            Tok::Sym("%=") => Some(BinOp::Rem),
            Tok::Sym("&=") => Some(BinOp::BitAnd),
            Tok::Sym("|=") => Some(BinOp::BitOr),
            Tok::Sym("^=") => Some(BinOp::BitXor),
            _ => match self.shift() {
                Some((op, n, true)) => {
                    (1..n).for_each(|_| drop(self.next()));
                    Some(op)
                }
                _ => return Ok(Stmt::Expr(target)),
            },
        };
        self.next();
        let value = self.expr()?;
        Ok(Stmt::Assign { span: start.to(value.span), target, op, value })
    }

    // ---- expressions ----

    pub fn expr(&mut self) -> Res<Expr> {
        self.deeper(|p| p.binary(0))
    }

    /// A shift like `<<` or `>>=`: the operator, its number of tokens and whether it assigns. Its
    /// signs are separate tokens, because types can end with `>>`.
    fn shift(&self) -> Option<(BinOp, usize, bool)> {
        let sign = |i: usize| match self.toks.get(self.pos + i) {
            // Only signs without a space between them belong together.
            Some(t) if i == 0 || t.span.start == self.toks[self.pos + i - 1].span.end => match t.tok {
                Tok::Sym(s) => s,
                _ => "",
            },
            _ => "",
        };
        Some(match [sign(0), sign(1), sign(2)] {
            ["<", "<=", _] => (BinOp::Shl, 2, true),
            ["<", "<", _] => (BinOp::Shl, 2, false),
            [">", ">", ">="] => (BinOp::ShrZero, 3, true),
            [">", ">", ">"] => (BinOp::ShrZero, 3, false),
            [">", ">=", _] => (BinOp::Shr, 2, true),
            [">", ">", _] => (BinOp::Shr, 2, false),
            _ => return None,
        })
    }

    fn binop(&self) -> Option<(BinOp, u8)> {
        let Tok::Sym(s) = self.tok().tok else { return None };
        // A `-` on a new line starts a new statement.
        if s == "-" && self.tok().nl {
            return None;
        }
        match self.shift() {
            Some((_, _, true)) => return None,
            Some((op, _, false)) => return Some((op, 9)),
            None => {}
        }
        Some(match s {
            "||" => (BinOp::Or, 2),
            "&&" => (BinOp::And, 3),
            "==" => (BinOp::Eq, 4),
            "!=" => (BinOp::Ne, 4),
            "<" => (BinOp::Lt, 4),
            "<=" => (BinOp::Le, 4),
            ">" => (BinOp::Gt, 4),
            ">=" => (BinOp::Ge, 4),
            // So `x ?? 0 == 2` means `(x ?? 0) == 2`.
            "??" => (BinOp::Coalesce, 5),
            "|" => (BinOp::BitOr, 6),
            "^" => (BinOp::BitXor, 7),
            "&" => (BinOp::BitAnd, 8),
            "+" => (BinOp::Add, 10),
            "-" => (BinOp::Sub, 10),
            "*" => (BinOp::Mul, 11),
            "/" => (BinOp::Div, 11),
            "%" => (BinOp::Rem, 11),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> Res<Expr> {
        let mut left = self.unary()?;
        while let Some((op, prec)) = self.binop().filter(|(_, p)| *p >= min) {
            let more = self.shift().map_or(1, |(_, n, _)| n);
            let op_span = self.next().span;
            (1..more).for_each(|_| drop(self.next()));
            // `??` groups to the right, everything else to the left.
            let right =
                self.deeper(|p| p.binary(if op == BinOp::Coalesce { prec } else { prec + 1 }))?;
            if op.is_comparison() && self.binop().is_some_and(|(o, _)| o.is_comparison()) {
                return Err(Diag::new(op_span, "comparisons can't be chained")
                    .help("join two comparisons with `&&`"));
            }
            let span = left.span.to(right.span);
            left = Expr { kind: ExprKind::Binary(op, Box::new(left), Box::new(right)), span };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Res<Expr> {
        let start = self.span();
        let kind: fn(Box<Expr>) -> ExprKind = if self.eat("!") {
            ExprKind::Not
        } else if self.eat("-") {
            ExprKind::Neg
        } else if self.eat("~") {
            |x| {
                let ones = Expr { span: x.span, kind: ExprKind::Int(-1) };
                ExprKind::Binary(BinOp::BitXor, x, Box::new(ones))
            }
        } else {
            return self.postfix();
        };
        let inner = self.deeper(Self::unary)?;
        Ok(Expr { span: start.to(inner.span), kind: kind(Box::new(inner)) })
    }

    fn postfix(&mut self) -> Res<Expr> {
        let mut e = self.primary()?;
        loop {
            let nl = self.tok().nl;
            let start = e.span;
            let kind = if self.at("(") && !nl {
                self.next();
                ExprKind::Call(Box::new(e), self.args()?)
            } else if self.at("[") && !nl {
                self.next();
                let i = self.with_structs(true, Self::expr)?;
                self.expect("]")?;
                ExprKind::Index(Box::new(e), Box::new(i))
            } else if self.at("?") {
                self.next();
                ExprKind::Try(Box::new(e))
            } else if self.at(".") && !(nl && self.variant_follows()) {
                self.next();
                ExprKind::Field(Box::new(e), self.name("a field or method name")?)
            } else {
                return Ok(e);
            };
            e = Expr { span: start.to(self.prev_span()), kind };
        }
    }

    /// After a line break, `.Circle` is a new expression but `.trim()` continues the last one.
    fn variant_follows(&self) -> bool {
        matches!(self.toks.get(self.pos + 1).map(|t| &t.tok),
            Some(Tok::Ident(s)) if s.starts_with(char::is_uppercase))
    }

    fn args(&mut self) -> Res<Vec<Expr>> {
        self.with_structs(true, |p| {
            p.list(")", |p| {
                let start = p.span();
                if !p.eat("mut") {
                    return p.expr();
                }
                let e = p.expr()?;
                Ok(Expr { span: start.to(e.span), kind: ExprKind::Mut(Box::new(e)) })
            })
        })
    }

    /// Whether `x =>` or `(a, b) =>` starts here.
    fn at_lambda(&self) -> bool {
        let sym = |i: usize, s: &str| matches!(self.toks.get(i).map(|t| &t.tok), Some(Tok::Sym(k)) if *k == s);
        if matches!(self.tok().tok, Tok::Ident(_)) {
            return sym(self.pos + 1, "=>");
        }
        if !self.at("(") {
            return false;
        }
        let mut depth = 0;
        for i in self.pos..self.toks.len() {
            if sym(i, "(") {
                depth += 1;
            } else if sym(i, ")") {
                depth -= 1;
                if depth == 0 {
                    return sym(i + 1, "=>");
                }
            }
        }
        false
    }

    fn lambda(&mut self) -> Res<Expr> {
        let start = self.span();
        let params = if self.eat("(") {
            self.list(")", |p| {
                let name = p.name("a parameter name")?;
                let ty = if p.eat(":") { Some(p.ty()?) } else { None };
                Ok((name, ty))
            })?
        } else {
            vec![(self.name("a parameter name")?, None)]
        };
        self.expect("=>")?;
        let body = self.expr()?;
        Ok(Expr { span: start.to(body.span), kind: ExprKind::Lambda(params, Box::new(body)) })
    }

    fn primary(&mut self) -> Res<Expr> {
        let start = self.span();
        if self.at_lambda() {
            return self.lambda();
        }
        let kind = match self.tok().tok.clone() {
            Tok::Int(n) => {
                self.next();
                ExprKind::Int(n)
            }
            Tok::Float(n) => {
                self.next();
                ExprKind::Float(n)
            }
            Tok::Str(parts) => {
                self.next();
                let mut pieces = Vec::new();
                for part in parts {
                    pieces.push(match part {
                        StrPart::Lit(s) => StrPiece::Lit(s),
                        StrPart::Expr(toks) => {
                            let mut p = Parser { depth: self.depth, ..Parser::new(toks) };
                            let parsed = p.expr().and_then(|e| if p.at_eof() { Ok(e) } else { p.unexpected("`}`") });
                            // The string itself is complete, so more input wouldn't help.
                            StrPiece::Expr(parsed.map_err(|d| Diag { at_eof: false, ..d })?)
                        }
                    });
                }
                ExprKind::Str(pieces)
            }
            Tok::Ident(text) => {
                let name = Name { text, span: self.next().span, private: false };
                let is_type = name.text.starts_with(char::is_uppercase);
                if is_type && self.struct_ok && self.at("{") && !self.tok().nl {
                    let mut base = None;
                    let fields = self.entries(|p| {
                        if base.is_none() && p.eat("..") {
                            base = Some(Box::new(p.expr()?));
                            return Ok(None);
                        }
                        let f = p.name("a field name")?;
                        let value = if p.eat(":") {
                            p.expr()?
                        } else {
                            Expr { kind: ExprKind::Name(f.text.clone()), span: f.span }
                        };
                        Ok(Some((f, value)))
                    })?;
                    ExprKind::StructLit(name, fields.into_iter().flatten().collect(), base)
                } else {
                    ExprKind::Name(name.text)
                }
            }
            Tok::Sym(s) => return self.keyword_expr(s, start),
            Tok::Eof => return self.unexpected("an expression"),
        };
        Ok(Expr { kind, span: start.to(self.prev_span()) })
    }

    fn keyword_expr(&mut self, s: &str, start: Span) -> Res<Expr> {
        let kind = match s {
            "true" | "false" => {
                self.next();
                ExprKind::Bool(s == "true")
            }
            "none" => {
                self.next();
                ExprKind::None
            }
            "(" => {
                self.next();
                if self.eat(")") {
                    ExprKind::Unit
                } else {
                    let e = self.with_structs(true, Self::expr)?;
                    self.expect(")")?;
                    e.kind
                }
            }
            "[" => {
                self.next();
                self.with_structs(true, |p| {
                    if p.eat(":") {
                        p.expect("]")?;
                        return Ok(ExprKind::Map(vec![]));
                    }
                    if p.eat("]") {
                        return Ok(ExprKind::List(vec![]));
                    }
                    let first = p.expr()?;
                    if !p.eat(":") {
                        let mut items = vec![first];
                        if p.eat(",") {
                            items.extend(p.list("]", Self::expr)?);
                        } else if !p.eat("]") {
                            return p.unexpected("`,` or `]`");
                        }
                        return Ok(ExprKind::List(items));
                    }
                    let mut pairs = vec![(first, p.expr()?)];
                    if p.eat(",") {
                        pairs.extend(p.list("]", |p| {
                            let k = p.expr()?;
                            p.expect(":")?;
                            Ok((k, p.expr()?))
                        })?);
                    } else if !p.eat("]") {
                        return p.unexpected("`,` or `]`");
                    }
                    Ok(ExprKind::Map(pairs))
                })?
            }
            "." => {
                self.next();
                ExprKind::DotVariant(self.name("a variant name")?)
            }
            "{" => ExprKind::Block(self.block()?),
            "if" => {
                self.next();
                let cond = self.with_structs(false, Self::expr)?;
                let then = self.block()?;
                let other = if self.eat("else") {
                    if !self.at("if") && !self.at("{") {
                        return self.unexpected("`if` or `{`");
                    }
                    Some(Box::new(self.deeper(Self::primary)?))
                } else {
                    None
                };
                ExprKind::If(Box::new(cond), then, other)
            }
            "match" => {
                self.next();
                let subject = self.with_structs(false, Self::expr)?;
                let arms = self.with_structs(true, |p| {
                    p.entries(|p| {
                        let pat = p.pattern()?;
                        p.expect("=>")?;
                        // `none => x = 1` is short for `none => { x = 1 }`.
                        let start = p.span();
                        Ok((pat, match p.stmt()? {
                            Stmt::Expr(e) => e,
                            s => {
                                let span = start.to(p.prev_span());
                                let block = Block { stmts: vec![s], closed: false, span };
                                Expr { kind: ExprKind::Block(block), span }
                            }
                        }))
                    })
                })?;
                ExprKind::Match(Box::new(subject), arms)
            }
            "provide" => {
                self.next();
                self.expect("{")?;
                let layers = self.list("}", |p| {
                    let name = p.name("a layer name")?;
                    let args = if p.eat("(") { p.args()? } else { vec![] };
                    Ok((name, args))
                })?;
                ExprKind::Provide(layers, self.block()?)
            }
            "return" => {
                self.next();
                let t = self.tok();
                let ends = t.nl || t.tok == Tok::Eof || ["}", ")", "]", ",", ";"].iter().any(|s| self.at(s));
                ExprKind::Return(if ends { None } else { Some(Box::new(self.expr()?)) })
            }
            "break" => {
                self.next();
                ExprKind::Break
            }
            "continue" => {
                self.next();
                ExprKind::Continue
            }
            _ => return self.unexpected("an expression"),
        };
        Ok(Expr { kind, span: start.to(self.prev_span()) })
    }

    fn pattern(&mut self) -> Res<Pattern> {
        self.deeper(Self::pattern_inner)
    }

    fn pattern_inner(&mut self) -> Res<Pattern> {
        let start = self.span();
        let t = self.next();
        let kind = match t.tok {
            Tok::Int(n) => PatternKind::Int(n),
            Tok::Sym("-") => match self.next().tok {
                Tok::Int(n) => PatternKind::Int(-n),
                _ => return Err(Diag::new(start, "expected a whole number after `-`")),
            },
            Tok::Sym("true") => PatternKind::Bool(true),
            Tok::Sym("false") => PatternKind::Bool(false),
            Tok::Sym("none") => PatternKind::None,
            Tok::Str(parts) => match parts.as_slice() {
                [StrPart::Lit(s)] => PatternKind::Str(s.clone()),
                _ => return Err(Diag::new(start, "a string pattern can't contain `${ }`")),
            },
            Tok::Sym(".") => {
                let v = self.name("a variant name")?;
                PatternKind::Variant(None, v, self.sub_patterns()?)
            }
            Tok::Ident(s) if s == "_" => PatternKind::Wild,
            Tok::Ident(s) if s == "some" && self.at("(") => {
                self.next();
                let p = self.pattern()?;
                self.expect(")")?;
                PatternKind::Some(Box::new(p))
            }
            Tok::Ident(s) if self.at(".") => {
                self.next();
                let v = self.name("a variant name")?;
                PatternKind::Variant(Some(Name { text: s, span: start, private: false }), v, self.sub_patterns()?)
            }
            Tok::Ident(s) if s.starts_with(char::is_uppercase) => {
                return Err(Diag::new(start, format!("`{s}` can't be used as a variable name here"))
                    .help(format!("to match an enum variant, write `.{s}`")))
            }
            Tok::Ident(s) => PatternKind::Bind(s),
            tok => {
                let mut d = Diag::new(start, "expected a pattern");
                d.at_eof = tok == Tok::Eof;
                return Err(d);
            }
        };
        Ok(Pattern { kind, span: start.to(self.prev_span()) })
    }

    fn sub_patterns(&mut self) -> Res<Vec<Pattern>> {
        if self.eat("(") {
            self.list(")", Self::pattern)
        } else {
            Ok(vec![])
        }
    }
}
