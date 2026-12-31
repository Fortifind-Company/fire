//! Services from libraries in other languages, as in `service Kernel from "kernel32" { ... }`.
//!
//! Inside the braces types are written with their size, as C sees them. Outside, programs only see
//! the types of Fire: `i32` is an `int`, `wstr` is a `str`, and a struct of C is a struct like others.

use super::*;
use crate::diag::c_habit;
use crate::ir::{CFn, CSig, CStruct, CType};

/// Where a type of C is written, because not every type makes sense everywhere.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Param,
    Field,
    Result,
    CallbackParam,
    CallbackResult,
}

/// Larger structs than this are a mistake.
const MAX_SIZE: usize = 1 << 28;

/// Only here does Fire know how structs are passed without an address.
const STRUCTS_BY_VALUE: bool = cfg!(all(any(windows, unix), target_arch = "x86_64"));

impl Defs {
    pub(super) fn collect_c_struct(&mut self, name: &Name, tparams: &[Name], fields: &[Param]) -> Res<()> {
        if let Some(t) = tparams.first() {
            return Err(Diag::new(t.span, "a struct of C can't have type parameters"));
        }
        if fields.is_empty() {
            return Err(Diag::new(name.span, "a struct of C needs at least one field")
                .help("when a library doesn't say what is inside, use `Ptr` for its address"));
        }
        let (mut own, mut in_c): (Vec<(String, Type)>, Vec<_>) = (vec![], vec![]);
        for f in fields {
            if own.iter().any(|o| o.0 == f.name.text) {
                return Err(Diag::new(f.name.span, format!("`{}` is used twice", f.name.text)));
            }
            let (c, ty) = self.c_type(&f.ty, At::Field)?;
            own.push((f.name.text.clone(), ty));
            in_c.push((c, 0));
        }
        let all = Rc::get_mut(&mut self.c_structs).expect("not shared before the end");
        all.insert(self.structs.len(), CStruct { fields: in_c, size: 0, align: 0 });
        self.structs.push((name.text.clone(), own, Names::default()));
        Ok(())
    }

    pub(super) fn collect_library(&mut self, name: &Name, methods: &[FnSigAst], from: &Library) -> Res<()> {
        let (mut sigs, mut functions): (Vec<Sig>, Vec<CFn>) = (vec![], vec![]);
        for (m, other_name) in methods.iter().zip(&from.names) {
            if let Some(n) = m.needs.first() {
                return Err(Diag::new(n.span, "a function of a library can't have `needs`").help("leave it out"));
            }
            if let Some(t) = m.tparams.first() {
                return Err(Diag::new(t.span, "a function of a library can't have type parameters"));
            }
            if sigs.iter().any(|o| o.name == m.name.text) {
                return Err(Diag::new(m.name.span, format!("`{}` is already declared", m.name.text))
                    .help("give this one another name and say the real one after it: `fn sum_2(...) -> i32 = \"sum\"`"));
            }
            let (mut params, mut in_c, mut outs): (Vec<(String, Type)>, Vec<_>, Vec<_>) = (vec![], vec![], vec![]);
            for p in &m.params {
                if params.iter().any(|o| o.0 == p.name.text) {
                    return Err(Diag::new(p.name.span, format!("`{}` is used twice", p.name.text)));
                }
                if matches!(p.ty.kind, TypeKind::Mut(_)) {
                    outs.push(params.len());
                }
                let (c, ty) = self.c_type(&p.ty, At::Param)?;
                params.push((p.name.text.clone(), ty));
                in_c.push(c);
            }
            let (ret, ty) = match &m.ret {
                Some(t) => self.c_type(t, At::Result)?,
                None => (CType::Unit, Type::Unit),
            };
            let (c_name, span) = match other_name {
                Some((n, span)) => (n.clone(), *span),
                None => (m.name.text.clone(), m.name.span),
            };
            functions.push(CFn {
                name: c_name,
                span,
                sig: CSig { params: in_c, ret },
                params: params.iter().map(|p| p.0.clone()).collect(),
                outs,
                results: None,
                address: Cell::new(std::ptr::null()),
                wrapper: Cell::new(None),
            });
            let (tparams, limits) = (Names::default(), Limits::default());
            sigs.push(Sig { name: m.name.text.clone(), tparams, limits, params, ret: ty, needs: vec![] });
        }
        let library = ir::Library {
            service: name.text.clone(),
            name: from.name.clone(),
            span: from.span,
            functions,
            has_layers: false,
            layer: 0,
            folder: OnceCell::new(),
        };
        self.libraries.insert(self.services.len(), Rc::new(library));
        self.services.push(ServiceDef { name: name.text.clone(), methods: sigs });
        Ok(())
    }

