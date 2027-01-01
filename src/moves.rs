//! Which variables can give their value away instead of sharing it.
//!
//! When two places hold the same list, changing one of them copies it first. In `xs = add(xs, 1)`
//! nobody needs the old `xs` during the call, so `add` can have it for itself and change it in place.
//! Without this, building something up like that would take longer with every step.
//!
//! This goes through a function from its end to its start and keeps the variables that something may
//! still use later. Where the order isn't certain, everything counts as used later.

use crate::ast::BinOp;
use crate::ir::{Func, Kind, Loc, Method, Node, Pat, Place, Repr, Step};
use std::collections::HashSet;

/// Variables, by their slots.
#[derive(Clone)]
struct Slots(Vec<u64>);

impl Slots {
    fn add(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }

    fn remove(&mut self, i: usize) {
        self.0[i / 64] &= !(1 << (i % 64));
    }

    fn has(&self, i: usize) -> bool {
        self.0[i / 64] >> (i % 64) & 1 == 1
    }

    fn join(&mut self, other: &Slots) {
        self.0.iter_mut().zip(&other.0).for_each(|(a, b)| *a |= b);
    }

    fn without(mut self, other: &Slots) -> Slots {
        self.0.iter_mut().zip(&other.0).for_each(|(a, b)| *a &= !b);
        self
    }
}

/// The places in a function that read a variable for the last time and keep what they read.
pub fn last_reads(f: &Func) -> HashSet<*const Node> {
    let mut found = HashSet::new();
    // The REPL looks at the variables afterwards.
    if !f.in_memory && f.slots.iter().any(|t| f.repr(*t) == Repr::Boxed) {
        let mut after = Slots(vec![0; f.slots.len().div_ceil(64)]);
        // These belong to the function value, which can be called again.
        f.captured.iter().for_each(|i| after.add(*i));
        Moves { kept: after.clone(), around: after.clone(), found: &mut found }.go(&f.body, false, &mut after);
    }
    found
}

struct Moves<'a> {
    /// Never given away.
    kept: Slots,
    /// What may be used after a jump to the next round of the loop around this, or out of it.
    around: Slots,
    found: &'a mut HashSet<*const Node>,
}

impl Moves<'_> {
    /// `after` has what may be used after this node, and then also what the node uses.
    /// `keeps` says whether the value of the node goes somewhere that keeps it.
    fn go(&mut self, n: &Node, keeps: bool, after: &mut Slots) {
        match &n.kind {
            Kind::Load(Loc::Local(i)) => {
                if keeps && !after.has(*i) {
                    self.found.insert(n);
                }
                after.add(*i);
            }
            Kind::Block(nodes, has_value) => {
                for (i, x) in nodes.iter().enumerate().rev() {
                    self.go(x, keeps && *has_value && i + 1 == nodes.len(), after);
                }
            }
            Kind::If(c, yes, no) => {
                let mut other = after.clone();
                self.go(yes, keeps, after);
                if let Some(no) = no {
                    self.go(no, keeps, &mut other);
                }
                after.join(&other);
                self.go(c, false, after);
            }
            Kind::Match(x, arms) => {
                // What the arms take apart can still be inside the variable.
                let mut before = after.clone();
                mentions(x, &mut before);
                let start = before.clone();
                for (_, arm) in arms {
                    let mut own = start.clone();
                    self.go(arm, keeps, &mut own);
                    before.join(&own);
                }
                *after = before;
                self.go(x, false, after);
            }
            Kind::Let(i, x) => {
                after.remove(*i);
                self.go(x, true, after);
            }
            // The old value is of no use while the new one is worked out.
            Kind::Assign(Place { root: Loc::Local(i), steps, .. }, None, x) if steps.is_empty() => {
                if !self.kept.has(*i) {
                    after.remove(*i);
                }
                self.go(x, true, after);
            }
            Kind::Break | Kind::Continue => *after = self.around.clone(),
            Kind::Return(x) => {
                *after = self.kept.clone();
                if let Some(x) = x {
                    self.go(x, true, after);
                }
            }
            Kind::Provide(layers, body) => {
                self.go(body, keeps, after);
                self.all(layers.iter().flat_map(|(_, args)| args).map(|x| (x, true)).collect(), after);
            }
            Kind::While(c, body) => {
                self.round(&[c, body], after);
            }
            Kind::ForRange { low, high, body, .. } => {
                self.round(&[body], after);
                self.all(vec![(low, false), (high, false)], after);
            }
            Kind::ForList { list: whole, body, .. } | Kind::ForMap { map: whole, body, .. } => {
                self.round(&[body], after);
                self.go(whole, false, after);
            }
            _ => {
                let mut nodes = Vec::new();
                parts(n, &mut |x, keeps| nodes.push((x, keeps)), &mut |i| after.add(i));
                self.all(nodes, after);
            }
        }
    }

    /// Nodes that are worked out in any order, while the values of the others may still be needed.
    fn all(&mut self, nodes: Vec<(&Node, bool)>, after: &mut Slots) {
        if let [(x, keeps)] = nodes[..] {
            return self.go(x, keeps, after);
        }
        let used: Vec<Slots> = nodes
            .iter()
            .map(|(x, _)| {
                let mut used = Slots(vec![0; after.0.len()]);
                mentions(x, &mut used);
                used
            })
            .collect();
        // What only one of them uses, and what several do.
        let (mut once, mut often) = (Slots(vec![0; after.0.len()]), after.clone());
        for u in &used {
            for (i, bits) in u.0.iter().enumerate() {
                often.0[i] |= once.0[i] & bits;
                once.0[i] |= bits;
            }
        }
        if nodes.iter().any(|(x, _)| jumps(x)) {
            often.join(&self.around);
        }
        for ((x, keeps), own) in nodes.into_iter().zip(used) {
            let mut others = once.clone().without(&own);
            others.join(&often);
            self.go(x, keeps, &mut others);
        }
        after.join(&once);
    }

    /// The parts of a loop that run again and again.
    fn round(&mut self, nodes: &[&Node], after: &mut Slots) {
        let (mut used, mut made) = (after.clone(), Slots(vec![0; after.0.len()]));
        for x in nodes {
            mentions(x, &mut used);
            makes(x, &mut made);
        }
        // Variables made inside are new in every round.
        let every = used.without(&made);
        let mut now = every.clone();
        let outer = std::mem::replace(&mut self.around, every.clone());
        for x in nodes.iter().rev() {
            self.go(x, false, &mut now);
        }
        self.around = outer;
        after.join(&every);
    }
}

