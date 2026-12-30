//! Finds values that a `match` misses, using the usual pattern-matrix method.

use crate::check::{Defs, Type};
use crate::ir::Pat;

#[derive(Clone, PartialEq)]
enum Ctor {
    Int(i64),
    Str(String),
    Bool(bool),
    None,
    Some,
    Variant(usize),
}

fn head(p: &Pat) -> Option<Ctor> {
    Some(match p {
        Pat::Wild | Pat::Bind(_) => return None,
        Pat::Int(n) => Ctor::Int(*n),
        Pat::Str(s) => Ctor::Str(s.clone()),
        Pat::Bool(b) => Ctor::Bool(*b),
        Pat::None => Ctor::None,
        Pat::Some(_) => Ctor::Some,
        Pat::Variant(i, _) => Ctor::Variant(*i),
    })
}

/// Types of the values held by a constructor.
fn parts(defs: &Defs, c: &Ctor, ty: &Type) -> Vec<Type> {
    match (c, ty) {
        (Ctor::Some, Type::Opt(t)) => vec![(**t).clone()],
        (Ctor::Variant(i), Type::Enum(id, args)) => defs.variant_types(*id, *i, args),
        _ => vec![],
    }
}

/// Every constructor of a type, or `None` when there are too many to list.
fn all(defs: &Defs, ty: &Type) -> Option<Vec<Ctor>> {
    Some(match ty {
        Type::Bool => vec![Ctor::Bool(true), Ctor::Bool(false)],
        Type::Opt(_) => vec![Ctor::Some, Ctor::None],
        Type::Enum(id, _) => (0..defs.enums[*id].1.len()).map(Ctor::Variant).collect(),
        _ => return None,
    })
}

/// Rows that can match constructor `c`, with its parts spread into columns.
fn specialize(row: &[Pat], c: &Ctor, arity: usize) -> Option<Vec<Pat>> {
    let mut out = match (&row[0], head(&row[0])) {
        (_, None) => vec![Pat::Wild; arity],
        (_, Some(h)) if h != *c => return None,
        (Pat::Some(p), _) => vec![(**p).clone()],
        (Pat::Variant(_, ps), _) => ps.clone(),
        _ => vec![],
    };
    out.extend_from_slice(&row[1..]);
    Some(out)
}

fn show(defs: &Defs, c: &Ctor, ty: &Type, parts: &[String]) -> String {
    match (c, ty) {
        (Ctor::Int(n), _) => n.to_string(),
        (Ctor::Str(s), _) => format!("{s:?}"),
        (Ctor::Bool(b), _) => b.to_string(),
        (Ctor::None, _) => "none".into(),
        (Ctor::Some, _) => format!("some({})", parts[0]),
        (Ctor::Variant(i), Type::Enum(id, _)) => {
            let args = if parts.is_empty() { String::new() } else { format!("({})", parts.join(", ")) };
            format!(".{}{args}", defs.enums[*id].1[*i].0)
        }
        _ => "_".into(),
    }
}

/// An example that `q` matches and no row does.
pub fn useful(defs: &Defs, rows: &[Vec<Pat>], q: &[Pat], tys: &[Type]) -> Option<Vec<String>> {
    let Some(ty) = tys.first() else {
        return if rows.is_empty() { Some(vec![]) } else { None };
    };
    let with_ctor = |c: &Ctor| {
        let mut sub_tys = parts(defs, c, ty);
        let arity = sub_tys.len();
        sub_tys.extend_from_slice(&tys[1..]);
        let sub_rows: Vec<_> = rows.iter().filter_map(|r| specialize(r, c, arity)).collect();
        let mut w = useful(defs, &sub_rows, &specialize(q, c, arity)?, &sub_tys)?;
        let rest = w.split_off(arity);
        let mut out = vec![show(defs, c, ty, &w)];
        out.extend(rest);
        Some(out)
    };
    if let Some(c) = head(&q[0]) {
        return with_ctor(&c);
    }
    let used = rows.iter().any(|r| head(&r[0]).is_some());
    if let Some(ctors) = all(defs, ty).filter(|_| used) {
        return ctors.iter().find_map(with_ctor);
    }
    let rest: Vec<_> = rows.iter().filter(|r| head(&r[0]).is_none()).map(|r| r[1..].to_vec()).collect();
    let mut out = vec!["_".to_string()];
    out.extend(useful(defs, &rest, &q[1..], &tys[1..])?);
    Some(out)
}