    /// What has to wait until every declaration is known.
    pub(super) fn finish_libraries(&mut self, items: &[Item], errs: &mut Vec<Diag>) {
        let mut all = std::mem::take(Rc::get_mut(&mut self.c_structs).expect("not shared yet"));
        let structs = items.iter().filter(|i| matches!(i, Item::Struct { .. })).enumerate();
        for (id, item) in structs {
            let Item::Struct { name, in_c: true, .. } = item else { continue };
            if let Err(msg) = lay_out(&mut all, id, &mut vec![]) {
                errs.push(Diag::new(name.span, format!("`{}` {msg}", name.text))
                    .help("a struct inside another one is part of it; for its address use `Ptr`"));
                return;
            }
        }
        self.c_structs = Rc::new(all);
        for (i, service) in self.library_order().into_iter().enumerate() {
            let layer = self.layers.len() + i;
            let has_layers = self.layers.iter().any(|l| l.service == service);
            let library = self.libraries.get_mut(&service).and_then(Rc::get_mut).expect("not shared yet");
            library.layer = layer;
            library.has_layers = has_layers;
            for (f, sig) in library.functions.iter_mut().zip(&self.services[service].methods) {
                if f.outs.is_empty() {
                    continue;
                }
                let mut fields: Vec<(String, Type)> = f.outs.iter().map(|i| sig.params[*i].clone()).collect();
                if sig.ret != Type::Unit {
                    fields.insert(0, ("result".to_string(), sig.ret.clone()));
                }
                f.results = Some(self.structs.len());
                self.structs.push((format!("results of {}", sig.name), fields, Names::default()));
            }
        }
    }

    pub(super) fn library_order(&self) -> Vec<usize> {
        let mut all: Vec<usize> = self.libraries.keys().copied().collect();
        all.sort_unstable();
        all
    }

    /// An error when a layer can't take the place of this library.
    pub(super) fn no_layer(&self, service: usize, span: Span) -> Option<Diag> {
        let library = self.libraries.get(&service)?;
        let f = library.functions.iter().find(|f| !f.outs.is_empty())?;
        let name = &library.service;
        Some(Diag::new(span, format!("a layer can't stand for `{name}`, because `{}` changes `{}`", f.name, f.params[f.outs[0]]))
            .help(format!("declare a service of your own with what the program needs, and a layer for it that `needs {{ {name} }}`. Tests can then use another layer")))
    }

