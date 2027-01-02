//! Checks names, types and services, and lowers the syntax tree to `ir`.

use crate::ast::*;
use crate::database::{self, Checker, Inside, Query};
use crate::diag::{habit, method_habit, type_habit, Diag, Res, Span, BUILT_IN};
use crate::exhaustive;
use crate::gen::Gen;
use crate::json::{Shape, JSON};
use crate::ir::{self, Builtin, DbCall, Flat, Kind, Loc, Math, Method, Node, Packed, Pat, Place, Program, Repr, Step, TypeId};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use crate::text::Text;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    Int,
    Float,
    Bool,
    Str,
    Unit,
    /// `bytes` or `floats`.
    Packed(Packed),
    /// The type of code that never finishes, like `return`.
    Never,
    /// Not known yet, as in the element type of `[]`. `Cx::subst` holds what is found out later.
    Var(usize),
    /// A type parameter inside its own declaration.
    Param(Rc<str>),
    List(Rc<Type>),
    Opt(Rc<Type>),
    Map(Rc<Type>, Rc<Type>),
    Fn(Rc<Vec<Type>>, Rc<Type>),
    /// With its type arguments.
    Struct(usize, Rc<Vec<Type>>),
    Enum(usize, Rc<Vec<Type>>),
}

impl Type {
    fn list(t: Type) -> Type {
        Type::List(Rc::new(t))
    }

    fn opt(t: Type) -> Type {
        Type::Opt(Rc::new(t))
    }

    fn func(params: Vec<Type>, ret: Type) -> Type {
        Type::Fn(Rc::new(params), Rc::new(ret))
    }

    /// The same type with `f` applied to the types directly inside it.
    fn map_parts(&self, f: &dyn Fn(&Type) -> Type) -> Type {
        let all = |ts: &[Type]| Rc::new(ts.iter().map(f).collect::<Vec<_>>());
        match self {
            Type::List(t) => Type::list(f(t)),
            Type::Opt(t) => Type::opt(f(t)),
            Type::Map(k, v) => Type::Map(Rc::new(f(k)), Rc::new(f(v))),
            Type::Fn(ps, r) => Type::Fn(all(ps), Rc::new(f(r))),
            Type::Struct(i, ts) => Type::Struct(*i, all(ts)),
            Type::Enum(i, ts) => Type::Enum(*i, all(ts)),
            t => t.clone(),
        }
    }

    /// Puts `args` in place of the type parameters `names`.
    fn subst(&self, names: &[Rc<str>], args: &[Type]) -> Type {
        match self {
            Type::Param(n) => names.iter().position(|x| x == n).map_or_else(|| self.clone(), |i| args[i].clone()),
            _ if names.is_empty() => self.clone(),
            t => t.map_parts(&|t| t.subst(names, args)),
        }
    }

    /// Whether type variable `var`, or any of them, is inside this type.
    fn has_var(&self, var: Option<usize>) -> bool {
        match self {
            Type::Var(i) => var.is_none_or(|v| v == *i),
            Type::List(t) | Type::Opt(t) => t.has_var(var),
            Type::Map(k, v) => k.has_var(var) || v.has_var(var),
            Type::Fn(ps, r) => r.has_var(var) || ps.iter().any(|t| t.has_var(var)),
            Type::Struct(_, ts) | Type::Enum(_, ts) => ts.iter().any(|t| t.has_var(var)),
            _ => false,
        }
    }
}

type Names = Rc<Vec<Rc<str>>>;

/// What a type parameter's types must be able to do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Limit {
    /// Can be compared with `<`: int, float and str.
    Ord,
    /// Can be calculated with: int and float.
    Num,
    /// Can be read from JSON. A function with this limit gets the form of the type as a hidden
    /// parameter, which is a number for the VM.
    Json,
}

type Limits = Rc<Vec<Option<Limit>>>;

/// The prelude is always the first file.
pub const PRELUDE: u32 = 0;
/// In place of a file number, for the public names of the prelude and other built-in files.
const LIBRARY: Option<u32> = Some(u32::MAX);

/// Declared names. A private one is only found from its own file, where it wins over a public one.
/// Names of built-in files come last, so programs can use them for something else.
struct Table<V> {
    /// The file is set for private names.
    map: HashMap<(String, Option<u32>), V>,
    /// Which file declared which name.
    seen: HashSet<(String, u32)>,
}

impl<V> Default for Table<V> {
    fn default() -> Table<V> {
        Table { map: HashMap::new(), seen: HashSet::new() }
    }
}

impl<V> Table<V> {
    /// False if the name is taken.
    fn insert(&mut self, n: &Name, v: V) -> bool {
        let place = match (n.private, n.span.src) {
            (true, file) => Some(file),
            (false, file) if file < BUILT_IN => LIBRARY,
            _ => None,
        };
        self.seen.insert((n.text.clone(), n.span.src)) && self.map.insert((n.text.clone(), place), v).is_none()
    }

    fn get(&self, n: &str, at: Span) -> Option<&V> {
        let places = match at.src {
            file if file < BUILT_IN => [Some(file), LIBRARY, LIBRARY],
            file => [Some(file), None, LIBRARY],
        };
        places.iter().find_map(|p| self.map.get(&(n.to_string(), *p)))
    }

    fn has(&self, n: &str, at: Span) -> bool {
        self.get(n, at).is_some()
    }

    fn iter(&self, at: Span) -> impl Iterator<Item = (&str, &V)> {
        self.map.iter().filter(move |((_, f), _)| f.is_none() || *f == LIBRARY || *f == Some(at.src)).map(|((n, _), v)| (n.as_str(), v))
    }

    fn names(&self, at: Span) -> impl Iterator<Item = &str> {
        self.iter(at).map(|(n, _)| n)
    }

    /// An error for a name that wasn't found. `more` are other names that would work.
    fn unknown(&self, span: Span, what: &str, n: &str, more: &[&str]) -> Diag {
        if self.map.keys().any(|(name, f)| name == n && f.is_some_and(|f| f >= BUILT_IN)) {
            return Diag::new(span, format!("`{n}` is private to another file")).help("remove `private` there to share it");
        }
        unknown(span, what, n, self.names(span).chain(more.iter().copied()))
    }
}

#[derive(Clone)]
struct Sig {
    name: String,
    tparams: Names,
    limits: Limits,
    params: Vec<(String, Type)>,
    ret: Type,
    needs: Vec<usize>,
}

mod library;

struct ServiceDef {
    name: String,
    methods: Vec<Sig>,
}

struct LayerDef {
    name: String,
    service: usize,
    params: Vec<(String, Type)>,
    needs: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum TypeName {
    Struct(usize),
    Enum(usize),
    Service(usize),
    Layer(usize),
}

#[derive(Default)]
pub struct Defs {
    type_names: Table<TypeName>,
    /// How many type arguments each struct and enum takes.
    arity: Table<usize>,
    fn_names: Table<usize>,
    /// Name, fields and type parameters.
    structs: Vec<(String, Vec<(String, Type)>, Names)>,
    /// Name, variants and type parameters.
    pub enums: Vec<(String, Vec<(String, Vec<Type>)>, Names)>,
    services: Vec<ServiceDef>,
    layers: Vec<LayerDef>,
    fns: Vec<Sig>,
    /// Function values, in the order in which they were checked.
    lambdas: RefCell<Vec<Rc<ir::Func>>>,
    /// Set when the program imports the library `database`.
    db: Option<Db>,
    /// SQL that the program has as a whole, and where.
    queries: RefCell<Vec<(Query, Span)>>,
    /// How many texts of SQL make or change tables. The ones in `queries` are taken off again.
    unseen_tables: Cell<usize>,
    /// Services from libraries in other languages.
    libraries: BTreeMap<usize, Rc<ir::Library>>,
    /// Structs that were declared in them.
    in_c: HashSet<usize>,
    c_structs: Rc<BTreeMap<usize, ir::CStruct>>,
}

/// What the checker needs to know of the library `database`.
struct Db {
    types: ir::DbTypes,
    service: usize,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub ty: Type,
    pub mutable: bool,
    pub loc: Loc,
    /// Its line has a mistake, so what depends on it says nothing new.
    pub broken: bool,
}

const BUILTIN_FNS: &[&str] = &[
    "print", "panic", "str", "parse_int", "parse_float", "some", "to_json", "from_json", "url_encode", "url_decode",
    "to_png", "new_bytes", "new_floats", "c_size", "c_zero",
];
const BUILTIN_TYPES: &[&str] = &["int", "float", "bool", "str", "bytes", "floats"];

const BYTES: Type = Type::Packed(Packed::Bytes);
const FLOATS: Type = Type::Packed(Packed::Floats);

/// How many services `fire run` provides, counted from the top of the prelude.
pub const REAL_SERVICES: usize = 11;
pub const REAL_NAMES: [&str; REAL_SERVICES] =
    ["Console", "Fs", "Clock", "Random", "Env", "Http", "Server", "Window", "Process", "Net", "Desktop"];
/// `Console`, `Clock` and `Random` can do no harm. One bit for each service.
pub const ALWAYS_SAFE: u32 = 0b1101;
/// The bit for libraries in other languages, which can do anything.
pub const LIBRARIES: u32 = 1 << REAL_SERVICES;

/// The bit for a service that `main` can need.
pub fn service_bit(service: usize) -> u32 {
    if service < REAL_SERVICES { 1 << service } else { LIBRARIES }
}

/// `Result` is the first enum of the prelude.
const RESULT: usize = 0;
/// `Picture` is the third struct.
const PICTURE: usize = 2;
/// `Ptr` is the seventh struct.
pub const POINTER: usize = 6;

/// Checks a whole program. On failure it reports the first error in each item.
pub fn check(items: &[Item]) -> Result<(Program, Defs), Vec<Diag>> {
    let mut errs = Vec::new();
    let defs = Defs::collect(items, &mut errs);
    if !errs.is_empty() {
        return Err(errs);
    }
    let mut p = Program { services: defs.services.len(), ..Default::default() };
    p.service_names = defs.services.iter().map(|s| s.name.clone()).collect();
    p.structs =
        defs.structs.iter().map(|(n, fs, _)| (n.clone(), fs.iter().map(|f| f.0.clone()).collect())).collect();
    p.enums =
        defs.enums.iter().map(|(n, vs, _)| (n.clone(), vs.iter().map(|v| v.0.clone()).collect())).collect();
    p.libraries = defs.libraries.clone();
    p.c_structs = defs.c_structs.clone();
    for item in items {
        let r = match item {
            Item::Fn(f) => {
                let sig = &defs.fns[p.fns.len()];
                if sig.name == "main" {
                    p.main = Some(p.fns.len());
                    p.main_needs = sig.needs.iter().copied().zip(f.sig.needs.iter().map(|n| n.span)).collect();
                }
                let r = check_main(&defs, f, sig).and_then(|_| check_fn(&defs, f, sig, &[], &sig.needs));
                r.map(|f| p.fns.push(Rc::new(f)))
            }
            Item::Layer(l) => check_layer(&defs, l, &defs.layers[p.layers.len()]).map(|l| p.layers.push(l)),
            Item::Test { name, params, body, .. } => check_test(&defs, name, params, body).map(|t| p.tests.push(t)),
            _ => Ok(()),
        };
        if let Err(mut d) = r {
            let (more, span) = (std::mem::take(&mut d.more), d.span);
            errs.extend(std::iter::once(d).chain(more).filter(|d| !d.msg.is_empty()));
            if errs.is_empty() {
                errs.push(Diag::new(span, "there is a mistake in here"));
            }
            // Keep the numbering in step with `defs`.
            match item {
                Item::Fn(_) => {
                    let body = node(Kind::Unit, Span::default());
                    p.fns.push(Rc::new(Cx::new(&defs, None, &[]).func("", 0, body, &Type::Unit)));
                }
                Item::Layer(_) => p.layers.push(ir::Layer { service: 0, is_library: false, state: vec![], methods: vec![] }),
                _ => {}
            }
        }
    }
    // The libraries themselves come after the layers, in the order of their services.
    for service in defs.library_order() {
        p.layers.push(ir::Layer { service, is_library: true, state: vec![], methods: vec![] });
    }
    if errs.is_empty() {
        p.lambdas = defs.lambdas.take();
        for (i, f) in p.fns.iter().chain(&p.lambdas).enumerate() {
            f.number.set(i);
        }
        Ok((p, defs))
    } else {
        Err(errs)
    }
}

fn check_test(defs: &Defs, name: &str, params: &[Param], body: &Block) -> Res<ir::Test> {
    // `return` ends a test early.
    let mut cx = Cx::new(defs, Some(Type::Unit), &[]);
    cx.in_test = true;
    let mut gens = Vec::new();
    for ((n, ty), p) in defs.params(params, &[])?.into_iter().zip(params) {
        let Ok(Some(g)) = generator(defs, &ty, &mut vec![]) else {
            return Err(Diag::new(p.ty.span, format!("can't make up values of type `{}`", defs.show(&ty)))
                .help("use a simpler type and build the value inside the test"));
        };
        cx.declare(&n, ty, false);
        gens.push((n, g));
    }
    let (body, _) = cx.block(body, Some(&Type::Unit))?;
    let func = cx.func(name, gens.len(), body, &Type::Unit);
    cx.finish()?;
    Ok(ir::Test { func, params: gens })
}

/// How to make values of a type. `Ok(None)` when that would nest forever, `Err` for functions.
fn generator(defs: &Defs, ty: &Type, path: &mut Vec<Type>) -> Result<Option<Gen>, ()> {
    let boxed = |g: Option<Gen>| g.map(Box::new);
    Ok(Some(match ty {
        Type::Int => Gen::Int,
        Type::Float => Gen::Float,
        Type::Bool => Gen::Bool,
        Type::Str => Gen::Str,
        Type::Packed(Packed::Bytes) => Gen::Bytes,
        Type::Packed(Packed::Floats) => Gen::Floats,
        Type::Unit => Gen::Unit,
        Type::List(t) => Gen::List(boxed(generator(defs, t, path)?)),
        Type::Opt(t) => Gen::Opt(boxed(generator(defs, t, path)?)),
        Type::Map(k, v) => {
            let (k, v) = (generator(defs, k, path)?, generator(defs, v, path)?);
            Gen::Map(k.zip(v).map(Box::new))
        }
        Type::Struct(id, args) | Type::Enum(id, args) => {
            // A type can contain itself a few times. The other limit stops types that keep growing.
            if path.iter().filter(|t| *t == ty).count() >= 3 || path.len() > 12 {
                return Ok(None);
            }
            path.push(ty.clone());
            let mut all = |tys: &[Type]| -> Result<Option<Vec<Gen>>, ()> {
                // Every part is looked at, so that a function is always noticed.
                let parts = tys.iter().map(|t| generator(defs, t, path)).collect::<Result<Vec<_>, ()>>()?;
                Ok(parts.into_iter().collect())
            };
            let g = if let Type::Struct(..) = ty {
                let (_, fields, names) = &defs.structs[*id];
                let tys: Vec<Type> = fields.iter().map(|f| f.1.subst(names, args)).collect();
                all(&tys)?.map(|fs| Gen::Struct(*id, fs))
            } else {
                let mut variants = Vec::new();
                for i in 0..defs.enums[*id].1.len() {
                    variants.extend(all(&defs.variant_types(*id, i, args))?.map(|ps| (i, ps)));
                }
                (!variants.is_empty()).then(|| Gen::Enum(ty.clone(), *id, variants))
            };
            path.pop();
            return Ok(g);
        }
        Type::Fn(..) | Type::Param(_) | Type::Var(_) | Type::Never => return Err(()),
    }))
}

/// The parts of a type, for reading JSON.
#[derive(Default)]
struct Shapes {
    out: Vec<Shape>,
    /// Type parameters whose shapes the function receives.
    params: Vec<Rc<str>>,
    /// Types that contain themselves point back to their own position.
    known: Vec<(Type, usize)>,
}

/// Why a type can't be read from JSON.
enum NoShape {
    Unknown,
    Param,
    Fn,
    Key,
    Large,
}

impl Shapes {
    /// `writing` allows what isn't known yet: only the value matters then.
    fn add(&mut self, defs: &Defs, ty: &Type, writing: bool) -> Result<usize, NoShape> {
        if let Some((_, i)) = self.known.iter().find(|(t, _)| t == ty) {
            return Ok(*i);
        }
        let at = self.out.len();
        if at > 1000 {
            return Err(NoShape::Large);
        }
        self.out.push(Shape::Unit);
        self.known.push((ty.clone(), at));
        let shape = match ty {
            Type::Int => Shape::Int,
            Type::Float => Shape::Float,
            Type::Bool => Shape::Bool,
            Type::Str => Shape::Str,
            Type::Packed(Packed::Bytes) => Shape::Bytes,
            Type::Packed(Packed::Floats) => Shape::Floats,
            Type::Unit | Type::Never => Shape::Unit,
            Type::List(t) => Shape::List(self.add(defs, t, writing)?),
            Type::Opt(t) => Shape::Opt(self.add(defs, t, writing)?),
            Type::Map(k, v) => {
                if !(matches!(**k, Type::Str | Type::Int) || writing && matches!(**k, Type::Var(_) | Type::Param(_))) {
                    return Err(NoShape::Key);
                }
                Shape::Map(self.add(defs, k, writing)?, self.add(defs, v, writing)?)
            }
            Type::Struct(id, args) => {
                let (_, fields, names) = &defs.structs[*id];
                let all = fields.iter().map(|f| self.add(defs, &f.1.subst(names, args), writing));
                Shape::Struct(*id, all.collect::<Result<_, _>>()?)
            }
            Type::Enum(JSON, _) => Shape::Json,
            Type::Enum(id, args) => {
                let mut variants = Vec::new();
                for i in 0..defs.enums[*id].1.len() {
                    let all = defs.variant_types(*id, i, args);
                    variants.push(all.iter().map(|t| self.add(defs, t, writing)).collect::<Result<_, _>>()?);
                }
                Shape::Enum(*id, variants)
            }
            Type::Fn(..) => return Err(NoShape::Fn),
            Type::Var(_) | Type::Param(_) if writing => Shape::Unit,
            Type::Var(_) => return Err(NoShape::Unknown),
            Type::Param(n) => Shape::Param(self.params.iter().position(|p| p == n).ok_or(NoShape::Param)?),
        };
        self.out[at] = shape;
        Ok(at)
    }
}

fn check_main(defs: &Defs, f: &FnDecl, sig: &Sig) -> Res<()> {
    if sig.name != "main" {
        return Ok(());
    }
    if !sig.params.is_empty() || !sig.tparams.is_empty() || sig.ret != Type::Unit {
        let help = match sig.params.is_empty() {
            true => "write `fn main() { ... }`; to stop with an error there is `panic(\"why\")`",
            false => "read arguments with `Env.args()`: `fn main() needs { Env } { ... }`",
        };
        return Err(Diag::new(f.sig.name.span, "`main` can't take parameters or return a value").help(help));
    }
    if let Some(i) = sig.needs.iter().position(|s| *s >= REAL_SERVICES && !defs.libraries.contains_key(s)) {
        let name = &defs.services[sig.needs[i]].name;
        return Err(Diag::new(f.sig.needs[i].span, format!("nothing can provide `{name}` to `main`"))
            .help(format!("remove it from `needs` and use `provide {{ ... }}` inside `main` with a layer for `{name}`")));
    }
    Ok(())
}

fn check_fn(defs: &Defs, f: &FnDecl, sig: &Sig, outer: &[Var], avail: &[usize]) -> Res<ir::Func> {
    let mut cx = Cx::new(defs, Some(sig.ret.clone()), avail);
    cx.tparams = sig.tparams.clone();
    cx.limits = sig.limits.clone();
    cx.f.scopes[0].extend(outer.iter().cloned());
    cx.f.scopes.push(vec![]);
    for (name, ty) in &sig.params {
        cx.declare(name, ty.clone(), false);
    }
    let hidden = cx.json_params();
    for name in &hidden {
        cx.declare(&shape_var(name), Type::Int, false);
    }
    let (body, ty) = cx.block(&f.body, Some(&sig.ret))?;
    if !cx.unify(&sig.ret, &ty) {
        // Point at the value if there is one, otherwise at the name.
        let span = match f.body.stmts.last() {
            Some(Stmt::Expr(e)) => e.span,
            _ => f.sig.name.span,
        };
        let d = Diag::new(
            span,
            format!("`{}` should return `{}` but its body gives `{}`", sig.name, cx.show(&sig.ret), cx.show(&ty)),
        );
        let (want, got) = (cx.resolve(&sig.ret), cx.resolve(&ty));
        return Err(match &want {
            _ if f.body.closed => d.help("remove the last `;` to return the value"),
            _ => match cx.hint(&want, &got) {
                Some(h) => d.help(h),
                None => d,
            },
        });
    }
    let func = cx.func(&sig.name, sig.params.len() + hidden.len(), body, &sig.ret);
    cx.finish()?;
    Ok(func)
}

fn check_layer(defs: &Defs, l: &LayerDecl, def: &LayerDef) -> Res<ir::Layer> {
    let mut cx = Cx::new(defs, None, &def.needs);
    let mut vars: Vec<Var> = Vec::new();
    for (name, ty) in &def.params {
        let loc = Loc::State(vars.len());
        vars.push(Var { name: name.clone(), ty: ty.clone(), mutable: false, loc, broken: false });
    }
    let mut state = Vec::new();
    for s in &l.state {
        cx.f = Frame { scopes: vec![vars.clone()], ..Default::default() };
        let (node, ty) = cx.let_value(s)?;
        // The layer's functions are checked on their own, so the type must be complete here.
        let ty = cx.resolve(&ty);
        if ty.has_var(None) {
            return Err(Diag::new(s.name.span, format!("can't tell the type of `{}`", s.name.text))
                .help("add a type, for example `let xs: [int] = []`"));
        }
        if let Some(v) = vars.iter().find(|v| v.name == s.name.text) {
            return Err(Diag::new(s.name.span, format!("this layer already has a variable `{}`", v.name)));
        }
        let loc = Loc::State(vars.len());
        let ty_of_state = ty.clone();
        vars.push(Var { name: s.name.text.clone(), ty, mutable: s.mutable, loc, broken: false });
        state.push(cx.func(&def.name, 0, node, &ty_of_state));
    }
    cx.finish()?;
    let service = &defs.services[def.service];
    if let Some(d) = defs.no_layer(def.service, l.service.span) {
        return Err(d);
    }
    for (i, m) in l.methods.iter().enumerate() {
        let name = &m.sig.name;
        if !service.methods.iter().any(|s| s.name == name.text) {
            return Err(Diag::new(name.span, format!("`{}` has no function `{}`", service.name, name.text)));
        }
        if l.methods[..i].iter().any(|o| o.sig.name.text == name.text) {
            return Err(Diag::new(name.span, format!("`{}` is defined twice in this layer", name.text)));
        }
    }
    let mut methods = Vec::new();
    for want in &service.methods {
        let Some(m) = l.methods.iter().find(|m| m.sig.name.text == want.name) else {
            return Err(Diag::new(l.name.span, format!("`{}` is missing `fn {}`", def.name, defs.show_sig(want))));
        };
        let sig = defs.plain_sig(&m.sig)?;
        if let Some(n) = m.sig.needs.first() {
            return Err(Diag::new(n.span, "a layer's functions can't have their own `needs`")
                .help(format!("put it on the layer: `layer {}: {} needs {{ {} }}`", def.name, service.name, n.text)));
        }
        let same = sig.ret == want.ret && sig.params.iter().map(|p| &p.1).eq(want.params.iter().map(|p| &p.1));
        if !same {
            return Err(Diag::new(m.sig.name.span, format!("this doesn't match `{}`", service.name))
                .help(format!("the service declares `fn {}`", defs.show_sig(want))));
        }
        methods.push(check_fn(defs, m, &sig, &vars, &def.needs)?);
    }
    Ok(ir::Layer { service: def.service, is_library: false, state, methods })
}

/// Checks a line typed into the REPL. Returns its code, the variables afterwards and its type.
pub fn check_repl(defs: &Defs, body: &Block, vars: &[Var], slots: usize) -> Res<(ir::Func, Vec<Var>, Type)> {
    let real: Vec<usize> = (0..REAL_SERVICES).chain(defs.library_order()).collect();
    let mut cx = Cx::new(defs, None, &real);
    cx.f.slots = vec![0; slots];
    cx.f.scopes[0] = vars.to_vec();
    let span = body.span;
    let (body, ty) = cx.stmts(body, None)?;
    let mut func = cx.func("repl", 0, body, &ty);
    func.in_memory = true;
    cx.finish()?;
    let mut vars = cx.f.scopes.remove(0);
    for v in &mut vars {
        v.ty = cx.resolve(&v.ty);
        // The next line is checked on its own, so it couldn't fill in the rest.
        if v.ty.has_var(None) {
            return Err(Diag::new(span, format!("can't tell the type of `{}`", v.name))
                .help("add a type, for example `let xs: [int] = []`"));
        }
    }
    Ok((func, vars, cx.resolve(&ty)))
}

pub fn closest<'a>(name: &str, options: impl Iterator<Item = &'a str>) -> Option<String> {
    fn distance(a: &str, b: &str) -> usize {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.chars().enumerate() {
            let mut diag = row[0];
            row[0] = i + 1;
            for (j, y) in b.iter().enumerate() {
                let cost = diag + (x != *y) as usize;
                diag = row[j + 1];
                row[j + 1] = cost.min(diag + 1).min(row[j] + 1);
            }
        }
        row[b.len()]
    }
    let limit = ((name.chars().count() + 1) / 3).max(1);
    options
        .map(|o| (distance(name, o), o))
        .filter(|(d, _)| *d <= limit)
        .min()
        .map(|(_, o)| format!("did you mean `{o}`?"))
}