/// The variables with lists that the parts of a loop only use item by item, or for their length.
/// Only items that are numbers, bools or small structs of them can change. Such a list keeps its length, and its items stay where they are, except that
/// the first change makes a copy when something else has the same list. The loop itself sets `own`
/// in every round.
pub fn steady(f: &Func, own: &[usize], parts: &[&Node]) -> Vec<usize> {
    let size = f.slots.len().div_ceil(64);
    let (mut items, mut other) = (Slots(vec![0; size]), Slots(vec![0; size]));
    own.iter().for_each(|i| other.add(*i));
    for n in parts {
        by_item(f, n, &mut items, &mut other);
        makes(n, &mut other);
    }
    let found = items.without(&other);
    (0..f.slots.len()).filter(|i| found.has(*i)).collect()
}

/// Adds the lists that are used by item to one set, and what is used in any other way to the other.
fn by_item(f: &Func, n: &Node, items: &mut Slots, other: &mut Slots) {
    let numbers = |t| matches!(f.repr(t), Repr::Int | Repr::Float | Repr::Bool | Repr::Flat(_));
    match &n.kind {
        Kind::Index(list, i) | Kind::Item(_, list, i) if !f.is_open(n.ty) => {
            if let Kind::Load(Loc::Local(slot)) = list.kind {
                items.add(slot);
                return by_item(f, i, items, other);
            }
        }
        Kind::Assign(Place { root: Loc::Local(slot), steps, ty, .. }, _, x) if numbers(*ty) => {
            let item = match steps.as_slice() {
                [Step::Index(i) | Step::Item(_, i)] => Some(i),
                [Step::Index(i), Step::Field(_, whole)] if matches!(f.repr(*whole), Repr::Flat(_)) => Some(i),
                _ => None,
            };
            if let Some(i) = item {
                items.add(*slot);
                by_item(f, i, items, other);
                return by_item(f, x, items, other);
            }
        }
        Kind::Method(Method::ListLen, list, _) => {
            if let Kind::Load(Loc::Local(_)) = list.kind {
                return;
            }
        }
        _ => {}
    }
    parts(n, &mut |_, _| {}, &mut |i| other.add(i));
    parts(n, &mut |x, _| by_item(f, x, items, other), &mut |_| {});
}

/// Adds the variables that something in here uses.
fn mentions(n: &Node, used: &mut Slots) {
    parts(n, &mut |_, _| {}, &mut |i| used.add(i));
    parts(n, &mut |x, _| mentions(x, used), &mut |_| {});
}

/// Adds the variables that `let` makes in here. Loops and patterns make theirs at their start.
fn makes(n: &Node, made: &mut Slots) {
    own_variables(n, &mut |i| made.add(i));
    parts(n, &mut |x, _| makes(x, made), &mut |_| {});
}

/// Gives the variables that this node itself makes.
fn own_variables(n: &Node, made: &mut dyn FnMut(usize)) {
    match &n.kind {
        Kind::Let(i, _) | Kind::ForRange { slot: i, .. } => made(*i),
        Kind::ForList { slot, index, .. } => {
            made(*slot);
            index.iter().for_each(|i| made(*i));
        }
        Kind::ForMap { key, value, .. } => {
            made(*key);
            made(*value);
        }
        Kind::Match(_, arms) => arms.iter().for_each(|(p, _)| binds(p, made)),
        _ => {}
    }
}