    /// The type as C sees it, and what it is in Fire.
    fn c_type(&self, t: &TypeExpr, at: At) -> Res<(CType, Type)> {
        let error = |msg: String, help: &str| Err(Diag::new(t.span, msg).help(help));
        let (n, args) = match &t.kind {
            TypeKind::Unit if matches!(at, At::Result | At::CallbackResult) => return Ok((CType::Unit, Type::Unit)),
            TypeKind::Unit => return error("nothing can't be passed to C".into(), "leave this parameter out"),
            TypeKind::Opt(inner) => {
                let (c, ty) = self.c_type(inner, at)?;
                if !c.is_address() {
                    return error(
                        format!("`{}` can't be missing in C", self.show_c(&c)),
                        "only an address can be NULL, which is what `?` stands for here: `Ptr?`, `str?` or `ref i32?`",
                    );
                }
                return Ok((CType::Opt(Box::new(c)), Type::opt(ty)));
            }
            TypeKind::Ref(inner) => return self.by_address(inner, at, false),
            TypeKind::Mut(inner) if at == At::Param => return self.by_address(inner, at, true),
            TypeKind::Mut(_) => {
                return error("`mut` only works for parameters".into(), match at {
                    At::Field => "use `Ptr` for the address of something that C changes",
                    _ => "use `Ptr`, and `import \"memory\"` to change what is there",
                })
            }
            TypeKind::List(item) => {
                if at != At::Param {
                    return error("C doesn't say how long this list is".into(), match at {
                        At::Field => "write `[i32; 8]` for items inside the struct, or `Ptr` for their address",
                        _ => "use `Ptr`, and `import \"memory\"` to read what is there",
                    });
                }
                let (c, ty) = self.c_type(item, At::Field)?;
                return Ok((CType::Items(Box::new(c)), Type::list(ty)));
            }
            TypeKind::Array(item, count) => {
                if at != At::Field {
                    return error("C passes an array by its address".into(), "write `ref [i32; 4]`, or `mut [i32; 4]` if C changes it");
                }
                let (c, ty) = self.c_type(item, At::Field)?;
                let ty = if c == CType::Int(1, false) { BYTES } else { Type::list(ty) };
                return Ok((CType::Array(Box::new(c), *count), ty));
            }
            TypeKind::Map(..) => return error("C has no maps".into(), "use a struct, or a list of structs"),
            TypeKind::Fn(params, ret) => {
                if !matches!(at, At::Param | At::Field) {
                    return error("Fire can't call a function that C gives it here".into(), "use `Ptr` for its address");
                }
                let mut in_c = Vec::new();
                let mut own = Vec::new();
                for p in params {
                    let (c, ty) = self.c_type(p, At::CallbackParam)?;
                    in_c.push(c);
                    own.push(ty);
                }
                let (c, ty) = match ret {
                    Some(r) => self.c_type(r, At::CallbackResult)?,
                    None => (CType::Unit, Type::Unit),
                };
                return Ok((CType::Fn(Rc::new(CSig { params: in_c, ret: c })), Type::func(own, ty)));
            }
            TypeKind::Name(n, args) => (n.as_str(), args),
        };
        if !args.is_empty() {
            return error("types of C have no type arguments".into(), "declare a struct for it here, with the types it has in C");
        }
        let number = |size, signed| Ok((CType::Int(size, signed), Type::Int));
        match n {
            "i8" => return number(1, true),
            "i16" => return number(2, true),
            "i32" => return number(4, true),
            "i64" => return number(8, true),
            "u8" => return number(1, false),
            "u16" => return number(2, false),
            "u32" => return number(4, false),
            "u64" => return number(8, false),
            "f32" => return Ok((CType::F32, Type::Float)),
            "f64" => return Ok((CType::F64, Type::Float)),
            "bool" => return Ok((CType::Bool, Type::Bool)),
            "Ptr" => return Ok((CType::Ptr, Type::Struct(POINTER, Rc::default()))),
            "str" | "wstr" if at == At::CallbackResult => {
                return error("C could still use this text when Fire has forgotten it".into(), "return a `Ptr` to memory that stays: `import \"memory\"`");
            }
            "str" | "wstr" => return Ok((CType::Text { wide: n == "wstr" }, Type::Str)),
            "bytes" | "floats" => {
                let (p, ty) = if n == "bytes" { (Packed::Bytes, BYTES) } else { (Packed::Floats, FLOATS) };
                return match at {
                    At::Param => Ok((CType::Data(p), ty)),
                    At::Field => error(format!("C doesn't say how long these `{n}` are"), "write `[u8; 32]` for bytes inside the struct, or `Ptr` for their address"),
                    _ => error(format!("C doesn't say how long these `{n}` are"), "use `Ptr`, and `import \"memory\"` to read what is there"),
                };
            }
            _ => {}
        }
        if let Some(h) = c_habit(n) {
            return error(format!("`{n}` isn't a type here"), h);
        }
        match self.type_names.get(n, t.span) {
            Some(TypeName::Struct(id)) if self.in_c.contains(id) => {
                let how = match at {
                    At::CallbackResult => return error("a function for C can't return a struct".into(), "return a number or a `Ptr`"),
                    At::Field => true,
                    _ => STRUCTS_BY_VALUE,
                };
                if !how {
                    return error("Fire can't pass whole structs on this kind of computer".into(), "write `ref` in front of it if C takes an address");
                }
                Ok((CType::Struct(*id), Type::Struct(*id, Rc::default())))
            }
            Some(TypeName::Struct(_)) => {
                let help = format!("declare it inside this service, with types of C: `struct {n} {{ id: i32, size: f64 }}`");
                error(format!("`{n}` has no form in C"), &help)
            }
            Some(TypeName::Enum(_)) => error(format!("the enum `{n}` has no form in C"), "an enum of C is an `i32`"),
            Some(_) => error(format!("`{n}` is a service or layer, not a type"), "use a type of C, like `i32` or `Ptr`"),
            None => {
                let own = ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64", "bool", "str", "wstr", "bytes", "floats", "Ptr"];
                let near = closest(n, own.into_iter().chain(self.type_names.names(t.span)));
                let other = "types of C are written with their size: `i32`, `u8`, `f64`; also `bool`, `str`, `wstr`, `bytes`, `Ptr`, and structs that you declare here";
                error(format!("unknown type `{n}`"), &near.unwrap_or(other.to_string()))
            }
        }
    }