const MAP_METHODS: &str = "len has get remove keys values";

/// For error messages.
fn methods_of(t: &Type) -> &'static str {
    match t {
        Type::Str => "len trim upper lower contains starts_with ends_with split lines replace chars slice find repeat to_bytes from_hex from_base64",
        Type::List(_) => "len push pop contains join reverse repeat sort slice min max map parallel_map filter fold any all find sort_by to_bytes to_floats",
        Type::Packed(Packed::Bytes) => "len push slice find to_str hex base64 to_list",
        Type::Packed(Packed::Floats) => "len push slice to_list",
        Type::Map(..) => MAP_METHODS,
        Type::Int => "to_float abs wrap_add wrap_sub wrap_mul count_ones hex",
        Type::Float => "to_int sqrt pow exp ln sin cos tan asin acos atan atan2 tanh floor ceil round abs",
        _ => "",
    }
}

/// What to do about a name that only a library has.
fn from_library(name: &str) -> Option<String> {
    crate::library_with(name).map(|l| format!("write `import \"{l}\"` at the top of the file, which has it"))
}

fn is_method(name: &str) -> bool {
    let types = [Type::Str, Type::list(Type::Int), BYTES, FLOATS, Type::Int, Type::Float];
    types.iter().map(methods_of).chain([MAP_METHODS]).any(|all| all.split(' ').any(|m| m == name))
}

fn unknown<'a>(span: Span, what: &str, name: &str, options: impl Iterator<Item = &'a str>) -> Diag {
    let mut d = Diag::new(span, format!("unknown {what} `{name}`"));
    let habit = if what == "type" { type_habit(name) } else { habit(name) };
    d.help = habit.map(String::from);
    if d.help.is_none() && what == "function" {
        // Something that is a method here, or was one elsewhere.
        d.help = match is_method(name) {
            true => Some(format!("it is a method: `x.{name}(...)`")),
            false => method_habit(name).map(String::from),
        };
    }
    if d.help.is_none() && what != "name" {
        d.help = from_library(name);
    }
    d.help = d.help.or_else(|| closest(name, options));
    d
}

impl Defs {
    fn collect(items: &[Item], errs: &mut Vec<Diag>) -> Defs {
        let mut d = Defs::default();
        // Names first, so that declarations can come in any order.
        let (mut structs, mut enums, mut services, mut layers) = (0, 0, 0, 0);
        for item in items {
            let count = |n: &mut usize| {
                *n += 1;
                *n - 1
            };
            if let Item::Struct { in_c: true, .. } = item {
                d.in_c.insert(structs);
            }
            let (name, id) = match item {
                Item::Struct { name, .. } => (name, TypeName::Struct(count(&mut structs))),
                Item::Enum { name, .. } => (name, TypeName::Enum(count(&mut enums))),
                Item::Service { name, .. } => (name, TypeName::Service(count(&mut services))),
                Item::Layer(l) => (&l.name, TypeName::Layer(count(&mut layers))),
                _ => continue,
            };
            let result = name.text == "Result" && name.span.src != PRELUDE;
            if BUILTIN_TYPES.contains(&name.text.as_str()) || result {
                errs.push(Diag::new(name.span, format!("`{}` is a built-in type", name.text)));
            } else if !name.text.starts_with(char::is_uppercase) {
                errs.push(Diag::new(name.span, "this name must start with a capital letter"));
            } else if !d.type_names.insert(name, id) {
                errs.push(Diag::new(name.span, format!("`{}` is already defined", name.text)));
            }
        }
        for item in items {
            if let Item::Struct { name, tparams, .. } | Item::Enum { name, tparams, .. } = item {
                d.arity.insert(name, tparams.len());
            }
        }
        if !errs.is_empty() {
            return d;
        }
        for item in items {
            if let Err(e) = d.collect_item(item) {
                errs.push(e);
            }
        }
        d.db = d.find_db();
        if errs.is_empty() {
            d.finish_libraries(items, errs);
        }
        d
    }

    fn find_db(&self) -> Option<Db> {
        let find = |name: &str| self.type_names.map.get(&(name.to_string(), LIBRARY)).copied();
        let number = |name: &str| match find(name) {
            Some(TypeName::Struct(id) | TypeName::Enum(id)) => Some(id as u32),
            _ => None,
        };
        let types = ir::DbTypes {
            sql: number("Sql")?,
            value: number("SqlValue")?,
            changes: number("Changes")?,
            rows: number("Rows")?,
        };
        match find("Db") {
            Some(TypeName::Service(service)) => Some(Db { types, service }),
            _ => None,
        }
    }

    /// Finds mistakes in SQL, with the tables that the program itself makes.
    pub fn check_sql(&self) -> Result<(), Vec<Diag>> {
        let queries = self.queries.borrow();
        if queries.is_empty() {
            return Ok(());
        }
        let mut checker = Checker::new(queries.iter().map(|q| &q.0));
        checker.is_unsure = self.unseen_tables.get() > 0;
        let errs: Vec<Diag> = queries
            .iter()
            .filter_map(|(q, span)| {
                let why = checker.mistake(q)?;
                Some(Diag::new(*span, if why.starts_with("this SQL") || why.starts_with('`') { why } else { format!("mistake in this SQL: {why}") }))
            })
            .collect();
        if errs.is_empty() { Ok(()) } else { Err(errs) }
    }

    fn collect_item(&mut self, item: &Item) -> Res<()> {
        match item {
            Item::Struct { name, tparams, fields, in_c: true } => self.collect_c_struct(name, tparams, fields)?,
            Item::Struct { name, tparams, fields, .. } => {
                let tparams = self.tparams(tparams)?;
                let fields = self.params(fields, &tparams)?;
                self.structs.push((name.text.clone(), fields, tparams));
            }
            Item::Enum { name, tparams, variants } => {
                let tparams = self.tparams(tparams)?;
                let mut out: Vec<(String, Vec<Type>)> = Vec::new();
                for (v, tys) in variants {
                    if !v.text.starts_with(char::is_uppercase) {
                        return Err(Diag::new(v.span, "a variant name must start with a capital letter"));
                    }
                    if out.iter().any(|o| o.0 == v.text) {
                        return Err(Diag::new(v.span, format!("`{}` is already a variant", v.text)));
                    }
                    out.push((v.text.clone(), tys.iter().map(|t| self.ty(t, &tparams)).collect::<Res<_>>()?));
                }
                if out.len() > u16::MAX as usize {
                    return Err(Diag::new(name.span, "this enum has too many variants"));
                }
                self.enums.push((name.text.clone(), out, tparams));
            }
            Item::Service { name, methods, library: Some(l) } => self.collect_library(name, methods, l)?,
            Item::Service { name, methods, .. } => {
                let mut out: Vec<Sig> = Vec::new();
                for m in methods {
                    if let Some(n) = m.needs.first() {
                        return Err(Diag::new(n.span, "a service's functions can't have `needs`")
                            .help("put `needs` on the layers that use other services"));
                    }
                    if out.iter().any(|o| o.name == m.name.text) {
                        return Err(Diag::new(m.name.span, format!("`{}` is already declared", m.name.text)));
                    }
                    out.push(self.plain_sig(m)?);
                }
                self.services.push(ServiceDef { name: name.text.clone(), methods: out });
            }
            Item::Layer(l) => {
                let service = self.service(&l.service)?;
                let needs = l.needs.iter().map(|n| self.service(n)).collect::<Res<_>>()?;
                let params = self.params(&l.params, &[])?;
                self.layers.push(LayerDef { name: l.name.text.clone(), service, params, needs });
            }
            Item::Fn(f) => {
                let name = &f.sig.name;
                if BUILTIN_FNS.contains(&name.text.as_str()) {
                    return Err(Diag::new(name.span, format!("`{}` is a built-in function", name.text)));
                }
                let sig = self.sig(&f.sig)?;
                if !self.fn_names.insert(name, self.fns.len()) {
                    return Err(Diag::new(name.span, format!("`{}` is already defined", name.text)));
                }
                self.fns.push(sig);
            }
            Item::Test { .. } | Item::Import { .. } => {}
        }
        Ok(())
    }