/// Gives the variables that something in here changes, with how for `x += y` and the like. Lists
/// only count when their length can change.
pub fn changes<'a>(n: &'a Node, change: &mut dyn FnMut(usize, Option<(BinOp, &'a Node)>)) {
    own_variables(n, &mut |i| change(i, None));
    match &n.kind {
        Kind::Assign(Place { root: Loc::Local(i), steps, .. }, op, x) if steps.is_empty() => {
            change(*i, op.map(|op| (op, &**x)));
        }
        Kind::Push(p, _) | Kind::PushItem(_, p, _) | Kind::Pop(p) | Kind::Remove(p, _) if p.steps.is_empty() => {
            if let Loc::Local(i) = p.root {
                change(i, None);
            }
        }
        _ => {}
    }
    parts(n, &mut |x, _| changes(x, change), &mut |_| {});
}

pub fn binds(p: &Pat, made: &mut dyn FnMut(usize)) {
    match p {
        Pat::Bind(i) => made(*i),
        Pat::Some(p) => binds(p, made),
        Pat::Variant(_, ps) => ps.iter().for_each(|p| binds(p, made)),
        Pat::Wild | Pat::Int(_) | Pat::Str(_) | Pat::Bool(_) | Pat::None => {}
    }
}

/// Whether this can leave a loop around it.
pub fn jumps(n: &Node) -> bool {
    let mut found = matches!(n.kind, Kind::Break | Kind::Continue);
    parts(n, &mut |x, _| found |= jumps(x), &mut |_| {});
    found
}

/// Gives the nodes right inside this one, with whether it keeps their value, and the variables that it uses itself.
pub fn parts<'a>(n: &'a Node, node: &mut dyn FnMut(&'a Node, bool), slot: &mut dyn FnMut(usize)) {
    let mut place = |p: &'a Place, node: &mut dyn FnMut(&'a Node, bool)| {
        if let Loc::Local(i) = p.root {
            slot(i);
        }
        for step in &p.steps {
            match step {
                Step::Field(..) => {}
                Step::Index(x) | Step::Item(_, x) | Step::Key(x) => node(x, false),
            }
        }
    };
    match &n.kind {
        Kind::Load(Loc::Local(i)) | Kind::Take(i, _) => slot(*i),
        Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Str(_) | Kind::Unit | Kind::None => {}
        Kind::Load(Loc::State(_)) | Kind::FnValue(_) | Kind::Break | Kind::Continue => {}
        Kind::Lambda(_, captures) => {
            for (from, _) in captures {
                if let Loc::Local(i) = from {
                    slot(*i);
                }
            }
        }
        Kind::Some(x) => node(x, true),
        Kind::Not(x) | Kind::Neg(x) | Kind::Try(x) | Kind::Field(x, _) | Kind::Assert(x) => node(x, false),
        Kind::Let(_, x) => node(x, true),
        Kind::List(xs) | Kind::Variant(_, _, xs) | Kind::CallFn(_, xs) | Kind::CallService(_, _, xs) => {
            xs.iter().for_each(|x| node(x, true));
        }
        Kind::Interp(xs) | Kind::Block(xs, _) | Kind::CallBuiltin(_, xs) | Kind::Shape(_, xs) => {
            xs.iter().for_each(|x| node(x, false));
        }
        Kind::Map(xs) => xs.iter().for_each(|(k, v)| {
            node(k, true);
            node(v, true);
        }),
        Kind::Struct(_, xs) => xs.iter().for_each(|(_, x)| node(x, true)),
        Kind::CallValue(f, xs) => {
            node(f, false);
            xs.iter().for_each(|x| node(x, true));
        }
        Kind::FromJson(x, _, xs) | Kind::Method(_, x, xs) => {
            node(x, false);
            xs.iter().for_each(|x| node(x, false));
        }
        Kind::Binary(_, a, b) | Kind::Item(_, a, b) | Kind::Index(a, b) | Kind::Key(a, b) | Kind::While(a, b) => {
            node(a, false);
            node(b, false);
        }
        Kind::If(c, yes, no) => {
            node(c, false);
            node(yes, false);
            no.iter().for_each(|x| node(x, false));
        }
        Kind::Match(x, arms) => {
            node(x, false);
            arms.iter().for_each(|(_, x)| node(x, false));
        }
        Kind::Push(p, x) | Kind::PushItem(_, p, x) | Kind::Assign(p, _, x) => {
            place(p, node);
            node(x, true);
        }
        Kind::Remove(p, x) => {
            place(p, node);
            node(x, false);
        }
        Kind::Pop(p) => place(p, node),
        Kind::Provide(layers, body) => {
            layers.iter().flat_map(|(_, args)| args).for_each(|x| node(x, true));
            node(body, false);
        }
        Kind::Return(x) => x.iter().for_each(|x| node(x, true)),
        Kind::ForRange { low, high, body, .. } => {
            node(low, false);
            node(high, false);
            node(body, false);
        }
        Kind::ForList { list: whole, body, .. } | Kind::ForMap { map: whole, body, .. } => {
            node(whole, false);
            node(body, false);
        }
    }
}