    /// `ref T` and `mut T`. A `?` belongs to what can be NULL: the value if it is an address itself,
    /// and otherwise the address of the value.
    fn by_address(&self, inner: &TypeExpr, at: At, changes: bool) -> Res<(CType, Type)> {
        let error = |msg: &str, help: &str| Err(Diag::new(inner.span, msg).help(help));
        let (bare, optional) = match &inner.kind {
            TypeKind::Opt(x) => (&**x, true),
            _ => (inner, false),
        };
        let found = match &bare.kind {
            // Items in a row, whose number the type says.
            TypeKind::Array(..) => self.c_type(bare, At::Field)?,
            TypeKind::List(_) => self.c_type(bare, at)?,
            TypeKind::Name(n, _) if n == "bytes" || n == "floats" => self.c_type(bare, at)?,
            TypeKind::Ref(_) | TypeKind::Mut(_) => {
                return error("an address of an address is a `Ptr` here", "write `mut Ptr` when C puts an address there");
            }
            TypeKind::Fn(..) | TypeKind::Unit => return error("this has no address", "use `Ptr`"),
            _ => self.c_type(bare, At::Field)?,
        };
        let (c, ty) = found;
        let wrap = |c: CType| if optional { CType::Opt(Box::new(c)) } else { c };
        let c = match c {
            CType::Data(_) | CType::Items(_) if changes => wrap(c),
            CType::Data(_) | CType::Items(_) => {
                return error("this is passed by its address already", "leave out `ref`");
            }
            CType::Text { .. } if changes => {
                return error("C can't change a `str`", "give C room to write with `mut bytes` and `new_bytes(256)`; `import \"memory\"` has `text_in(data)` to read it")
            }
            CType::Ptr | CType::Text { .. } => CType::Ref(Box::new(wrap(c))),
            c => wrap(CType::Ref(Box::new(c))),
        };
        Ok((c, if optional { Type::opt(ty) } else { ty }))
    }

    fn show_c(&self, c: &CType) -> String {
        crate::foreign::show_type(c, &|id| self.structs[id].0.clone())
    }
}

/// Works out where the fields of a struct are, and of the ones inside it.
fn lay_out(all: &mut BTreeMap<usize, CStruct>, id: usize, path: &mut Vec<usize>) -> Result<(usize, usize), &'static str> {
    if path.contains(&id) {
        return Err("contains itself");
    }
    let s = &all[&id];
    if s.size > 0 {
        return Ok((s.size, s.align));
    }
    path.push(id);
    let mut fields = s.fields.clone();
    let (mut end, mut most) = (0usize, 1);
    for (c, at) in &mut fields {
        let (size, align) = size_of(all, c, path)?;
        *at = end.next_multiple_of(align);
        end = *at + size;
        most = most.max(align);
        if end > MAX_SIZE {
            return Err("is too large");
        }
    }
    path.pop();
    let size = end.next_multiple_of(most);
    all.insert(id, CStruct { fields, size, align: most });
    Ok((size, most))
}

fn size_of(all: &mut BTreeMap<usize, CStruct>, c: &CType, path: &mut Vec<usize>) -> Result<(usize, usize), &'static str> {
    Ok(match c {
        CType::Struct(id) => lay_out(all, *id, path)?,
        CType::Array(item, count) => {
            let (size, align) = size_of(all, item, path)?;
            match size.checked_mul(*count) {
                Some(size) if size <= MAX_SIZE => (size, align),
                _ => return Err("is too large"),
            }
        }
        c => crate::foreign::plain_size(c),
    })
}