    fn tparams(&self, names: &[Name]) -> Res<Names> {
        let mut out: Vec<Rc<str>> = Vec::new();
        for n in names {
            if !n.text.starts_with(char::is_uppercase) {
                return Err(Diag::new(n.span, "a type parameter must start with a capital letter"));
            }
            // It may share its name with a type, which it then hides.
            if out.iter().any(|o| **o == *n.text) || BUILTIN_TYPES.contains(&n.text.as_str()) {
                return Err(Diag::new(n.span, format!("`{}` is already defined", n.text)));
            }
            out.push(n.text.as_str().into());
        }
        Ok(Rc::new(out))
    }

    /// A signature that can't be generic, as in services and layers.
    fn plain_sig(&self, s: &FnSigAst) -> Res<Sig> {
        match s.tparams.first() {
            Some(n) => Err(Diag::new(n.span, "a service's functions can't have type parameters")),
            None => self.sig(s),
        }
    }

    /// Types of the values in a variant, given the enum's type arguments.
    pub fn variant_types(&self, id: usize, i: usize, args: &[Type]) -> Vec<Type> {
        let (_, variants, names) = &self.enums[id];
        variants[i].1.iter().map(|t| t.subst(names, args)).collect()
    }

    fn params(&self, ps: &[Param], tparams: &[Rc<str>]) -> Res<Vec<(String, Type)>> {
        let mut out: Vec<(String, Type)> = Vec::new();
        for p in ps {
            if out.iter().any(|o| o.0 == p.name.text) {
                return Err(Diag::new(p.name.span, format!("`{}` is used twice", p.name.text)));
            }
            out.push((p.name.text.clone(), self.ty(&p.ty, tparams)?));
        }
        Ok(out)
    }

    fn sig(&self, s: &FnSigAst) -> Res<Sig> {
        let tparams = self.tparams(&s.tparams)?;
        let mut limits = Vec::new();
        for l in &s.limits {
            limits.push(match l.as_ref().map(|l| l.text.as_str()) {
                None => None,
                Some("Ord") => Some(Limit::Ord),
                Some("Num") => Some(Limit::Num),
                Some("Json") => Some(Limit::Json),
                Some(t) => {
                    let span = l.as_ref().map_or(s.name.span, |l| l.span);
                    return Err(Diag::new(span, format!("unknown limit `{t}`"))
                        .help("use `Ord` for values you can compare, `Num` for numbers, or `Json` for `from_json`"));
                }
            });
        }
        Ok(Sig {
            name: s.name.text.clone(),
            params: self.params(&s.params, &tparams)?,
            ret: s.ret.as_ref().map_or(Ok(Type::Unit), |t| self.ty(t, &tparams))?,
            tparams,
            limits: Rc::new(limits),
            needs: s.needs.iter().map(|n| self.service(n)).collect::<Res<_>>()?,
        })
    }

    fn service(&self, n: &Name) -> Res<usize> {
        match self.type_names.get(&n.text, n.span) {
            Some(TypeName::Service(i)) => Ok(*i),
            Some(_) => Err(Diag::new(n.span, format!("`{}` is not a service", n.text))),
            None => {
                Err(self.type_names.unknown(n.span, "service", &n.text, &[]))
            }
        }
    }

    fn ty(&self, t: &TypeExpr, tparams: &[Rc<str>]) -> Res<Type> {
        let inner = |t: &TypeExpr| self.ty(t, tparams).map(Rc::new);
        let all = |ts: &[TypeExpr]| ts.iter().map(|t| self.ty(t, tparams)).collect::<Res<Vec<_>>>();
        let (n, args) = match &t.kind {
            TypeKind::Unit => return Ok(Type::Unit),
            TypeKind::List(t) => return Ok(Type::List(inner(t)?)),
            TypeKind::Opt(t) => return Ok(Type::Opt(inner(t)?)),
            TypeKind::Map(k, v) => return Ok(Type::Map(inner(k)?, inner(v)?)),
            TypeKind::Fn(ps, ret) => {
                let ret = ret.as_ref().map_or(Ok(Type::Unit), |t| self.ty(t, tparams))?;
                return Ok(Type::func(all(ps)?, ret));
            }
            TypeKind::Name(n, args) => (n, Rc::new(all(args)?)),
            TypeKind::Array(..) | TypeKind::Ref(_) | TypeKind::Mut(_) => unreachable!("only read in a service from a library"),
        };
        let builtin = match n.as_str() {
            "int" => Some(Type::Int),
            "float" => Some(Type::Float),
            "bool" => Some(Type::Bool),
            "str" => Some(Type::Str),
            "bytes" => Some(BYTES),
            "floats" => Some(FLOATS),
            _ => tparams.iter().find(|p| ***p == **n).map(|p| Type::Param(p.clone())),
        };
        let want = if builtin.is_some() { 0 } else { self.arity.get(n, t.span).copied().unwrap_or(0) };
        let ty = match (builtin, self.type_names.get(n, t.span)) {
            (Some(t), _) => t,
            (_, Some(TypeName::Struct(i))) => Type::Struct(*i, args.clone()),
            (_, Some(TypeName::Enum(i))) => Type::Enum(*i, args.clone()),
            (_, Some(_)) => return Err(Diag::new(t.span, format!("`{n}` is a service or layer, not a type"))),
            _ => {
                return Err(self.type_names.unknown(t.span, "type", n, BUILTIN_TYPES));
            }
        };
        if args.len() != want {
            let s = if want == 1 { "" } else { "s" };
            return Err(Diag::new(t.span, format!("`{n}` takes {want} type argument{s}, not {}", args.len())));
        }
        Ok(ty)
    }

    pub fn show(&self, t: &Type) -> String {
        match t {
            Type::Int => "int".into(),
            Type::Float => "float".into(),
            Type::Bool => "bool".into(),
            Type::Str => "str".into(),
            Type::Packed(Packed::Bytes) => "bytes".into(),
            Type::Packed(Packed::Floats) => "floats".into(),
            Type::Unit => "()".into(),
            Type::Never => "never".into(),
            Type::Var(_) => "_".into(),
            Type::Param(n) => n.to_string(),
            Type::List(t) => format!("[{}]", self.show(t)),
            Type::Map(k, v) => format!("[{}: {}]", self.show(k), self.show(v)),
            Type::Opt(t) if matches!(**t, Type::Fn(..)) => format!("({})?", self.show(t)),
            Type::Opt(t) => format!("{}?", self.show(t)),
            Type::Fn(ps, r) if **r == Type::Unit => format!("fn({})", self.show_all(ps)),
            Type::Fn(ps, r) => format!("fn({}) -> {}", self.show_all(ps), self.show(r)),
            Type::Struct(i, ts) => self.show_named(&self.structs[*i].0, ts),
            Type::Enum(i, ts) => self.show_named(&self.enums[*i].0, ts),
        }
    }

    fn show_all(&self, ts: &[Type]) -> String {
        ts.iter().map(|t| self.show(t)).collect::<Vec<_>>().join(", ")
    }

    fn show_named(&self, name: &str, args: &[Type]) -> String {
        if args.is_empty() {
            name.to_string()
        } else {
            format!("{name}<{}>", self.show_all(args))
        }
    }

    fn show_sig(&self, s: &Sig) -> String {
        let ps: Vec<String> = s.params.iter().map(|(n, t)| format!("{n}: {}", self.show(t))).collect();
        let ret = if s.ret == Type::Unit { String::new() } else { format!(" -> {}", self.show(&s.ret)) };
        format!("{}({}){ret}", s.name, ps.join(", "))
    }
}

/// The part of the state that belongs to one function.
#[derive(Default)]
struct Frame {
    scopes: Vec<Vec<Var>>,
    /// The type of each slot.
    slots: Vec<TypeId>,
    /// `None` outside functions, where `return` isn't allowed.
    ret: Option<Type>,
    loops: u32,
    /// Variables of the function around this one: where they are there, and the slot here.
    captures: Vec<(Loc, usize)>,
    /// Services that are provided inside this function, and those that it takes from outside.
    own: Vec<usize>,
    uses: RefCell<Vec<usize>>,
}

/// The state while checking one function body and the functions inside it.
struct Cx<'a> {
    defs: &'a Defs,
    f: Frame,
    /// The functions around `f`, outermost first.
    outer: Vec<Frame>,
    /// Services that can be used at this point.
    avail: Vec<usize>,
    tparams: Names,
    limits: Limits,
    /// Limits to check once all types are known: the type, the function and the type parameter.
    pending: RefCell<Vec<(Type, Limit, Span, String)>>,
    /// Types for JSON, with the place for the shape when a value is read.
    json: RefCell<Vec<(Type, Span, Option<Rc<OnceCell<Vec<Shape>>>>)>>,
    in_test: bool,
    /// The types that the code refers to by number, and what they turn into.
    used: RefCell<Vec<Type>>,
    types: Rc<OnceCell<Vec<ir::Kept>>>,
    /// What each type variable turned out to be.
    subst: RefCell<Vec<Option<Type>>>,
    /// Whether this statement uses a variable whose own line has a mistake.
    uses_broken: bool,
    /// Whether a mistake was found in this function.
    failed: bool,
    told: Vec<String>,
    /// The last text of SQL, if it had no other SQL put into it.
    last_sql: Option<String>,
    /// SQL for functions of the library `database`, with the type of its rows.
    queries: RefCell<Vec<(String, Span, Option<Type>)>>,
}

type Typed = (Node, Type);

const UNKNOWN_TYPE: &str = "can't tell the type of this value";

/// The variable with the shape of a type parameter. Programs can't have a name like this.
const SHAPE_OF: &str = "shape of ";

fn shape_var(name: &str) -> String {
    format!("{SHAPE_OF}{name}")
}

fn item_of(p: Packed) -> Type {
    match p {
        Packed::Bytes => Type::Int,
        Packed::Floats => Type::Float,
    }
}

/// Functions that only built-in files can call: the types of their parameters and result.
fn native(name: &str) -> Option<(Builtin, Vec<Type>, Type)> {
    Some(match name {
        "native_hash" => (Builtin::Hash, vec![Type::Str, BYTES], BYTES),
        "native_hmac" => (Builtin::Hmac, vec![BYTES, BYTES], BYTES),
        "native_same" => (Builtin::Same, vec![BYTES, BYTES], Type::Bool),
        "native_argon2" => (Builtin::Argon2, vec![Type::Str, BYTES], BYTES),
        "native_check_argon2" => (Builtin::CheckArgon2, vec![Type::Str, Type::Str], Type::Bool),
        "native_seal" => (Builtin::Seal, vec![BYTES, BYTES, BYTES], BYTES),
        "native_open" => (Builtin::Open, vec![BYTES, BYTES, BYTES], Type::opt(BYTES)),
        "native_public_key" => (Builtin::PublicKey, vec![BYTES], BYTES),
        "native_sign" => (Builtin::Sign, vec![BYTES, BYTES], BYTES),
        "native_verify" => (Builtin::Verify, vec![BYTES, BYTES, BYTES], Type::Bool),
        "native_product" => {
            let (size, turned) = (Type::Int, Type::Bool);
            (Builtin::Product, vec![FLOATS, turned.clone(), FLOATS, turned, size.clone(), size.clone(), size], FLOATS)
        }
        "native_is_letter" => (Builtin::IsLetter, vec![Type::Int], Type::Bool),
        _ => return None,
    })
}

/// The same for the library `database`.
fn native_db(name: &str, db: &Db) -> Option<(Builtin, Vec<Type>, Type)> {
    let plain = |id: u32| Type::Struct(id as usize, Rc::default());
    let result = |t: Type| Type::Enum(RESULT, Rc::new(vec![t, Type::Str]));
    let (sql, any) = (plain(db.types.sql), Type::Param("any".into()));
    let (call, params, ret) = match name {
        "native_db_insert" => (DbCall::Insert, vec![Type::Str, any], result(sql)),
        "native_db_update" => (DbCall::Update, vec![Type::Str, any], result(sql)),
        "native_db_run" => (DbCall::Run, vec![Type::Str, sql], result(plain(db.types.changes))),
        "native_db_rows" => (DbCall::Rows, vec![Type::Str, sql, Type::Int], result(plain(db.types.rows))),
        "native_db_begin" => (DbCall::Begin, vec![Type::Str], result(Type::Unit)),
        "native_db_end" => (DbCall::End, vec![Type::Str, Type::Bool], result(Type::Unit)),
        _ => return None,
    };
    Some((Builtin::Db(call, db.types), params, ret))
}

fn node(kind: Kind, span: Span) -> Node {
    Node { kind, span, ty: 0 }
}

impl Frame {
    fn find(&self, name: &str) -> Option<&Var> {
        self.scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|v| v.name == name)
    }

    /// After the mistake `told` that a variable can't be changed, goes on as if it could.
    fn make_mutable(&mut self, name: &str, told: &str) -> bool {
        let mut vars = self.scopes.iter_mut().rev().flat_map(|s| s.iter_mut().rev());
        match vars.find(|v| v.name == name) {
            Some(v) if !v.mutable && told == format!("`{name}` can't be changed") => {
                v.mutable = true;
                true
            }
            _ => false,
        }
    }
}