impl Cx<'_> {
    /// `c_size(Point)` and `c_zero(Point)`.
    pub(super) fn c_struct_fn(&mut self, name: &str, args: &[Expr], span: Span) -> Res<Typed> {
        let help = "write the name of a struct from a service with a library: `c_size(Point)`";
        let [Expr { kind: ExprKind::Name(n), span: at }] = args else {
            return Err(Diag::new(span, format!("`{name}` takes the name of a struct")).help(help));
        };
        let id = match self.defs.type_names.get(n, *at) {
            Some(TypeName::Struct(id)) if self.defs.in_c.contains(id) => *id,
            Some(_) => return Err(Diag::new(*at, format!("`{n}` has no form in C")).help(help)),
            None => return Err(unknown(*at, "struct", n, self.defs.in_c.iter().map(|id| self.defs.structs[*id].0.as_str()))),
        };
        if name == "c_size" {
            return Ok((node(Kind::Int(self.defs.c_structs[&id].size as i64), span), Type::Int));
        }
        if let Some((f, _)) = self.defs.structs[id].1.iter().find(|(_, t)| matches!(t, Type::Fn(..))) {
            return Err(Diag::new(*at, format!("`{f}` in `{n}` is a function, which can't be zero"))
                .help(format!("give its type a `?` where `{n}` is declared, so that it can be `none`")));
        }
        let which = Node { ty: self.type_id(&Type::Int), ..node(Kind::Int(id as i64), span) };
        Ok((node(Kind::CallBuiltin(Builtin::CZero, vec![which]), span), Type::Struct(id, Rc::default())))
    }

    /// Calls a function from a library. The variables that it changes get their new values afterwards.
    pub(super) fn call_library(&mut self, id: usize, i: usize, f: &CFn, args: &[Expr], span: Span) -> Res<Typed> {
        let sig = &self.defs.services[id].methods[i];
        self.arity(&sig.name, &sig.params, args.len(), span)?;
        let mut nodes = Vec::new();
        let mut places: Vec<(Place, &Expr)> = Vec::new();
        for (k, a) in args.iter().enumerate() {
            let (param, want) = &sig.params[k];
            let ExprKind::Mut(x) = &a.kind else {
                if f.outs.contains(&k) {
                    let d = Diag::new(a.span, format!("`{}` changes `{param}`, so it needs a variable", sig.name));
                    return Err(match &a.kind {
                        ExprKind::Name(n) => d.help(format!("write `mut {n}`")),
                        _ => d.help(format!("make one with `let mut {param} = ...` and write `mut {param}`")),
                    });
                }
                nodes.push(self.check(a, want)?);
                continue;
            };
            if !f.outs.contains(&k) {
                return Err(Diag::new(a.span, format!("`{}` doesn't change `{param}`", sig.name)).help("leave out `mut`"));
            }
            let mut inside = &**x;
            while let ExprKind::Field(y, _) = &inside.kind {
                inside = y;
            }
            if !matches!(inside.kind, ExprKind::Name(_)) {
                return Err(Diag::new(x.span, "`mut` here takes a variable, or a field of one")
                    .help("put the value into a `let mut` variable first"));
            }
            let (place, ty) = self.place(x)?;
            if !self.unify(want, &ty) {
                return Err(self.mismatch(x.span, want, &ty));
            }
            if places.iter().any(|(p, _)| p.root == place.root) {
                return Err(Diag::new(x.span, "one call can't change a variable twice").help("use two variables"));
            }
            nodes.push(self.check(x, want)?);
            places.push((place, x));
        }
        self.need(&[id], "this call", span)?;
        let call = node(Kind::CallService(id, i, nodes), span);
        let Some(results) = f.results else { return Ok((call, sig.ret.clone())) };

        let ty = Type::Struct(results, Rc::default());
        let all = self.declare("results of a call", ty.clone(), false);
        let call = Node { ty: self.type_id(&ty), ..call };
        let mut steps = vec![node(Kind::Let(all, Box::new(call)), span)];
        let has_value = sig.ret != Type::Unit;
        let take = |cx: &Self, i: usize, t: &Type| Node { ty: cx.type_id(t), ..node(Kind::Take(all, i), span) };
        let result = has_value.then(|| self.declare("result of a call", sig.ret.clone(), false));
        if let Some(slot) = result {
            steps.push(node(Kind::Let(slot, Box::new(take(self, 0, &sig.ret))), span));
        }
        let fields = &self.defs.structs[results].1;
        for (k, (place, x)) in places.into_iter().enumerate() {
            let k = k + has_value as usize;
            steps.push(node(Kind::Assign(place, None, Box::new(take(self, k, &fields[k].1))), x.span));
        }
        if let Some(slot) = result {
            steps.push(Node { ty: self.type_id(&sig.ret), ..node(Kind::Load(Loc::Local(slot)), span) });
        }
        Ok((node(Kind::Block(steps, has_value), span), sig.ret.clone()))
    }
}