impl<'a> Cx<'a> {
    fn new(defs: &'a Defs, ret: Option<Type>, avail: &[usize]) -> Cx<'a> {
        let f = Frame { scopes: vec![vec![]], ret, ..Default::default() };
        Cx {
            defs,
            f,
            outer: vec![],
            avail: avail.to_vec(),
            tparams: Names::default(),
            limits: Limits::default(),
            pending: RefCell::default(),
            json: RefCell::default(),
            in_test: false,
            used: RefCell::new(vec![Type::Unit]),
            types: Rc::default(),
            subst: RefCell::default(),
            uses_broken: false,
            failed: false,
            told: vec![],
            last_sql: None,
            queries: RefCell::default(),
        }
    }

    // ---- types ----

    fn fresh(&self) -> Type {
        let mut s = self.subst.borrow_mut();
        s.push(None);
        Type::Var(s.len() - 1)
    }

    fn fresh_args(&self, names: &Names) -> Rc<Vec<Type>> {
        Rc::new(names.iter().map(|_| self.fresh()).collect())
    }

    /// New type variables for a call to a generic function.
    fn instantiate(&self, sig: &Sig, span: Span) -> Rc<Vec<Type>> {
        let args = self.fresh_args(&sig.tparams);
        for ((name, limit), t) in sig.tparams.iter().zip(sig.limits.iter()).zip(args.iter()) {
            if let Some(l) = limit.filter(|l| *l != Limit::Json) {
                let text = format!("`{}` needs `{name}: {l:?}`", sig.name);
                self.pending.borrow_mut().push((t.clone(), l, span, text));
            }
        }
        args
    }

    /// The type parameters that can be read from JSON.
    fn json_params(&self) -> Vec<Rc<str>> {
        let all = self.tparams.iter().zip(self.limits.iter());
        all.filter(|(_, l)| **l == Some(Limit::Json)).map(|(n, _)| n.clone()).collect()
    }

    /// The shapes that this function received, for a node that may need them.
    fn shape_args(&mut self, span: Span) -> Vec<Node> {
        let names = self.json_params();
        let load = |name: Rc<str>| {
            let var = self.lookup(&shape_var(&name)).expect("declared with the parameters");
            Node { ty: self.type_id(&Type::Int), ..node(Kind::Load(var.loc), span) }
        };
        names.into_iter().map(load).collect()
    }

    /// A place for the shape of a type, which is known after checking.
    fn shape_later(&self, t: &Type, span: Span) -> Rc<OnceCell<Vec<Shape>>> {
        let place = Rc::new(OnceCell::new());
        self.json.borrow_mut().push((t.clone(), span, Some(place.clone())));
        place
    }

    fn type_id(&self, t: &Type) -> TypeId {
        let mut used = self.used.borrow_mut();
        used.push(t.clone());
        used.len() as TypeId - 1
    }

    /// The code of the function that is being checked. It is complete after `finish`.
    fn func(&self, name: &str, params: usize, body: Node, ret: &Type) -> ir::Func {
        ir::Func {
            name: name.to_string(),
            slots: self.f.slots.clone(),
            params,
            captured: vec![],
            uses: vec![],
            takes_shapes: false,
            number: Cell::new(usize::MAX),
            ret: self.type_id(ret),
            body,
            types: self.types.clone(),
            in_memory: false,
            entry: Cell::new(std::ptr::null()),
        }
    }

    /// Checks what had to wait until all types were known.
    fn finish(&self) -> Res<()> {
        let simple = |t: &Type| match t {
            Type::Int => Repr::Int,
            Type::Float => Repr::Float,
            Type::Bool => Repr::Bool,
            Type::Unit => Repr::Unit,
            _ => Repr::Boxed,
        };
        let any = |t: &Type| matches!(t, Type::Param(_) | Type::Var(_) | Type::Never);
        let repr = |t: &Type| match self.resolve(t) {
            Type::Struct(i, args) => {
                let (_, fields, names) = &self.defs.structs[i];
                let fields: Vec<Type> = fields.iter().map(|(_, t)| self.resolve(&t.subst(names, &args))).collect();
                let flat = Flat::new(i, fields.iter().map(simple));
                // With other types for its parameters it can be one that lists keep in another way.
                let could = |t: &Type| any(t) || matches!(simple(t), Repr::Int | Repr::Float | Repr::Bool);
                let is_open = flat.is_none() && fields.len() <= Flat::MOST && !fields.is_empty() && fields.iter().all(could);
                (flat.map_or(Repr::Boxed, Repr::Flat), is_open)
            }
            t => (simple(&t), any(&t)),
        };
        let kept = |t: &Type| {
            let values = if let Type::Map(_, v) = self.resolve(t) { repr(&v) } else { (Repr::Boxed, false) };
            let (repr, is_open) = repr(t);
            ir::Kept { repr, is_open, values }
        };
        let _ = self.types.set(self.used.borrow().iter().map(kept).collect());
        for (t, limit, span, text) in self.pending.borrow().iter() {
            // A type that is still unknown has no values, so it can't go wrong.
            if !matches!(self.resolve(t), Type::Var(_)) && !self.allows(t, *limit) {
                return Err(Diag::new(*span, format!("{text}, but here it is `{}`", self.show(t))).help(match limit {
                    Limit::Ord => "`Ord` allows int, float, str and type parameters with a limit",
                    Limit::Num => "`Num` allows int, float and type parameters with `Num`",
                    Limit::Json => unreachable!("checked with the types for JSON"),
                }));
            }
        }
        for (t, span, place) in self.json.borrow().iter() {
            let mut shapes = Shapes { params: self.json_params(), ..Default::default() };
            let made = shapes.add(self.defs, &self.resolve(t), place.is_none());
            let d = match (made, place) {
                (Ok(_), None) => continue,
                (Ok(_), Some(place)) => {
                    let _ = place.set(shapes.out);
                    continue;
                }
                (Err(NoShape::Unknown), _) => Diag::new(*span, "can't tell which type to read here").help(match self.defs.db {
                    Some(_) => "say it, for example `let users: [User] = find(\"select * from users\")?`",
                    None => "say it, for example `let user: User = from_json(text)?`",
                }),
                (Err(NoShape::Param), _) => Diag::new(*span, "`from_json` can't read a type parameter")
                    .help("allow it with a limit: `<T: Json>`"),
                (Err(NoShape::Fn), _) => Diag::new(*span, "a function can't be turned into JSON"),
                (Err(NoShape::Key), _) => Diag::new(*span, "the keys of a map in JSON must be `str` or `int`"),
                (Err(NoShape::Large), _) => Diag::new(*span, "this type is too large for JSON"),
            };
            return Err(d);
        }
        for (text, span, row) in self.queries.borrow_mut().drain(..) {
            let is_run = row.is_none();
            let row = row.and_then(|t| self.row_fields(&self.resolve(&t)));
            self.defs.queries.borrow_mut().push((Query { text, row, is_run }, span));
        }
        Ok(())
    }

    /// The name and the fields of a type that rows are read into, if they are known.
    fn row_fields(&self, t: &Type) -> Option<(String, Vec<(String, bool)>)> {
        Some(match t {
            Type::Struct(id, args) => {
                let (_, fields, names) = &self.defs.structs[*id];
                let one = |(n, t): &(String, Type)| (n.clone(), matches!(t.subst(names, args), Type::Opt(_)));
                (self.show(t), fields.iter().map(one).collect())
            }
            Type::Map(..) | Type::Param(_) | Type::Var(_) | Type::Never => return None,
            Type::Enum(id, _) if *id == JSON => return None,
            t => (self.show(t), vec![]),
        })
    }

    fn allows(&self, t: &Type, limit: Limit) -> bool {
        match self.resolve(t) {
            Type::Int | Type::Float | Type::Never => true,
            Type::Str => limit == Limit::Ord,
            Type::Param(n) => {
                let own = self.tparams.iter().position(|p| *p == n).and_then(|i| self.limits[i]);
                own == Some(Limit::Num) || own == Some(limit)
            }
            _ => false,
        }
    }

    /// The type with every known type variable filled in.
    fn resolve(&self, t: &Type) -> Type {
        if let Type::Var(i) = t {
            let known = self.subst.borrow()[*i].clone();
            return known.map_or_else(|| t.clone(), |k| self.resolve(&k));
        }
        t.map_parts(&|t| self.resolve(t))
    }

    fn show(&self, t: &Type) -> String {
        self.defs.show(&self.resolve(t))
    }

    /// Makes two types equal by filling in type variables. False if they can't be.
    fn unify(&self, a: &Type, b: &Type) -> bool {
        let all = |xs: &[Type], ys: &[Type]| xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.unify(x, y));
        match (&self.resolve(a), &self.resolve(b)) {
            // Code that never finishes fits anywhere, and says nothing about the other type.
            (Type::Never, _) | (_, Type::Never) => true,
            (Type::Var(i), Type::Var(j)) if i == j => true,
            (Type::Var(i), t) | (t, Type::Var(i)) => {
                let ok = !t.has_var(Some(*i));
                if ok {
                    self.subst.borrow_mut()[*i] = Some(t.clone());
                }
                ok
            }
            (Type::List(x), Type::List(y)) | (Type::Opt(x), Type::Opt(y)) => self.unify(x, y),
            (Type::Map(k, v), Type::Map(l, w)) => self.unify(k, l) && self.unify(v, w),
            (Type::Fn(ps, r), Type::Fn(qs, s)) => all(ps, qs) && self.unify(r, s),
            (Type::Struct(i, xs), Type::Struct(j, ys)) | (Type::Enum(i, xs), Type::Enum(j, ys)) => {
                i == j && all(xs, ys)
            }
            (a, b) => a == b,
        }
    }

    /// The type of a value that is either an `a` or a `b`.
    fn join(&self, a: &Type, b: &Type) -> Option<Type> {
        self.unify(a, b).then(|| if *a == Type::Never { b.clone() } else { a.clone() })
    }

    fn unknown_type(&self, span: Span) -> Diag {
        Diag::new(span, UNKNOWN_TYPE)
            .help("add a type, for example `let xs: [int] = []` or `(x: int) => x + 1`")
    }

    // ---- names ----

    fn declare(&mut self, name: &str, ty: Type, mutable: bool) -> usize {
        let slot = self.f.slots.len();
        let id = self.type_id(&ty);
        self.f.slots.push(id);
        let var = Var { name: name.to_string(), ty, mutable, loc: Loc::Local(slot), broken: false };
        self.f.scopes.last_mut().expect("at least one scope").push(var);
        slot
    }

    fn has(&self, name: &str) -> bool {
        self.outer.iter().chain([&self.f]).any(|f| f.find(name).is_some())
    }

    /// Finds a variable. One from a function around this one is captured on the way.
    fn lookup(&mut self, name: &str) -> Option<Var> {
        if let Some(v) = self.f.find(name) {
            self.uses_broken |= v.broken;
            return Some(v.clone());
        }
        let (depth, mut var) =
            self.outer.iter().enumerate().rev().find_map(|(i, f)| f.find(name).map(|v| (i, v.clone())))?;
        self.uses_broken |= var.broken;
        let id = self.type_id(&var.ty);
        for f in self.outer[depth + 1..].iter_mut().chain([&mut self.f]) {
            let slot = f.slots.len();
            f.slots.push(id);
            f.captures.push((var.loc, slot));
            // A function value has its own copies, so changing them would be misleading.
            var = Var { loc: Loc::Local(slot), mutable: false, ..var };
            f.scopes[0].push(var.clone());
        }
        Some(var)
    }

    fn mismatch(&self, span: Span, want: &Type, got: &Type) -> Diag {
        let (want, got) = (self.resolve(want), self.resolve(got));
        let d = Diag::new(span, format!("expected `{}`, found `{}`", self.show(&want), self.show(&got)));
        match self.hint(&want, &got) {
            Some(h) => d.help(h),
            None => d,
        }
    }

    /// What to write to get a type from another one.
    fn hint(&self, want: &Type, got: &Type) -> Option<&'static str> {
        Some(match (want, got) {
            (Type::Opt(t), g) if self.unify(t, g) => "wrap the value: `some(...)`",
            (Type::Enum(RESULT, args), g) if !matches!(g, Type::Enum(RESULT, _)) && self.unify(&args[0], g) => {
                "wrap the value: `.Ok(...)`"
            }
            (w, Type::Opt(t)) if self.unify(t, w) => {
                "this may be `none`; use `?? default` or `match` to handle that"
            }
            (w, Type::Enum(RESULT, args)) if self.unify(&args[0], w) => {
                "this may be an error; use `match`, or `?` in a function that returns a `Result`"
            }
            (Type::Float, Type::Int) => "write `2.0` instead of `2`, or call `.to_float()`",
            (Type::Int, Type::Float) => "call `.to_int()` to drop the fraction",
            (Type::Bool, Type::Int) => "write `x != 0`",
            (Type::Bool, Type::Str) => "write `x != \"\"`",
            (Type::Bool, Type::List(_) | Type::Map(..) | Type::Packed(_)) => "write `x.len() > 0`",
            (Type::Bool, Type::Opt(_)) => "write `x.is_some()`",
            (Type::Struct(POINTER, _), Type::Int) => "write `Ptr { address: x }`",
            (Type::Int, Type::Struct(POINTER, _)) => "write `x.address`",
            (Type::Unit, _) => "to return a value, say its type: `fn name(a: int) -> int { ... }`. `main` returns nothing",
            (_, Type::Unit) => "the last expression is the result; without one, or after an `if` without `else`, there is none",
            (Type::List(_), Type::Map(..)) => "an empty list is `[]`; `[:]` is an empty map",
            (Type::Map(..), Type::List(_)) => "an empty map is `[:]`; `[]` is an empty list",
            (w, Type::Str) if self.is_sql(Some(w)) => {
                "write the SQL here, with values in `${...}`, or give the text its type: `let q: Sql = \"...\"`"
            }
            (&BYTES, Type::Str) => "write `text.to_bytes()`",
            (Type::Str, &BYTES) => "write `data.to_str()` if it is text, or `data.hex()` to show it",
            (&FLOATS, Type::List(_)) => "write `list.to_floats()`",
            (&BYTES, Type::List(_)) => "write `list.to_bytes()`",
            (Type::List(_), Type::Packed(_)) => "write `.to_list()`",
            (Type::Str, _) => "turn it into text with `str(...)` or \"${...}\"",
            _ => return None,
        })
    }

    /// An expression that must have type `want`.
    fn check(&mut self, e: &Expr, want: &Type) -> Res<Node> {
        let (n, got) = self.infer(e, Some(want))?;
        match self.unify(want, &got) {
            true => Ok(n),
            false => Err(self.mismatch(e.span, want, &got)),
        }
    }

    // ---- statements ----

    fn block(&mut self, b: &Block, want: Option<&Type>) -> Res<Typed> {
        self.f.scopes.push(vec![]);
        let r = self.stmts(b, want);
        self.f.scopes.pop();
        r
    }

    fn stmts(&mut self, b: &Block, want: Option<&Type>) -> Res<Typed> {
        let (mut n, ty) = self.stmts_inner(b, want)?;
        n.ty = self.type_id(&ty);
        Ok((n, ty))
    }

    fn stmts_inner(&mut self, b: &Block, want: Option<&Type>) -> Res<Typed> {
        let mut out = Vec::new();
        let mut never = false;
        let mut result = None;
        let mut errs: Option<Vec<Diag>> = None;
        let around = self.uses_broken;
        let mut uses_broken = around;
        for (i, s) in b.stmts.iter().enumerate() {
            let last = i + 1 == b.stmts.len();
            let before = self.place_now();
            self.uses_broken = false;
            let r = match s {
                Stmt::Expr(e) if last && !b.closed && want != Some(&Type::Unit) => self.infer(e, want).map(|(n, ty)| {
                    result = Some(ty);
                    (n, false)
                }),
                s => self.stmt(s),
            };
            match r {
                Ok((n, diverges)) => {
                    never |= diverges;
                    out.push(n);
                    if let (Stmt::Let(_), true, Some(v)) = (s, self.uses_broken, self.f.scopes.last_mut().and_then(|v| v.last_mut())) {
                        v.broken = true;
                    }
                }
                Err(d) => {
                    // Go on after the mistake, to find all of them at once.
                    self.back_to(before);
                    self.after_mistake(s, d, errs.get_or_insert_with(Vec::new));
                }
            }
            uses_broken |= self.uses_broken;
        }
        if let Some(mut errs) = errs {
            self.uses_broken = false;
            let more = errs.split_off(errs.len().min(1));
            // Without a new mistake here, this only passes on that there was one before.
            let first = errs.pop().unwrap_or_else(|| Diag { kept: true, ..Diag::new(b.span, "") });
            return Err(Diag { more, ..first });
        }
        self.uses_broken = uses_broken;
        let ends = result.is_some();
        let ty = if never { Type::Never } else { result.unwrap_or(Type::Unit) };
        Ok((node(Kind::Block(out, ends), b.span), ty))
    }

    /// Where the checker is, to go on from there after a mistake.
    fn place_now(&self) -> (usize, usize, u32, Vec<usize>, Vec<usize>) {
        (self.outer.len(), self.f.scopes.len(), self.f.loops, self.avail.clone(), self.f.own.clone())
    }

    fn back_to(&mut self, before: (usize, usize, u32, Vec<usize>, Vec<usize>)) {
        while self.outer.len() > before.0 {
            self.f = self.outer.pop().expect("just counted");
        }
        self.f.scopes.truncate(before.1);
        (self.f.loops, self.avail, self.f.own) = (before.2, before.3, before.4);
    }

    /// Declares a variable whose own line has a mistake.
    fn declare_broken(&mut self, name: &Name, mutable: bool) {
        let ty = self.fresh();
        self.declare(&name.text, ty, mutable);
        if let Some(v) = self.f.scopes.last_mut().and_then(|v| v.last_mut()) {
            v.broken = true;
        }
    }

    /// Keeps what a mistake says, unless it only follows from an earlier one.
    fn after_mistake(&mut self, s: &Stmt, mut d: Diag, errs: &mut Vec<Diag>) {
        let more = std::mem::take(&mut d.more);
        let from_block = d.kept;
        let told = d.msg.clone();
        if !d.kept {
            let follows = self.failed && (self.uses_broken || d.msg == UNKNOWN_TYPE);
            // Such as a variable that is missing in several lines.
            let once = d.msg.starts_with("unknown ") || d.msg.ends_with(" can't be changed");
            d.kept = !follows && !(once && self.told.contains(&d.msg));
            self.told.push(d.msg.clone());
        }
        errs.extend(Some(d).filter(|d| d.kept && !d.msg.is_empty()).into_iter().chain(more));
        self.failed = true;
        match s {
            Stmt::Let(l) => match l.ty.as_ref().and_then(|t| self.defs.ty(t, &self.tparams).ok()) {
                Some(ty) => drop(self.declare(&l.name.text, ty, l.mutable)),
                None => self.declare_broken(&l.name, l.mutable),
            },
            // The line can have more mistakes than this one.
            Stmt::Assign { target: Expr { kind: ExprKind::Name(n), .. }, .. } if self.f.make_mutable(n, &told) => {
                if let Err(d) = self.stmt(s) {
                    self.after_mistake(s, d, errs);
                }
            }
            // The mistake was before the body, so the body is still to be checked.
            Stmt::For { var, second, body, .. } if !from_block => {
                let before = self.place_now();
                self.f.scopes.push(vec![]);
                for name in [Some(var), second.as_ref()].into_iter().flatten() {
                    self.declare_broken(name, false);
                }
                if let Err(mut d) = self.loop_body(body) {
                    let more = std::mem::take(&mut d.more);
                    errs.extend(Some(d).filter(|d| d.kept && !d.msg.is_empty()).into_iter().chain(more));
                }
                self.back_to(before);
                self.uses_broken = false;
            }
            _ => {}
        }
    }

    fn let_value(&mut self, s: &LetStmt) -> Res<Typed> {
        if let Some(t) = &s.ty {
            let ty = self.defs.ty(t, &self.tparams)?;
            return Ok((self.check(&s.value, &ty)?, ty));
        }
        self.infer(&s.value, None)
    }

    /// Returns the code and whether it never finishes.
    fn stmt(&mut self, s: &Stmt) -> Res<(Node, bool)> {
        Ok(match s {
            Stmt::Let(l) => {
                let (n, ty) = self.let_value(l)?;
                let never = ty == Type::Never;
                let span = l.name.span;
                let slot = self.declare(&l.name.text, ty, l.mutable);
                (node(Kind::Let(slot, Box::new(n)), span), never)
            }
            Stmt::Assign { target, op, value, span } => {
                let (place, ty) = self.place(target)?;
                let value = match op {
                    None => self.check(value, &ty)?,
                    Some(op) => {
                        let (n, vt) = self.infer(value, Some(&ty))?;
                        self.binary_type(*op, &ty, &vt, *span)?;
                        n
                    }
                };
                (node(Kind::Assign(place, *op, Box::new(value)), *span), false)
            }
            Stmt::While { cond, body } => {
                let c = self.check(cond, &Type::Bool)?;
                let b = self.loop_body(body)?;
                (node(Kind::While(Box::new(c), Box::new(b)), cond.span), false)
            }
            Stmt::For { var, second, iter, body } => {
                self.f.scopes.push(vec![]);
                if let Some(s) = second.as_ref().filter(|s| s.text == var.text) {
                    return Err(Diag::new(s.span, format!("`{}` is used twice", s.text)));
                }
                let kind = match iter {
                    Iter::Range { low, high, inclusive } => {
                        if let Some(s) = second {
                            return Err(Diag::new(s.span, "a loop over a range has only one variable"));
                        }
                        let low = Box::new(self.check(low, &Type::Int)?);
                        let high = Box::new(self.check(high, &Type::Int)?);
                        let slot = self.declare(&var.text, Type::Int, false);
                        let body = Box::new(self.loop_body(body)?);
                        Kind::ForRange { slot, low, high, inclusive: *inclusive, body }
                    }
                    Iter::List(e) => {
                        let (mut list, ty) = self.infer(e, None)?;
                        match (self.resolve(&ty), second) {
                            // Nobody needs the list.
                            (_, None) if self.is_range(&list) => {
                                let Kind::CallFn(_, ends) = &mut list.kind else { unreachable!("just checked") };
                                let (high, low) = (ends.pop().map(Box::new), ends.pop().map(Box::new));
                                let (low, high) = low.zip(high).expect("it has two parameters");
                                let slot = self.declare(&var.text, Type::Int, false);
                                let body = Box::new(self.loop_body(body)?);
                                Kind::ForRange { slot, low, high, inclusive: false, body }
                            }
                            (Type::List(item), _) => {
                                // With two variables the first is the index.
                                let index = second.as_ref().map(|_| self.declare(&var.text, Type::Int, false));
                                let name = second.as_ref().unwrap_or(var);
                                let slot = self.declare(&name.text, (*item).clone(), false);
                                let body = Box::new(self.loop_body(body)?);
                                Kind::ForList { slot, index, list: Box::new(list), packed: None, body }
                            }
                            (Type::Packed(p), _) => {
                                let index = second.as_ref().map(|_| self.declare(&var.text, Type::Int, false));
                                let name = second.as_ref().unwrap_or(var);
                                let slot = self.declare(&name.text, item_of(p), false);
                                let body = Box::new(self.loop_body(body)?);
                                Kind::ForList { slot, index, list: Box::new(list), packed: Some(p), body }
                            }
                            (Type::Map(k, v), Some(second)) => {
                                let key = self.declare(&var.text, (*k).clone(), false);
                                let value = self.declare(&second.text, (*v).clone(), false);
                                let body = Box::new(self.loop_body(body)?);
                                Kind::ForMap { key, value, map: Box::new(list), body }
                            }
                            (Type::Var(_), _) => return Err(self.unknown_type(e.span)),
                            (t, _) => {
                                let d = Diag::new(e.span, format!("can't loop over `{}`", self.show(&t)));
                                return Err(match t {
                                    Type::Map(..) => d.help("write `for key, value in ...`, or loop over `.keys()`"),
                                    _ => d.help("loop over a list, a map, or a range like `0..10`"),
                                });
                            }
                        }
                    }
                };
                self.f.scopes.pop();
                (node(kind, var.span), false)
            }
            Stmt::Assert { cond, span } => {
                let c = self.check(cond, &Type::Bool)?;
                (node(Kind::Assert(Box::new(c)), *span), false)
            }
            Stmt::Expr(e) => {
                let (n, ty) = self.discard(e)?;
                (n, ty == Type::Never)
            }
        })
    }

    /// An expression whose value isn't used. Branches may then have different types.
    fn discard(&mut self, e: &Expr) -> Res<Typed> {
        match &e.kind {
            ExprKind::If(..) | ExprKind::Match(..) | ExprKind::Block(_) | ExprKind::Provide(..) => {
                self.infer(e, Some(&Type::Unit))
            }
            _ => {
                let (n, ty) = self.infer(e, None)?;
                // A line like `xs.sort()` looks as if it did something.
                let fault = match &n.kind {
                    Kind::Method(m, ..) if !m.calls() => "gives a new value and changes nothing",
                    Kind::Binary(op, ..) if !matches!(op, BinOp::And | BinOp::Or | BinOp::Coalesce) => "only works out a value",
                    _ => return Ok((n, ty)),
                };
                Err(Diag::new(e.span, format!("this {fault}, and the value isn't used"))
                    .help("store it, like `x = ...`, or add `-> type` to the function if this is its result"))
            }
        }
    }

    fn loop_body(&mut self, b: &Block) -> Res<Node> {
        self.f.loops += 1;
        // After an error, `self.f` can be the frame of a function value inside. It isn't used any more then.
        let (body, _) = self.block(b, Some(&Type::Unit))?;
        self.f.loops -= 1;
        Ok(body)
    }

    fn place(&mut self, e: &Expr) -> Res<(Place, Type)> {
        match &e.kind {
            ExprKind::Name(n) => {
                let Some(var) = self.lookup(n) else {
                    let d = self.unknown_name(e.span, n);
                    let first = format!("write `let mut {n} = ...` the first time");
                    return Err(if d.help.is_none() { d.help(first) } else { d });
                };
                if !var.mutable {
                    let changeable = |f: &Frame| f.scopes.iter().flatten().any(|v| v.name == *n && v.mutable);
                    if self.outer.iter().any(changeable) {
                        return Err(Diag::new(e.span, format!("`{n}` can't be changed from inside a function value"))
                            .help("it works on its own copy; return the new value instead"));
                    }
                    return Err(Diag::new(e.span, format!("`{n}` can't be changed"))
                        .help(format!("declare it with `let mut {n}`")));
                }
                Ok((Place { root: var.loc, steps: vec![], span: e.span, ty: self.type_id(&var.ty) }, var.ty.clone()))
            }
            ExprKind::Field(inner, f) => {
                let (mut place, ty) = self.place(inner)?;
                let (i, ty) = self.field(&ty, f)?;
                place.steps.push(Step::Field(i, place.ty));
                place.ty = self.type_id(&ty);
                place.span = e.span;
                Ok((place, ty))
            }
            ExprKind::Index(inner, i) => {
                let (mut place, ty) = self.place(inner)?;
                let (i, item) = self.index(inner.span, &ty, i)?;
                place.ty = self.type_id(&item);
                place.steps.push(match self.resolve(&ty) {
                    Type::Map(..) => Step::Key(i),
                    Type::Packed(p) => Step::Item(p, i),
                    _ => Step::Index(i),
                });
                place.span = e.span;
                Ok((place, item))
            }
            _ => Err(Diag::new(e.span, "this can't be changed").help("only variables, fields and list items can")),
        }
    }

    /// The index expression and the type of the item it finds.
    fn index(&mut self, at: Span, ty: &Type, i: &Expr) -> Res<Typed> {
        match self.resolve(ty) {
            Type::List(item) => Ok((self.check(i, &Type::Int)?, (*item).clone())),
            Type::Map(k, v) => Ok((self.check(i, &k)?, (*v).clone())),
            Type::Packed(p) => Ok((self.check(i, &Type::Int)?, item_of(p))),
            Type::Var(_) => Err(self.unknown_type(at)),
            t => {
                let d = Diag::new(at, format!("can't index `{}`", self.show(&t)));
                Err(match t {
                    Type::Str => d.help("get a list of characters with `.chars()`, or a part with `.slice(from, to)`"),
                    Type::Opt(_) => d.help("this may be `none`; use `?? default` or `match` first"),
                    Type::Unit => d.help("`{}` is an empty block; an empty map is `let mut m: [str: int] = [:]`"),
                    _ => d,
                })
            }
        }
    }

    fn field(&self, ty: &Type, f: &Name) -> Res<(usize, Type)> {
        let ty = &self.resolve(ty);
        if let Type::Var(_) = ty {
            return Err(self.unknown_type(f.span));
        }
        let Type::Struct(id, args) = ty else {
            let d = Diag::new(f.span, format!("`{}` has no field `{}`", self.show(ty), f.text));
            return Err(match (ty, method_habit(&f.text)) {
                (Type::Opt(_), _) => d.help("this may be `none`; use `?? default` or `match` first"),
                _ if methods_of(ty).split(' ').any(|m| m == f.text) => d.help(format!("write `x.{}()`", f.text)),
                (_, Some(h)) => d.help(h),
                _ => d,
            });
        };
        let (name, fields, names) = &self.defs.structs[*id];
        match fields.iter().position(|x| x.0 == f.text) {
            Some(i) => Ok((i, fields[i].1.subst(names, args))),
            None => {
                let mut d = Diag::new(f.span, format!("`{name}` has no field `{}`", f.text));
                d.help = closest(&f.text, fields.iter().map(|x| x.0.as_str()));
                Err(d)
            }
        }
    }

    /// How to sort a list of structs: by a field that has an order.
    fn sort_part(&self, list: &Type) -> Option<String> {
        let Type::List(item) = list else { return None };
        let Type::Struct(id, _) = self.resolve(item) else { return None };
        let fields = &self.defs.structs[id].1;
        let number = fields.iter().find(|f| matches!(f.1, Type::Int | Type::Float));
        let (part, _) = number.or_else(|| fields.iter().find(|f| f.1 == Type::Str))?;
        let down = match number {
            Some(_) => format!("; `x => -x.{part}` puts the largest first"),
            None => String::new(),
        };
        Some(format!("sort by a part: `list.sort_by(x => x.{part})`{down}"))
    }

    fn unknown_name(&self, span: Span, n: &str) -> Diag {
        let vars = self.outer.iter().chain([&self.f]).flat_map(|f| f.scopes.iter().flatten()).map(|v| v.name.as_str());
        if let Some((name, ..)) = self.defs.enums.iter().find(|(_, variants, _)| variants.iter().any(|v| v.0 == n)) {
            return Diag::new(span, format!("unknown name `{n}`")).help(format!("write `{name}.{n}`"));
        }
        // Such as `input` for a variable `inputs`, although `input` is also something in other languages.
        let near = |v: &&str| v.len().abs_diff(n.len()) == 1 && (v.starts_with(n) || n.starts_with(*v));
        if let Some(v) = vars.clone().find(near) {
            return Diag::new(span, format!("unknown name `{n}`")).help(format!("did you mean `{v}`?"));
        }
        unknown(span, "name", n, vars.chain(self.defs.fn_names.names(span)))
    }

    // ---- SQL ----

    fn is_sql(&self, t: Option<&Type>) -> bool {
        matches!((t, &self.defs.db), (Some(Type::Struct(id, _)), Some(db)) if *id == db.types.sql as usize)
    }

    /// A text where SQL is expected. Its values are kept apart from the SQL around them.
    fn sql(&mut self, pieces: &[StrPiece], span: Span) -> Res<Typed> {
        let types = self.defs.db.as_ref().expect("there is a type for SQL").types;
        let ty = self.type_id(&Type::Str);
        let part = |s: &str| Node { ty, ..node(Kind::Str(Text::from(s)), span) };
        // SQL, a value, SQL, a value and so on.
        let mut out = Vec::new();
        let mut text = String::new();
        let mut is_whole = true;
        for p in pieces {
            let e = match p {
                StrPiece::Lit(s) => {
                    text.push_str(s);
                    if database::has_place(s) {
                        return Err(Diag::new(span, "a `?` isn't needed for values")
                            .help("write the value itself: `where id = ${id}`. It is passed safely"));
                    }
                    out.push(part(s));
                    continue;
                }
                StrPiece::Expr(e) => e,
            };
            if out.len() % 2 == 0 {
                out.push(part(""));
            }
            match database::ends_inside(&text) {
                Inside::Nothing => {}
                Inside::Note => return Err(Diag::new(e.span, "this value is in a note of the SQL")),
                Inside::Quotes(_) => {
                    return Err(Diag::new(e.span, "a value in SQL needs no quotes around it").help(
                        "write `where name = ${name}`, and to put something around it `like '%' || ${part} || '%'`",
                    ));
                }
            }
            let (x, t) = self.infer(e, None)?;
            let t = self.resolve(&t);
            if self.is_sql(Some(&t)) {
                is_whole = false;
            } else if matches!(t, Type::Unit | Type::Enum(RESULT, _)) {
                return Err(Diag::new(e.span, format!("a value in SQL can't be a `{}`", self.show(&t)))
                    .help("take the value out first: `let id = work()?`"));
            } else {
                self.json.borrow_mut().push((t.clone(), e.span, None));
                let inner = if let Type::Opt(t) = &t { t } else { &t };
                text.push_str(database::place(&text, matches!(inner, Type::List(_) | &FLOATS)));
            }
            out.push(x);
        }
        if out.len() % 2 == 0 {
            out.push(part(""));
        }
        if database::changes_tables(&text) {
            self.defs.unseen_tables.update(|n| n + 1);
        }
        self.last_sql = is_whole.then_some(text);
        let kind = Kind::CallBuiltin(Builtin::Db(DbCall::PutTogether, types), out);
        let ty = Type::Struct(types.sql as usize, Rc::default());
        Ok((Node { ty: self.type_id(&ty), ..node(kind, span) }, ty))
    }

    /// Remembers the SQL in the first argument of a call to the library `database`. `row` is the type
    /// of its rows.
    fn note_sql(&mut self, args: &[Expr], row: Option<Type>) {
        if let (Some(text), Some(Expr { kind: ExprKind::Str(_), span })) = (self.last_sql.take(), args.first()) {
            if database::changes_tables(&text) {
                self.defs.unseen_tables.update(|n| n - 1);
            }
            self.queries.borrow_mut().push((text, *span, row));
        }
    }

    // ---- expressions ----

    fn infer(&mut self, e: &Expr, want: Option<&Type>) -> Res<Typed> {
        let (mut n, ty) = self.infer_inner(e, want)?;
        n.ty = self.type_id(&ty);
        Ok((n, ty))
    }

    fn infer_inner(&mut self, e: &Expr, want: Option<&Type>) -> Res<Typed> {
        let span = e.span;
        let want = want.map(|t| self.resolve(t));
        let want = want.as_ref();
        let (kind, ty) = match &e.kind {
            ExprKind::Int(n) => (Kind::Int(*n), Type::Int),
            ExprKind::Float(n) => (Kind::Float(*n), Type::Float),
            ExprKind::Bool(b) => (Kind::Bool(*b), Type::Bool),
            ExprKind::Unit => (Kind::Unit, Type::Unit),
            ExprKind::None => (Kind::None, Type::opt(self.fresh())),
            ExprKind::Str(pieces) if self.is_sql(want) => return self.sql(pieces, span),
            ExprKind::Str(pieces) => match pieces.as_slice() {
                [StrPiece::Lit(s)] => (Kind::Str(Text::from(s.as_str())), Type::Str),
                _ => {
                    let mut out = Vec::new();
                    for p in pieces {
                        out.push(match p {
                            StrPiece::Lit(s) => node(Kind::Str(Text::from(s.as_str())), span),
                            StrPiece::Expr(e) => self.infer(e, None)?.0,
                        });
                    }
                    (Kind::Interp(out), Type::Str)
                }
            },
            ExprKind::Name(n) => match self.lookup(n) {
                Some(v) => (Kind::Load(v.loc), v.ty.clone()),
                None if self.defs.fn_names.has(n, span) => {
                    let id = *self.defs.fn_names.get(n, span).expect("just checked");
                    let sig = &self.defs.fns[id];
                    // The function value keeps the services that are available here.
                    self.need(&sig.needs, &format!("`{n}`"), span)?;
                    if sig.limits.contains(&Some(Limit::Json)) {
                        return Err(Diag::new(span, format!("`{n}` reads JSON of any type, so it can't be a value itself"))
                            .help(format!("wrap it: `x => {n}(x)`")));
                    }
                    let args = self.instantiate(sig, span);
                    let params = sig.params.iter().map(|p| p.1.subst(&sig.tparams, &args)).collect();
                    (Kind::FnValue(id), Type::func(params, sig.ret.subst(&sig.tparams, &args)))
                }
                None if BUILTIN_FNS.contains(&n.as_str()) => {
                    return Err(Diag::new(span, format!("`{n}` is a built-in function"))
                        .help(format!("call it, `{n}(...)`, or wrap it: `x => {n}(x)`")))
                }
                None if self.defs.type_names.has(n, span) => {
                    return Err(Diag::new(span, format!("`{n}` is not a value")))
                }
                None => {
                    let d = self.unknown_name(span, n);
                    let elsewhere = "a variable exists only in the function or test that makes it; pass it on as a parameter, or make it here";
                    let variable = d.help.is_none() && n.starts_with(|c: char| c.is_lowercase());
                    return Err(if variable { d.help(elsewhere) } else { d });
                }
            },
            ExprKind::DotVariant(v) => return self.dot_variant(v, &[], span, want),
            ExprKind::List(items) => {
                let ty = match want {
                    Some(Type::List(t)) => (**t).clone(),
                    _ => self.fresh(),
                };
                let out = items.iter().map(|item| self.check(item, &ty)).collect::<Res<_>>()?;
                (Kind::List(out), Type::list(ty))
            }
            ExprKind::Map(pairs) => {
                let (k, v) = match want {
                    Some(Type::Map(k, v)) => ((**k).clone(), (**v).clone()),
                    _ => (self.fresh(), self.fresh()),
                };
                let mut out = Vec::new();
                for (key, value) in pairs {
                    out.push((self.check(key, &k)?, self.check(value, &v)?));
                }
                (Kind::Map(out), Type::Map(Rc::new(k), Rc::new(v)))
            }
            ExprKind::Lambda(params, body) => return self.lambda(params, body, span, want),
            ExprKind::StructLit(name, fields, base) => self.struct_lit(name, fields, base.as_deref(), want)?,
            ExprKind::Field(inner, f) => {
                if let ExprKind::Name(n) = &inner.kind {
                    if !self.has(n) {
                        match self.defs.type_names.get(n, span) {
                            Some(TypeName::Enum(id)) => return self.variant(*id, f, &[], span, want),
                            Some(TypeName::Service(_)) => {
                                return Err(Diag::new(span, format!("`{n}.{}` must be called", f.text))
                                    .help(format!("write `{n}.{}(...)`", f.text)))
                            }
                            _ => {}
                        }
                    }
                }
                let (n, t) = self.infer(inner, None)?;
                let (i, ty) = self.field(&t, f)?;
                (Kind::Field(Box::new(n), i), ty)
            }
            ExprKind::Index(inner, i) => {
                let (n, t) = self.infer(inner, None)?;
                let (i, item) = self.index(inner.span, &t, i)?;
                let (n, i) = (Box::new(n), Box::new(i));
                let kind = match self.resolve(&t) {
                    Type::Map(..) => Kind::Key(n, i),
                    Type::Packed(p) => Kind::Item(p, n, i),
                    _ => Kind::Index(n, i),
                };
                (kind, item)
            }
            ExprKind::Call(callee, args) => return self.call(callee, args, span, want),
            ExprKind::Mut(_) => {
                return Err(Diag::new(span, "`mut` here is only for functions from libraries that change a value")
                    .help("a function of Fire returns what it changes: `x = f(x)`"));
            }
            ExprKind::Not(x) => (Kind::Not(Box::new(self.check(x, &Type::Bool)?)), Type::Bool),
            ExprKind::Neg(x) => {
                let (n, t) = self.infer(x, None)?;
                let t = self.resolve(&t);
                if !self.allows(&t, Limit::Num) {
                    return Err(Diag::new(x.span, format!("can't negate `{}`", self.show(&t))));
                }
                (Kind::Neg(Box::new(n)), t)
            }
            ExprKind::Binary(op, l, r) => {
                let (ln, lt) = self.infer(l, None)?;
                let lt = self.resolve(&lt);
                let hint = match (op, &lt) {
                    (BinOp::Coalesce, Type::Opt(t)) => Some((**t).clone()),
                    _ => Some(lt.clone()),
                };
                let (rn, rt) = self.infer(r, hint.as_ref())?;
                let ty = self.binary_type(*op, &lt, &rt, span)?;
                (Kind::Binary(*op, Box::new(ln), Box::new(rn)), ty)
            }
            ExprKind::Try(x) => {
                let (n, t) = self.infer(x, None)?;
                let inner = self.fresh();
                if let Type::Enum(RESULT, args) = self.resolve(&t) {
                    let ret = Type::Enum(RESULT, Rc::new(vec![self.fresh(), args[1].clone()]));
                    if !self.f.ret.as_ref().is_some_and(|r| self.unify(r, &ret)) {
                        let want = self.show(&args[1]);
                        return Err(Diag::new(span, format!("`?` here needs a function that returns `Result<_, {want}>`"))
                            .help("use `match` to handle the error here"));
                    }
                    return Ok((node(Kind::Try(Box::new(n)), span), args[0].clone()));
                }
                if !self.unify(&t, &Type::opt(inner.clone())) {
                    return Err(Diag::new(x.span, format!("`?` needs an optional value or a `Result`, found `{}`", self.show(&t))));
                }
                let ret_ok = self.f.ret.as_ref().is_some_and(|r| self.unify(r, &Type::opt(self.fresh())));
                if !ret_ok {
                    return Err(Diag::new(span, "`?` only works in a function that returns an optional value")
                        .help("use `?? default` or `match` here"));
                }
                (Kind::Try(Box::new(n)), inner)
            }
            ExprKind::If(cond, then, other) => {
                let c = Box::new(self.check(cond, &Type::Bool)?);
                let Some(other) = other else {
                    let (t, _) = self.block(then, Some(&Type::Unit))?;
                    return Ok((node(Kind::If(c, Box::new(t), None), span), Type::Unit));
                };
                let (t, tt) = self.block(then, want)?;
                let hint = want.cloned().or(Some(tt.clone()).filter(|t| !matches!(t, Type::Never | Type::Unit)));
                let (o, ot) = self.infer(other, hint.as_ref())?;
                let ty = self.join(&tt, &ot).ok_or_else(|| {
                    let (a, b) = (self.show(&tt), self.show(&ot));
                    Diag::new(span, format!("the branches of this `if` have different types: `{a}` and `{b}`"))
                })?;
                (Kind::If(c, Box::new(t), Some(Box::new(o))), ty)
            }
            ExprKind::Match(subject, arms) => return self.match_expr(subject, arms, span, want),
            ExprKind::Block(b) => return self.block(b, want),
            ExprKind::Provide(layers, body) => return self.provide(layers, body, span, want),
            ExprKind::Return(value) => {
                let Some(ret) = self.f.ret.clone() else {
                    return Err(Diag::new(span, "`return` only works inside a function"));
                };
                let n = match value {
                    Some(v) => Some(Box::new(self.check(v, &ret)?)),
                    None if self.unify(&ret, &Type::Unit) => None,
                    None => return Err(Diag::new(span, format!("this must return `{}`", self.show(&ret)))),
                };
                (Kind::Return(n), Type::Never)
            }
            ExprKind::Break | ExprKind::Continue => {
                let is_break = matches!(e.kind, ExprKind::Break);
                if self.f.loops == 0 {
                    let word = if is_break { "break" } else { "continue" };
                    return Err(Diag::new(span, format!("`{word}` only works inside a loop")));
                }
                (if is_break { Kind::Break } else { Kind::Continue }, Type::Never)
            }
        };
        Ok((node(kind, span), ty))
    }

    fn binary_type(&self, op: BinOp, l: &Type, r: &Type, span: Span) -> Res<Type> {
        let show = |t: &Type| self.show(t);
        if op == BinOp::Coalesce {
            let inner = self.fresh();
            if *l == Type::Never {
                return Ok(r.clone());
            }
            if !self.unify(l, &Type::opt(inner.clone())) {
                let d = Diag::new(span, format!("the left side of `??` is `{}`, which is never `none`", show(l)));
                return Err(match self.resolve(l) {
                    Type::Enum(RESULT, _) => d.help(
                        "it may be an error: write `x?` to pass that on, or `match x { .Ok(v) => v, .Err(why) => other }`",
                    ),
                    _ => d,
                });
            }
            return self.join(&inner, r).ok_or_else(|| self.mismatch(span, &inner, r));
        }
        let (l, r) = (&self.resolve(l), &self.resolve(r));
        let Some(t) = self.join(l, r) else {
            let d = Diag::new(span, format!("can't use `{}` on `{}` and `{}`", op.text(), show(l), show(r)));
            return Err(match (op, l, r) {
                (_, Type::Int, Type::Float) | (_, Type::Float, Type::Int) => {
                    d.help("convert one side with `.to_float()` or `.to_int()`")
                }
                (_, &BYTES, Type::Str) | (_, Type::Str, &BYTES) => d.help("turn the text into bytes with `.to_bytes()`"),
                (BinOp::Add, Type::Str, _) | (BinOp::Add, _, Type::Str) => {
                    d.help("build text with \"${...}\" or convert with `str(...)`")
                }
                (_, Type::Opt(_), _) | (_, _, Type::Opt(_)) => d.help("this may be `none`; use `?? default` or `match` first"),
                (BinOp::Mul, Type::Str, Type::Int) => d.help("write `text.repeat(3)`"),
                (BinOp::Mul, Type::List(_), Type::Int) => d.help("write `[0].repeat(3)`"),
                (BinOp::Rem, Type::Str, _) => d.help("put values in a text like this: `\"n is ${n}\"`"),
                _ => d,
            });
        };
        let t = self.resolve(&t);
        if matches!(t, Type::Var(_)) && !matches!(op, BinOp::Eq | BinOp::Ne | BinOp::And | BinOp::Or) {
            return Err(self.unknown_type(span));
        }
        let ok = match op {
            BinOp::Add => self.allows(&t, Limit::Num) || matches!(t, Type::Str | Type::List(_) | Type::Packed(_)),
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => self.allows(&t, Limit::Num),
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr | BinOp::ShrZero => t == Type::Int,
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => self.allows(&t, Limit::Ord),
            BinOp::And | BinOp::Or => self.unify(&t, &Type::Bool),
            BinOp::Eq | BinOp::Ne | BinOp::Coalesce => true,
        };
        if !ok && t != Type::Never {
            let d = Diag::new(span, format!("can't use `{}` on `{}`", op.text(), show(&t)));
            let limit = if op.is_comparison() { "Ord" } else { "Num" };
            return Err(match &t {
                Type::Bool if op.is_bits() => d.help("for `bool` write `&&`, `||` and `!=`"),
                _ if op.is_bits() => d.help("bits are only in `int`"),
                Type::Param(n) => d.help(format!("give the type parameter a limit: `<{n}: {limit}>`")),
                _ => d,
            });
        }
        Ok(if op.is_comparison() { Type::Bool } else { t })
    }

    /// `base` gives the fields that aren't written, as in `User { ..old, age: 3 }`.
    fn struct_lit(
        &mut self,
        name: &Name,
        fields: &[(Name, Expr)],
        base: Option<&Expr>,
        want: Option<&Type>,
    ) -> Res<(Kind, Type)> {
        let id = match self.defs.type_names.get(&name.text, name.span) {
            Some(TypeName::Struct(i)) => *i,
            Some(_) => return Err(Diag::new(name.span, format!("`{}` is not a struct", name.text))),
            None => {
                let names = self.defs.structs.iter().map(|s| s.0.as_str());
                return Err(unknown(name.span, "struct", &name.text, names));
            }
        };
        let args = match want {
            Some(Type::Struct(i, args)) if *i == id => args.clone(),
            _ => self.fresh_args(&self.defs.structs[id].2),
        };
        let ty = Type::Struct(id, args);
        let base = match base {
            Some(b) => Some((self.check(b, &ty)?, self.declare("old value", ty.clone(), false))),
            None => None,
        };
        let mut out: Vec<(usize, Node)> = Vec::new();
        for (f, value) in fields {
            let (i, ty) = self.field(&ty, f)?;
            if out.iter().any(|o| o.0 == i) {
                return Err(Diag::new(f.span, format!("`{}` is set twice", f.text)));
            }
            out.push((i, self.check(value, &ty)?));
        }
        let all = &self.defs.structs[id].1;
        if let Some((b, slot)) = base {
            if out.len() == all.len() {
                return Err(Diag::new(name.span, "every field is set here, so `..` does nothing").help("remove it"));
            }
            for (i, f) in all.iter().enumerate() {
                if !out.iter().any(|o| o.0 == i) {
                    let old = Node { ty: self.type_id(&ty), ..node(Kind::Load(Loc::Local(slot)), b.span) };
                    let field = match &ty {
                        Type::Struct(_, args) => f.1.subst(&self.defs.structs[id].2, args),
                        _ => unreachable!("made above"),
                    };
                    out.push((i, Node { ty: self.type_id(&field), ..node(Kind::Field(Box::new(old), i), b.span) }));
                }
            }
            let make = Node { ty: self.type_id(&ty), ..node(Kind::Struct(id, out), name.span) };
            let keep = Kind::Let(slot, Box::new(b));
            return Ok((Kind::Block(vec![node(keep, name.span), make], true), ty));
        }
        let missing: Vec<String> = (0..all.len())
            .filter(|i| !out.iter().any(|o| o.0 == *i))
            .map(|i| format!("`{}`", all[i].0))
            .collect();
        if !missing.is_empty() {
            return Err(Diag::new(name.span, format!("missing {}", missing.join(", "))));
        }
        Ok((Kind::Struct(id, out), ty))
    }

    fn args(&mut self, name: &str, params: &[(String, Type)], args: &[Expr], span: Span) -> Res<Vec<Node>> {
        self.arity(name, params, args.len(), span)?;
        params.iter().zip(args).map(|((_, t), a)| self.check(a, t)).collect()
    }

    fn arity(&self, name: &str, params: &[(String, Type)], got: usize, span: Span) -> Res<()> {
        if params.len() == got {
            return Ok(());
        }
        let s = if params.len() == 1 { "" } else { "s" };
        let list: Vec<String> = params.iter().map(|(n, t)| format!("{n}: {}", self.show(t))).collect();
        Err(Diag::new(span, format!("`{name}` takes {} argument{s}, not {got}", params.len()))
            .help(match (name, got) {
                ("print", 0) => "write `print(\"\")` for an empty line".to_string(),
                ("print", _) => "it prints one value: `print(\"${a} ${b}\")`".to_string(),
                (_, 2) if self.is_sql(params.first().map(|p| &p.1)) && params.len() == 1 => {
                    "the values are part of the text: `where id = ${id}`. They are passed safely".to_string()
                }
                ("range", 1) => "write `for i in 0..n { ... }`, or `range(0, n)` for a list".to_string(),
                _ => format!("it is declared as `{name}({})`", list.join(", ")),
            }))
    }

    fn lambda(&mut self, params: &[(Name, Option<TypeExpr>)], body: &Expr, span: Span, want: Option<&Type>) -> Res<Typed> {
        let (hints, ret) = match want {
            Some(Type::Fn(ps, r)) => {
                if ps.len() != params.len() {
                    let s = if ps.len() == 1 { "" } else { "s" };
                    return Err(Diag::new(span, format!("this function should take {} parameter{s}, not {}", ps.len(), params.len())));
                }
                ((**ps).clone(), (**r).clone())
            }
            _ => (params.iter().map(|_| self.fresh()).collect(), self.fresh()),
        };
        let frame = Frame { scopes: vec![vec![]], ret: Some(ret.clone()), ..Default::default() };
        self.outer.push(std::mem::replace(&mut self.f, frame));
        for ((name, ty), hint) in params.iter().zip(&hints) {
            if self.f.find(&name.text).is_some_and(|_| name.text != "_") {
                return Err(Diag::new(name.span, format!("`{}` is used twice", name.text)));
            }
            if let Some(t) = ty {
                let ty = self.defs.ty(t, &self.tparams)?;
                if !self.unify(hint, &ty) {
                    return Err(self.mismatch(t.span, hint, &ty));
                }
            }
            self.declare(&name.text, hint.clone(), false);
        }
        let code = if self.resolve(&ret) == Type::Unit {
            let (n, _) = self.discard(body)?;
            node(Kind::Block(vec![n], false), body.span)
        } else {
            self.check(body, &ret)?
        };
        let mut func = self.func("function value", params.len(), code, &ret);
        func.captured = self.f.captures.iter().map(|c| c.1).collect();
        let outer = self.outer.pop().expect("pushed above");
        let f = std::mem::replace(&mut self.f, outer);
        func.takes_shapes = f.scopes[0].iter().any(|v| v.name.starts_with(SHAPE_OF));
        func.uses = f.uses.take();
        self.note_use(&func.uses);
        let func = Rc::new(func);
        self.defs.lambdas.borrow_mut().push(func.clone());
        Ok((node(Kind::Lambda(func, f.captures), span), Type::func(hints, ret)))
    }

    /// Remembers services that the current function takes from outside.
    fn note_use(&self, services: &[usize]) {
        let mut uses = self.f.uses.borrow_mut();
        for s in services {
            if !self.f.own.contains(s) && !uses.contains(s) {
                uses.push(*s);
            }
        }
    }

    fn need(&self, services: &[usize], who: &str, span: Span) -> Res<()> {
        let Some(s) = services.iter().find(|s| !self.avail.contains(s)) else {
            self.note_use(services);
            return Ok(());
        };
        let name = &self.defs.services[*s].name;
        if self.defs.libraries.contains_key(s) {
            return Err(Diag::new(span, format!("{who} needs `{name}`, which isn't available here")).help(match self.in_test {
                true => format!("wrap this in `provide {{ {name} }} {{ ... }}` to use the library itself"),
                false => format!("add `needs {{ {name} }}` to this function and the ones that call it, up to `main`"),
            }));
        }
        let layer = self.defs.layers.iter().find(|l| l.service == *s);
        let example = layer.map_or("a layer for it".to_string(), |l| format!("`provide {{ {} }} {{ ... }}`", l.name));
        let in_fn = if self.f.ret.is_some() && !self.in_test { format!("add `needs {{ {name} }}` to this function, or ") } else { String::new() };
        Err(Diag::new(span, format!("{who} needs the service `{name}`, which isn't available here"))
            .help(format!("{in_fn}wrap this in {example}")))
    }

    fn variant(&mut self, id: usize, v: &Name, args: &[Expr], span: Span, want: Option<&Type>) -> Res<Typed> {
        let targs = match want {
            Some(Type::Enum(i, targs)) if *i == id => targs.clone(),
            _ => self.fresh_args(&self.defs.enums[id].2),
        };
        let (i, tys) = self.find_variant(id, v, &targs)?;
        if tys.len() != args.len() {
            let s = if tys.len() == 1 { "" } else { "s" };
            return Err(Diag::new(span, format!("`{}` holds {} value{s}, not {}", v.text, tys.len(), args.len())));
        }
        let args = tys.iter().zip(args).map(|(t, a)| self.check(a, t)).collect::<Res<_>>()?;
        Ok((node(Kind::Variant(id, i, args), span), Type::Enum(id, targs)))
    }

    fn find_variant(&self, id: usize, v: &Name, args: &[Type]) -> Res<(usize, Vec<Type>)> {
        let (name, variants, _) = &self.defs.enums[id];
        match variants.iter().position(|x| x.0 == v.text) {
            Some(i) => Ok((i, self.defs.variant_types(id, i, args))),
            None => {
                let mut d = Diag::new(v.span, format!("`{name}` has no variant `{}`", v.text));
                d.help = closest(&v.text, variants.iter().map(|x| x.0.as_str()));
                Err(d)
            }
        }
    }

    fn dot_variant(&mut self, v: &Name, args: &[Expr], span: Span, want: Option<&Type>) -> Res<Typed> {
        match want {
            Some(Type::Enum(id, _)) => self.variant(*id, v, args, span, want),
            _ => Err(Diag::new(span, format!("can't tell which enum `.{}` belongs to", v.text)).help(match v.text.as_str() {
                "some" | "Some" | "None" if !self.defs.enums.iter().any(|(_, variants, _)| variants.iter().any(|x| x.0 == v.text)) => {
                    habit(".none").unwrap_or_default().to_string()
                }
                name => format!("write the enum's name first, like `Shape.{name}`"),
            })),
        }
    }

    /// Calls a function value.
    fn call_value(&mut self, f: Node, ty: &Type, args: &[Expr], span: Span) -> Res<Typed> {
        match self.resolve(ty) {
            Type::Fn(ps, ret) => {
                let params: Vec<_> = ps.iter().map(|t| ("_".to_string(), t.clone())).collect();
                let args = self.args("this function", &params, args, span)?;
                Ok((node(Kind::CallValue(Box::new(f), args), span), (*ret).clone()))
            }
            Type::Var(_) => Err(self.unknown_type(f.span)),
            _ => Err(Diag::new(f.span, "this isn't a function")),
        }
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], span: Span, want: Option<&Type>) -> Res<Typed> {
        match &callee.kind {
            ExprKind::DotVariant(v) => self.dot_variant(v, args, span, want),
            ExprKind::Name(n) if !self.has(n) => self.call_named(n, args, callee.span, span, want),
            ExprKind::Field(recv, m) => {
                if let ExprKind::Name(n) = &recv.kind {
                    if !self.has(n) {
                        match self.defs.type_names.get(n, span) {
                            Some(TypeName::Enum(id)) => return self.variant(*id, m, args, span, want),
                            Some(TypeName::Service(id)) => return self.call_service(*id, m, args, span),
                            _ => {}
                        }
                    }
                }
                self.call_method(recv, m, args, span)
            }
            _ => {
                let (f, ty) = self.infer(callee, None)?;
                self.call_value(f, &ty, args, span)
            }
        }
    }

    fn call_named(&mut self, n: &str, args: &[Expr], at: Span, span: Span, want: Option<&Type>) -> Res<Typed> {
        if n == "some" {
            let hint = match want {
                Some(Type::Opt(t)) => Some((**t).clone()),
                _ => None,
            };
            let [arg] = args else {
                return Err(Diag::new(span, format!("`some` takes 1 argument, not {}", args.len())));
            };
            let (x, t) = self.infer(arg, hint.as_ref())?;
            return Ok((node(Kind::Some(Box::new(x)), span), Type::opt(t)));
        }
        let text = [("text".to_string(), Type::Str)];
        if n == "from_json" {
            let ty = self.fresh();
            let x = self.args(n, &text, args, span)?.remove(0);
            let kind = Kind::FromJson(Box::new(x), self.shape_later(&ty, span), self.shape_args(span));
            return Ok((node(kind, span), Type::Enum(RESULT, Rc::new(vec![ty, Type::Str]))));
        }
        if let "c_size" | "c_zero" = n {
            return self.c_struct_fn(n, args, span);
        }
        let any = [("value".to_string(), self.fresh())];
        let count = [("count".to_string(), Type::Int)];
        let picture = [("picture".to_string(), Type::Struct(PICTURE, Rc::default()))];
        let builtin = match n {
            "print" => Some((Builtin::Print, &any, Type::Unit)),
            "str" => Some((Builtin::Str, &any, Type::Str)),
            "panic" => Some((Builtin::Panic, &text, Type::Never)),
            "parse_int" => Some((Builtin::ParseInt, &text, Type::opt(Type::Int))),
            "parse_float" => Some((Builtin::ParseFloat, &text, Type::opt(Type::Float))),
            "to_json" => {
                self.json.borrow_mut().push((any[0].1.clone(), span, None));
                Some((Builtin::ToJson, &any, Type::Str))
            }
            "url_encode" => Some((Builtin::UrlEncode, &text, Type::Str)),
            "url_decode" => Some((Builtin::UrlDecode, &text, Type::Str)),
            "to_png" => Some((Builtin::ToPng, &picture, BYTES)),
            "new_bytes" => Some((Builtin::Zeros(Packed::Bytes), &count, BYTES)),
            "new_floats" => Some((Builtin::Zeros(Packed::Floats), &count, FLOATS)),
            _ => None,
        };
        if let Some((b, params, ret)) = builtin {
            return Ok((node(Kind::CallBuiltin(b, self.args(n, params, args, span)?), span), ret));
        }
        if let (true, Some((b, params, ret))) = (at.src < BUILT_IN, native(n)) {
            let params: Vec<_> = params.into_iter().map(|t| ("value".to_string(), t)).collect();
            return Ok((node(Kind::CallBuiltin(b, self.args(n, &params, args, span)?), span), ret));
        }
        if let (true, Some(db)) = (at.src < BUILT_IN, &self.defs.db) {
            if n == "native_db_read" {
                // Like `from_json`, but from rows.
                let row = self.fresh();
                let rows = [("rows".to_string(), Type::Struct(db.types.rows as usize, Rc::default()))];
                let x = self.args(n, &rows, args, span)?.remove(0);
                let kind = Kind::FromJson(Box::new(x), self.shape_later(&row, span), self.shape_args(span));
                return Ok((node(kind, span), Type::Enum(RESULT, Rc::new(vec![Type::list(row), Type::Str]))));
            }
            if let Some((b, params, ret)) = native_db(n, db) {
                let any = Type::Param("any".into());
                let params: Vec<_> = params
                    .into_iter()
                    .map(|t| ("value".to_string(), if t == any { self.fresh() } else { t }))
                    .collect();
                return Ok((node(Kind::CallBuiltin(b, self.args(n, &params, args, span)?), span), ret));
            }
        }
        let Some(&id) = self.defs.fn_names.get(n, at) else {
            if self.defs.type_names.has(n, at) {
                return Err(Diag::new(at, format!("`{n}` isn't a function")));
            }
            return Err(self.defs.fn_names.unknown(at, "function", n, BUILTIN_FNS));
        };
        self.call_fn(id, None, args, span)
    }

    /// Whether this calls the `range` of the prelude.
    fn is_range(&self, n: &Node) -> bool {
        let range = self.defs.fn_names.map.get(&("range".to_string(), LIBRARY));
        matches!(n.kind, Kind::CallFn(id, _) if range == Some(&id))
    }

    /// Calls a declared function. `first` is the value before the dot in `x.f()`.
    fn call_fn(&mut self, id: usize, first: Option<Typed>, args: &[Expr], span: Span) -> Res<Typed> {
        let sig = &self.defs.fns[id];
        self.arity(&sig.name, &sig.params, args.len() + first.is_some() as usize, span)?;
        let targs = self.instantiate(sig, span);
        let mut params = sig.params.iter().map(|p| p.1.subst(&sig.tparams, &targs));
        let mut out = Vec::new();
        if let Some((n, t)) = first {
            let want = params.next().expect("the count was checked");
            if !self.unify(&want, &t) {
                return Err(self.mismatch(n.span, &want, &t));
            }
            out.push(n);
        }
        for (t, a) in params.zip(args) {
            out.push(self.check(a, &t)?);
        }
        if let (true, [row]) = (self.is_sql(sig.params.first().map(|p| &p.1)), targs.as_slice()) {
            if self.defs.fn_names.map.get(&(sig.name.clone(), LIBRARY)) == Some(&id) {
                self.note_sql(args, Some(row.clone()));
            }
        }
        for (t, _) in targs.iter().zip(sig.limits.iter()).filter(|(_, l)| **l == Some(Limit::Json)) {
            let kind = Kind::Shape(self.shape_later(t, span), self.shape_args(span));
            out.push(Node { ty: self.type_id(&Type::Int), ..node(kind, span) });
        }
        self.need(&sig.needs, &format!("`{}`", sig.name), span)?;
        Ok((node(Kind::CallFn(id, out), span), sig.ret.subst(&sig.tparams, &targs)))
    }

    fn call_service(&mut self, id: usize, m: &Name, args: &[Expr], span: Span) -> Res<Typed> {
        let service = &self.defs.services[id];
        let Some(i) = service.methods.iter().position(|x| x.name == m.text) else {
            let mut d = Diag::new(m.span, format!("`{}` has no function `{}`", service.name, m.text));
            d.help = closest(&m.text, service.methods.iter().map(|x| x.name.as_str()));
            if self.defs.db.as_ref().is_some_and(|db| db.service == id) {
                d.help = Some(match m.text.as_str() {
                    "insert" | "add" => "write `insert(\"users\", user)?`, which gives the new id",
                    "execute" | "exec" | "update" | "delete" => "write `Db.run(\"delete from users where id = ${id}\")?`",
                    "transaction" | "commit" | "rollback" => "write `transaction(() => { ... })`, which keeps all changes or none",
                    _ => "write `let users: [User] = find(\"select * from users where age > ${age}\")?`",
                }.to_string());
            }
            return Err(d);
        };
        let sig = &service.methods[i];
        if let Some(l) = self.defs.libraries.get(&id) {
            return self.call_library(id, i, &l.functions[i], args, span);
        }
        let nodes = self.args(&sig.name, &sig.params, args, span)?;
        if self.defs.db.as_ref().is_some_and(|db| db.service == id) && sig.name == "run" {
            self.note_sql(args, None);
        }
        self.need(&[id], "this call", span)?;
        Ok((node(Kind::CallService(id, i, nodes), span), sig.ret.clone()))
    }

    fn call_method(&mut self, recv: &Expr, m: &Name, args: &[Expr], span: Span) -> Res<Typed> {
        let (n, t) = self.infer(recv, None)?;
        let t = self.resolve(&t);
        // These change the value in place, so they need a variable.
        match (&t, m.text.as_str()) {
            (Type::List(item), "pop") => {
                let place = self.place(recv)?.0;
                self.args("pop", &[], args, span)?;
                return Ok((node(Kind::Pop(place), span), Type::Opt(item.clone())));
            }
            (Type::List(item), "push") => {
                let place = self.place(recv)?.0;
                let mut args = self.args("push", &[("item".into(), (**item).clone())], args, span)?;
                return Ok((node(Kind::Push(place, Box::new(args.remove(0))), span), Type::Unit));
            }
            (Type::Packed(p), "push") => {
                let place = self.place(recv)?.0;
                let mut args = self.args("push", &[("item".into(), item_of(*p))], args, span)?;
                return Ok((node(Kind::PushItem(*p, place, Box::new(args.remove(0))), span), Type::Unit));
            }
            (Type::Map(k, v), "remove") => {
                let place = self.place(recv)?.0;
                let mut args = self.args("remove", &[("key".into(), (**k).clone())], args, span)?;
                return Ok((node(Kind::Remove(place, Box::new(args.remove(0))), span), Type::Opt(v.clone())));
            }
            // A field that holds a function.
            (Type::Struct(id, _), _) if self.defs.structs[*id].1.iter().any(|f| f.0 == m.text) => {
                let (i, ty) = self.field(&t, m)?;
                let mut f = node(Kind::Field(Box::new(n), i), recv.span.to(m.span));
                f.ty = self.type_id(&ty);
                return self.call_value(f, &ty, args, span);
            }
            (Type::Var(_), _) if !self.defs.fn_names.has(&m.text, m.span) => return Err(self.unknown_type(recv.span)),
            _ => {}
        }
        let out = self.fresh();
        let func = |ps: &[&Type], r: &Type| Type::func(ps.iter().map(|t| (*t).clone()).collect(), r.clone());
        let strs = Type::list(Type::Str);
        let (method, params, ret): (Method, Vec<Type>, Type) = match (&t, m.text.as_str()) {
            (Type::Str, "len") => (Method::StrLen, vec![], Type::Int),
            (Type::Str, "trim") => (Method::StrTrim, vec![], Type::Str),
            (Type::Str, "upper") => (Method::StrUpper, vec![], Type::Str),
            (Type::Str, "lower") => (Method::StrLower, vec![], Type::Str),
            (Type::Str, "contains") => (Method::StrContains, vec![Type::Str], Type::Bool),
            (Type::Str, "starts_with") => (Method::StrStartsWith, vec![Type::Str], Type::Bool),
            (Type::Str, "ends_with") => (Method::StrEndsWith, vec![Type::Str], Type::Bool),
            (Type::Str, "split") => (Method::StrSplit, vec![Type::Str], strs),
            (Type::Str, "replace") => (Method::StrReplace, vec![Type::Str, Type::Str], Type::Str),
            (Type::Str, "chars") => (Method::StrChars, vec![], strs),
            (Type::Str, "slice") => (Method::StrSlice, vec![Type::Int, Type::Int], Type::Str),
            (Type::Str, "find") => (Method::StrFind, vec![Type::Str], Type::opt(Type::Int)),
            (Type::Str, "repeat") => (Method::StrRepeat, vec![Type::Int], Type::Str),
            (Type::Str, "lines") => (Method::StrLines, vec![], strs),
            (Type::Str, "to_bytes") => (Method::StrToBytes, vec![], BYTES),
            (Type::Str, "from_hex") => (Method::StrFromHex, vec![], Type::opt(BYTES)),
            (Type::Str, "from_base64") => (Method::StrFromBase64, vec![], Type::opt(BYTES)),
            (Type::List(i), "to_bytes") if self.unify(i, &Type::Int) => (Method::ToPacked(Packed::Bytes), vec![], BYTES),
            (Type::List(i), "to_floats") if self.unify(i, &Type::Float) => (Method::ToPacked(Packed::Floats), vec![], FLOATS),
            // The length is at the same place as that of a list.
            (Type::Packed(_), "len") => (Method::ListLen, vec![], Type::Int),
            (Type::Packed(_), "slice") => (Method::PackedSlice, vec![Type::Int, Type::Int], t.clone()),
            (Type::Packed(p), "to_list") => (Method::PackedToList, vec![], Type::list(item_of(*p))),
            (&BYTES, "to_str") => (Method::BytesToText, vec![], Type::opt(Type::Str)),
            (&BYTES, "hex") => (Method::BytesToHex, vec![], Type::Str),
            (&BYTES, "base64") => (Method::BytesToBase64, vec![], Type::Str),
            (&BYTES, "find") => (Method::BytesFind, vec![BYTES], Type::opt(Type::Int)),
            (Type::List(i), "min") if self.allows(i, Limit::Ord) => (Method::ListMin, vec![], Type::Opt(i.clone())),
            (Type::List(i), "max") if self.allows(i, Limit::Ord) => (Method::ListMax, vec![], Type::Opt(i.clone())),
            (Type::List(_), "len") => (Method::ListLen, vec![], Type::Int),
            (Type::List(i), "contains") => (Method::ListContains, vec![(**i).clone()], Type::Bool),
            (Type::List(i), "join") if self.unify(i, &Type::Str) => (Method::ListJoin, vec![Type::Str], Type::Str),
            (Type::List(_), "reverse") => (Method::ListReverse, vec![], t.clone()),
            (Type::List(_), "repeat") => (Method::ListRepeat, vec![Type::Int], t.clone()),
            (Type::List(i), "sort") if self.allows(i, Limit::Ord) => {
                (Method::ListSort, vec![], t.clone())
            }
            (Type::List(_), "slice") => (Method::ListSlice, vec![Type::Int, Type::Int], t.clone()),
            (Type::List(i), "map") => (Method::ListMap, vec![func(&[i], &out)], Type::list(out.clone())),
            (Type::List(i), "filter") => (Method::ListFilter, vec![func(&[i], &Type::Bool)], t.clone()),
            (Type::List(i), "fold") => (Method::ListFold, vec![out.clone(), func(&[&out, i], &out)], out.clone()),
            (Type::List(i), "any") => (Method::ListAny, vec![func(&[i], &Type::Bool)], Type::Bool),
            (Type::List(i), "all") => (Method::ListAll, vec![func(&[i], &Type::Bool)], Type::Bool),
            (Type::List(i), "find") => (Method::ListFind, vec![func(&[i], &Type::Bool)], Type::Opt(i.clone())),
            (Type::List(i), "sort_by") => (Method::ListSortBy, vec![func(&[i], &out)], t.clone()),
            (Type::List(i), "parallel_map") => {
                (Method::ListParallelMap, vec![func(&[i], &out)], Type::list(out.clone()))
            }
            (Type::Opt(i), "map") => (Method::OptMap, vec![func(&[i], &out)], Type::opt(out.clone())),
            (Type::Map(..), "len") => (Method::MapLen, vec![], Type::Int),
            (Type::Map(k, _), "has") => (Method::MapHas, vec![(**k).clone()], Type::Bool),
            (Type::Map(k, v), "get") => (Method::MapGet, vec![(**k).clone()], Type::Opt(v.clone())),
            (Type::Map(k, _), "keys") => (Method::MapKeys, vec![], Type::List(k.clone())),
            (Type::Map(_, v), "values") => (Method::MapValues, vec![], Type::List(v.clone())),
            (Type::Int, "to_float") => (Method::IntToFloat, vec![], Type::Float),
            (Type::Int, "abs") => (Method::IntAbs, vec![], Type::Int),
            (Type::Int, "wrap_add") => (Method::IntWrapAdd, vec![Type::Int], Type::Int),
            (Type::Int, "wrap_sub") => (Method::IntWrapSub, vec![Type::Int], Type::Int),
            (Type::Int, "wrap_mul") => (Method::IntWrapMul, vec![Type::Int], Type::Int),
            (Type::Int, "count_ones") => (Method::IntCountOnes, vec![], Type::Int),
            (Type::Int, "hex") => (Method::IntToHex, vec![], Type::Str),
            (Type::Float, "to_int") => (Method::FloatToInt, vec![], Type::Int),
            (Type::Float, "sqrt") => (Method::FloatSqrt, vec![], Type::Float),
            (Type::Float, "floor") => (Method::FloatFloor, vec![], Type::Float),
            (Type::Float, "round") => (Method::FloatRound, vec![], Type::Float),
            (Type::Float, "abs") => (Method::FloatAbs, vec![], Type::Float),
            (Type::Float, "pow") => (Method::FloatPow, vec![Type::Float], Type::Float),
            (Type::Float, "atan2") => (Method::FloatAtan2, vec![Type::Float], Type::Float),
            (Type::Float, name) if Math::ALL.iter().any(|f| f.0 == name) => {
                let f = Math::ALL.iter().find(|f| f.0 == name).expect("just checked").1;
                (Method::FloatMath(f), vec![], Type::Float)
            }
            (Type::Opt(_), "is_some") => (Method::OptIsSome, vec![], Type::Bool),
            (Type::Opt(_), "is_none") => (Method::OptIsNone, vec![], Type::Bool),
            // `x.f(y)` is another way to write `f(x, y)`.
            _ if self.defs.fn_names.has(&m.text, m.span) => {
                let id = *self.defs.fn_names.get(&m.text, m.span).expect("just checked");
                return self.call_fn(id, Some((n, t)), args, span);
            }
            _ => {
                let d = Diag::new(m.span, format!("`{}` has no method `{}`", self.show(&t), m.text));
                return Err(match &t {
                    Type::Opt(_) => d.help("this may be `none`; use `?? default` or `match` first"),
                    t => {
                        let known = methods_of(t);
                        let help = match (t, m.text.as_str()) {
                            (Type::Str, "join") => Some("write `list.join(\", \")`: the list comes first".to_string()),
                            (Type::Map(..), "push" | "append" | "add" | "push_back" | "pop") => {
                                Some("this is a map; an empty list is `let mut xs: [int] = []`, and `[:]` is an empty map".to_string())
                            }
                            (Type::Map(..), "sort" | "sorted" | "sort_by") => Some(
                                "a map is already in the order of its keys: `for key, value in map { ... }`; by value it is `map.keys().sort_by(key => map[key])`".to_string(),
                            ),
                            (Type::Map(..), "map" | "filter" | "fold" | "any" | "all" | "find" | "forEach" | "for_each" | "each") => {
                                Some("go through it with `for key, value in map { ... }`, or use the lists `map.keys()` and `map.values()`".to_string())
                            }
                            (Type::Map(..), "max" | "min" | "max_by" | "min_by" | "max_by_key" | "min_by_key") => Some(
                                "the key with the largest value is `map.keys().sort_by(key => -map[key])[0]`, and without `-` the one with the smallest".to_string(),
                            ),
                            (Type::Int, "to_int") | (Type::Float, "to_float") => {
                                Some(format!("it is already `{}`; leave `.{}()` out", self.show(t), m.text))
                            }
                            (_, name) => method_habit(name).map(String::from),
                        };
                        if known.split(' ').any(|k| k == m.text) {
                            if let (Some(part), "sort" | "min" | "max") = (self.sort_part(t), m.text.as_str()) {
                                return Err(d.help(part));
                            }
                            return Err(d.help(match m.text.as_str() {
                                "join" => "it joins text; turn the items into text first: `xs.map(x => str(x)).join(\", \")`",
                                "to_bytes" => "the items must be `int`, from 0 to 255",
                                "to_floats" => "the items must be `float`; turn them into one first: `xs.map(x => x.to_float())`",
                                _ => "the items must be `int`, `float` or `str`; for others, `sort_by(x => ...)` can sort by a part",
                            }));
                        }
                        let help = help.or_else(|| from_library(&m.text)).or_else(|| closest(&m.text, known.split(' ')));
                        match help {
                            Some(h) => d.help(h),
                            None if known.is_empty() => d,
                            None => d.help(format!("it has: {known}")),
                        }
                    }
                });
            }
        };
        let params: Vec<_> = params.into_iter().map(|t| ("value".to_string(), t)).collect();
        if let (Type::List(_), "sort" | "min" | "max", [_]) = (&t, m.text.as_str(), args) {
            let help = match m.text.as_str() {
                "sort" => "to sort by something else, write `list.sort_by(x => x.len())`; `x => -x.len()` puts the largest first",
                _ => method_habit("max_by").unwrap_or_default(),
            };
            return Err(Diag::new(span, format!("`{}` takes 0 arguments, not 1", m.text)).help(help));
        }
        let args = self.args(&m.text, &params, args, span)?;
        if method == Method::ListParallelMap {
            let uses = match &args[0].kind {
                Kind::Lambda(f, _) => &f.uses,
                Kind::FnValue(id) => &self.defs.fns[*id].needs,
                _ => &vec![],
            };
            if let Some(s) = uses.first() {
                let name = &self.defs.services[*s].name;
                return Err(Diag::new(args[0].span, format!("this function uses `{name}`, but other processor cores can't use services"))
                    .help("get what it needs before, and only work things out in `parallel_map`"));
            }
        }
        if method == Method::ListSortBy {
            let key = self.resolve(&out);
            if !self.allows(&key, Limit::Ord) {
                return Err(Diag::new(span, format!("can't sort by `{}`", self.show(&key)))
                    .help("the function should return an int, a float or a str"));
            }
        }
        Ok((node(Kind::Method(method, Box::new(n), args), span), ret))
    }

    fn provide(&mut self, layers: &[(Name, Vec<Expr>)], body: &Block, span: Span, want: Option<&Type>) -> Res<Typed> {
        let before = (self.avail.clone(), self.f.own.clone());
        let mut out = Vec::new();
        for (name, args) in layers {
            let id = match self.defs.type_names.get(&name.text, name.span) {
                Some(TypeName::Layer(i)) => *i,
                Some(TypeName::Service(s)) if self.defs.libraries.contains_key(s) => {
                    self.args(&name.text, &[], args, name.span)?;
                    if !self.avail.contains(s) {
                        self.avail.push(*s);
                    }
                    self.f.own.push(*s);
                    out.push((self.defs.libraries[s].layer, vec![]));
                    continue;
                }
                Some(_) => return Err(Diag::new(name.span, format!("`{}` is not a layer", name.text))),
                None => {
                    let names = self.defs.layers.iter().map(|l| l.name.as_str());
                    return Err(unknown(name.span, "layer", &name.text, names));
                }
            };
            let def = &self.defs.layers[id];
            let args = self.args(&def.name, &def.params, args, name.span)?;
            // A layer can use the ones listed before it.
            self.need(&def.needs, &format!("`{}`", def.name), name.span)?;
            if !self.avail.contains(&def.service) {
                self.avail.push(def.service);
            }
            self.f.own.push(def.service);
            out.push((id, args));
        }
        let r = self.block(body, want);
        (self.avail, self.f.own) = before;
        let (b, ty) = r?;
        Ok((node(Kind::Provide(out, Box::new(b)), span), ty))
    }

    // ---- match ----

    fn match_expr(&mut self, subject: &Expr, arms: &[(Pattern, Expr)], span: Span, want: Option<&Type>) -> Res<Typed> {
        let (s, st) = self.infer(subject, None)?;
        let mut out: Vec<(Pat, Node)> = Vec::new();
        let mut rows: Vec<Vec<Pat>> = Vec::new();
        let mut ty = Type::Never;
        for (p, body) in arms {
            self.f.scopes.push(vec![]);
            let pat = self.pattern(p, &st)?;
            if exhaustive::useful(self.defs, &rows, &[pat.clone()], &[self.resolve(&st)]).is_none() {
                return Err(Diag::new(p.span, "this case can never match")
                    .help("the cases above it already cover everything it matches"));
            }
            rows.push(vec![pat.clone()]);
            let hint = want.cloned().or(Some(ty.clone()).filter(|t| !matches!(t, Type::Never | Type::Unit)));
            let (n, t) = if want == Some(&Type::Unit) {
                let (n, t) = self.discard(body)?;
                (n, if t == Type::Never { t } else { Type::Unit })
            } else {
                self.infer(body, hint.as_ref())?
            };
            self.f.scopes.pop();
            ty = self.join(&ty, &t).ok_or_else(|| {
                let (a, b) = (self.show(&ty), self.show(&t));
                Diag::new(body.span, format!("this case gives `{b}`, but the ones above give `{a}`"))
            })?;
            out.push((pat, n));
        }
        if let Some(w) = exhaustive::useful(self.defs, &rows, &[Pat::Wild], &[self.resolve(&st)]) {
            return Err(Diag::new(subject.span, format!("this `match` doesn't handle `{}`", w[0]))
                .help("add a case for it, or `_ => ...` for everything else"));
        }
        Ok((node(Kind::Match(Box::new(s), out), span), ty))
    }

    fn pattern(&mut self, p: &Pattern, ty: &Type) -> Res<Pat> {
        // A pattern can settle a type that isn't known yet.
        let implied = match &p.kind {
            PatternKind::Int(_) => Some(Type::Int),
            PatternKind::Str(_) => Some(Type::Str),
            PatternKind::Bool(_) => Some(Type::Bool),
            PatternKind::None | PatternKind::Some(_) => Some(Type::opt(self.fresh())),
            _ => None,
        };
        if let (Type::Var(_), Some(t)) = (self.resolve(ty), implied) {
            self.unify(ty, &t);
        }
        let ty = &self.resolve(ty);
        if matches!((ty, &p.kind), (Type::Var(_), PatternKind::Variant(..))) {
            return Err(self.unknown_type(p.span));
        }
        let wrong = |cx: &Self| {
            let mut d = Diag::new(p.span, format!("this pattern can't match `{}`", cx.show(ty)));
            if let (PatternKind::Variant(..), Type::Opt(_)) = (&p.kind, ty) {
                d.help = Some("the patterns for a value that may be missing are `some(x)` and `none`, without a point".into());
            }
            d
        };
        Ok(match (&p.kind, ty) {
            (PatternKind::Wild, _) => Pat::Wild,
            (PatternKind::Bind(n), _) => {
                if self.f.scopes.last().is_some_and(|s| s.iter().any(|v| v.name == *n)) {
                    return Err(Diag::new(p.span, format!("`{n}` is used twice in this pattern")));
                }
                Pat::Bind(self.declare(n, ty.clone(), false))
            }
            (PatternKind::Int(n), Type::Int) => Pat::Int(*n),
            (PatternKind::Str(s), Type::Str) => Pat::Str(s.clone()),
            (PatternKind::Bool(b), Type::Bool) => Pat::Bool(*b),
            (PatternKind::None, Type::Opt(_)) => Pat::None,
            (PatternKind::Some(inner), Type::Opt(t)) => Pat::Some(Box::new(self.pattern(inner, t)?)),
            (PatternKind::Variant(en, v, subs), Type::Enum(id, targs)) => {
                if let Some(n) = en.as_ref().filter(|n| n.text != self.defs.enums[*id].0) {
                    return Err(Diag::new(n.span, format!("expected `{}`, found `{}`", self.show(ty), n.text)));
                }
                let (i, tys) = self.find_variant(*id, v, targs)?;
                if tys.len() != subs.len() {
                    let s = if tys.len() == 1 { "" } else { "s" };
                    return Err(Diag::new(p.span, format!("`{}` holds {} value{s}, not {}", v.text, tys.len(), subs.len())));
                }
                Pat::Variant(i, subs.iter().zip(&tys).map(|(p, t)| self.pattern(p, t)).collect::<Res<_>>()?)
            }
            _ => return Err(wrong(self)),
        })
    }
}
