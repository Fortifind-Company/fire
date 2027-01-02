//! What is known about the ints in the variables of a function, at one place in its code.
//!
//! The code generator keeps one of these while it goes through a function. Before a loop it first
//! goes through the loop here, without making code, to find what is true at the start of every round.

use crate::ast::BinOp;
use crate::ir::{Func, Kind, Loc, Method, Node, Place, Repr};
use crate::known::{opposite, turned, Known, ANY, LENGTH};
use crate::moves;

/// In functions with more variables, nothing is known about them, so that compiling stays fast.
const MOST_KNOWN: usize = 400;
/// A variable that changes by at most `STEPS` in each round of a loop never gets further than this
/// from where it was. Each round takes the processor some time, and so many take more than a year.
/// Several such loops can come after each other before an int is too small.
const FAR: i64 = 1 << 60;
const STEPS: i64 = 4;
/// With more variables, loops are only looked at in the simple way.
const MOST_WALKED: usize = 100;

/// One for each variable, or empty when there are too many.
#[derive(Clone, Default)]
pub struct State(Vec<Known>);

/// What a loop leaves behind.
#[derive(Default)]
struct Walk {
    /// What is known where a round ends early, and where something leaves the loop.
    rounds: Vec<State>,
    breaks: Vec<State>,
}

/// Whether evaluating this leaves every variable as it is.
pub fn calm(n: &Node) -> bool {
    let mut calm = true;
    moves::changes(n, &mut |_, _| calm = false);
    calm
}

/// Whether two nodes in one function calculate the same from the same variables.
pub fn same(a: &Node, b: &Node) -> bool {
    match (&a.kind, &b.kind) {
        (Kind::Int(a), Kind::Int(b)) => a == b,
        (Kind::Bool(a), Kind::Bool(b)) => a == b,
        (Kind::Load(a), Kind::Load(b)) => a == b && matches!(a, Loc::Local(_)),
        (Kind::Neg(a), Kind::Neg(b)) => same(a, b),
        (Kind::Field(a, i), Kind::Field(b, j)) => i == j && same(a, b),
        (Kind::Binary(p, a, b), Kind::Binary(q, c, d)) => p == q && same(a, c) && same(b, d),
        (Kind::Index(a, b), Kind::Index(c, d)) | (Kind::Item(_, a, b), Kind::Item(_, c, d)) => same(a, c) && same(b, d),
        (Kind::Method(Method::ListLen, a, _), Kind::Method(Method::ListLen, b, _)) => same(a, b),
        _ => false,
    }
}

/// The variable in `i`, `i + 2` or `i - 2`, and how much is added to it.
fn shifted(n: &Node) -> Option<(usize, i64)> {
    let local = |n: &Node| if let Kind::Load(Loc::Local(i)) = n.kind { Some(i) } else { None };
    match &n.kind {
        Kind::Binary(BinOp::Add, a, b) => match (&a.kind, &b.kind) {
            (Kind::Int(by), _) => Some((local(b)?, *by)),
            (_, Kind::Int(by)) => Some((local(a)?, *by)),
            _ => None,
        },
        Kind::Binary(BinOp::Sub, a, b) => match b.kind {
            Kind::Int(by) => Some((local(a)?, by.checked_neg()?)),
            _ => None,
        },
        _ => Some((local(n)?, 0)),
    }
}

impl State {
    /// For a function with this many variables.
    pub fn new(variables: usize) -> State {
        State(vec![ANY; if variables <= MOST_KNOWN { variables } else { 0 }])
    }

    /// For a function whose code is put into this one.
    pub fn inside(&self, variables: usize) -> State {
        State(vec![ANY; if self.0.is_empty() { 0 } else { variables }])
    }

    pub fn of(&self, slot: usize) -> Known {
        self.0.get(slot).copied().unwrap_or(ANY)
    }

    /// This variable has a new value.
    pub fn set(&mut self, slot: usize, known: Known) {
        self.changed(slot);
        self.learn(slot, known);
    }

    /// More is known about the value that this variable has.
    pub fn learn(&mut self, slot: usize, known: Known) {
        if let Some(k) = self.0.get_mut(slot) {
            *k = known;
        }
    }

    /// Nothing is known anymore about this variable, or about the length of the list in it.
    pub fn changed(&mut self, slot: usize) {
        self.0.iter_mut().for_each(|k| *k = k.without(slot));
        self.learn(slot, ANY);
    }

    /// Something in here may have run or not.
    pub fn unsure(&mut self, n: &Node) {
        let mut slots = vec![];
        moves::changes(n, &mut |i, _| slots.push(i));
        slots.into_iter().for_each(|i| self.changed(i));
    }

    /// Two ways come together: only what is known in both still is.
    pub fn meet(&mut self, other: &State) {
        self.0.iter_mut().zip(&other.0).for_each(|(k, other)| *k = k.or(*other));
    }

    /// What is known about a node without evaluating it.
    pub fn about(&self, n: &Node) -> Known {
        match &n.kind {
            Kind::Int(i) => Known::between(*i, *i),
            Kind::Load(Loc::Local(i)) => self.of(*i),
            Kind::Neg(x) => match x.kind {
                Kind::Int(i) if i > i64::MIN => Known::between(-i, -i),
                _ => ANY,
            },
            Kind::Method(Method::ListLen, x, _) => self.length_of(x),
            Kind::Binary(op, a, b) => Known::result(*op, self.about(a), self.about(b)).0,
            _ => ANY,
        }
    }

    pub fn length_of(&self, list: &Node) -> Known {
        match list.kind {
            Kind::Load(Loc::Local(i)) if !self.0.is_empty() => Known { len_of: Some(i as u32), ..LENGTH },
            _ => LENGTH,
        }
    }

    /// The same for the value of a node that was just evaluated, which can be one of two.
    fn result(&self, f: &Func, n: &Node) -> Known {
        match &n.kind {
            _ if f.repr(n.ty) != Repr::Int || !calm(n) => ANY,
            Kind::Block(xs, true) if xs.len() == 1 => self.result(f, &xs[0]),
            Kind::If(c, yes, Some(no)) => {
                let (mut a, mut b) = (self.clone(), self.clone());
                a.assume(f, c, true);
                b.assume(f, c, false);
                a.result(f, yes).or(b.result(f, no))
            }
            _ => self.about(n),
        }
    }

    /// This index is inside the list in a variable, because that was checked.
    pub fn checked(&mut self, list: usize, index: &Node) {
        let Some((slot, by)) = shifted(index) else { return };
        let Some(k) = self.0.get(slot).copied() else { return };
        // The largest index is less than the largest length, and both are far from overflowing.
        let (least, most) = (by.saturating_neg(), LENGTH.high.saturating_sub(by));
        if least <= most {
            self.learn(slot, k.when(BinOp::Eq, Known { inside: Some((list as u32, by)), ..Known::between(least, most) }));
        }
    }

    /// This was evaluated and changed nothing, so all the indexes that it always looks up are right.
    fn passed(&mut self, n: &Node) {
        match &n.kind {
            Kind::Index(list, i) | Kind::Item(_, list, i) => {
                self.passed(list);
                self.passed(i);
                if let Kind::Load(Loc::Local(list)) = list.kind {
                    self.checked(list, i);
                }
            }
            Kind::Binary(BinOp::And | BinOp::Or | BinOp::Coalesce, a, _) | Kind::If(a, ..) => self.passed(a),
            Kind::Binary(_, a, b) => {
                self.passed(a);
                self.passed(b);
            }
            Kind::Not(x) | Kind::Neg(x) | Kind::Field(x, _) => self.passed(x),
            _ => {}
        }
    }

    /// Goes on with what is known when this condition was true, or when it was false.
    pub fn assume(&mut self, f: &Func, c: &Node, truth: bool) {
        if calm(c) {
            self.narrow(f, c, truth);
        }
    }

    fn narrow(&mut self, f: &Func, c: &Node, truth: bool) {
        match &c.kind {
            Kind::Not(x) => self.narrow(f, x, !truth),
            Kind::Binary(op @ (BinOp::And | BinOp::Or), l, r) if truth == (*op == BinOp::And) => {
                self.narrow(f, l, truth);
                self.narrow(f, r, truth);
            }
            Kind::Binary(op, l, r) if op.is_comparison() && f.repr(l.ty) == Repr::Int && f.repr(r.ty) == Repr::Int => {
                self.passed(c);
                let op = if truth { *op } else { opposite(*op) };
                let (a, b) = (self.about(l), self.about(r));
                for (n, k) in [(l, a.when(op, b)), (r, b.when(turned(op), a))] {
                    if let Kind::Load(Loc::Local(i)) = n.kind {
                        self.learn(i, k);
                    }
                }
            }
            _ => self.passed(c),
        }
    }

    // ---- loops ----

    /// These parts run any number of times. A variable that only grows stays at least what it was,
    /// and one that only gets smaller at most. One that counts stays near it.
    fn repeat(&mut self, parts: &[&Node]) {
        let mut all = vec![];
        parts.iter().for_each(|n| moves::changes(n, &mut |i, how| all.push((i, how))));
        // First forget everything that changes, because a step can depend on it too.
        let before = self.clone();
        all.iter().for_each(|(slot, _)| self.changed(*slot));
        let mut stays: Vec<(usize, bool, bool, i64)> = vec![];
        for (slot, how) in &all {
            let (up, down, steps) = match how {
                Some((op @ (BinOp::Add | BinOp::Sub), x)) => {
                    let by = self.about(x);
                    let (up, down) = (by.low >= 0, by.high <= 0);
                    let steps = by.high.max(by.low.saturating_neg());
                    if *op == BinOp::Add { (up, down, steps) } else { (down, up, steps) }
                }
                _ => (false, false, i64::MAX),
            };
            match stays.iter_mut().find(|s| s.0 == *slot) {
                Some(s) => (s.1, s.2, s.3) = (s.1 && up, s.2 && down, s.3.saturating_add(steps)),
                None => stays.push((*slot, up, down, steps)),
            }
        }
        for (slot, up, down, steps) in stays {
            let (mut k, old) = (self.of(slot), all.iter().fold(before.of(slot), |k, (i, _)| k.without(*i)));
            if steps <= STEPS {
                (k.low, k.high) = (old.low.saturating_sub(FAR), old.high.saturating_add(FAR));
            }
            if up {
                k.low = old.low;
            }
            if down {
                (k.high, k.inside) = (old.high, old.within());
            }
            self.learn(slot, k);
        }
    }

    /// Before a loop. Goes on with what is known at the start of every round, before `test`, and
    /// returns what is known after the loop. `begin` says what else is known in a round.
    pub fn every_round(&mut self, f: &Func, test: Option<&Node>, body: &Node, begin: &[(usize, Known)]) -> State {
        let before = self.clone();
        let parts: Vec<&Node> = test.into_iter().chain([body]).collect();
        self.repeat(&parts);
        begin.iter().for_each(|(slot, _)| self.changed(*slot));
        if self.0.len() > MOST_WALKED {
            return self.clone();
        }
        // A guess is right when it is true before the loop and a round keeps it true.
        let mut guess = before.clone();
        for round in 0..5 {
            let mut walk = Walk::default();
            let mut state = guess.clone();
            begin.iter().for_each(|(slot, known)| state.set(*slot, *known));
            if let Some(c) = test {
                walk.go(f, &mut state, c);
                state.assume(f, c, true);
            }
            if walk.go(f, &mut state, body) {
                walk.rounds.push(state);
            }
            let mut next = before.clone();
            walk.rounds.iter().for_each(|s| next.meet(s));
            if guess.0.iter().zip(&next.0).all(|(a, b)| a.covers(*b)) {
                // Both are right, so together they say the most.
                self.0.iter_mut().zip(&guess.0).for_each(|(k, g)| *k = k.when(BinOp::Eq, *g));
                let mut after = self.clone();
                if let Some(c) = test {
                    walk.go(f, &mut after, c);
                    after.assume(f, c, false);
                }
                walk.breaks.iter().for_each(|s| after.meet(s));
                return after;
            }
            guess.0.iter_mut().zip(&next.0).for_each(|(k, next)| *k = k.wider(*next, round == 0));
        }
        self.clone()
    }
}

impl Walk {
    /// Goes through code. Returns whether what comes after it can run.
    fn go(&mut self, f: &Func, s: &mut State, n: &Node) -> bool {
        match &n.kind {
            Kind::Break => self.breaks.push(s.clone()),
            Kind::Continue => self.rounds.push(s.clone()),
            Kind::Return(_) => {}
            Kind::Block(xs, _) => return xs.iter().all(|x| self.go(f, s, x)),
            Kind::Let(slot, x) => {
                if !self.go(f, s, x) {
                    return false;
                }
                let known = s.result(f, x);
                s.set(*slot, known);
                return true;
            }
            Kind::Assign(Place { root: Loc::Local(slot), steps, .. }, op, x) if steps.is_empty() => {
                if !self.go(f, s, x) {
                    return false;
                }
                let mut known = s.result(f, x);
                if let Some(op) = op {
                    known = if f.repr(x.ty) == Repr::Int { Known::result(*op, s.of(*slot), known).0 } else { ANY };
                }
                s.set(*slot, known);
                return true;
            }
            Kind::If(c, yes, no) => {
                self.go(f, s, c);
                let mut other = s.clone();
                s.assume(f, c, true);
                other.assume(f, c, false);
                let a = self.go(f, s, yes);
                let b = no.as_ref().is_none_or(|no| self.go(f, &mut other, no));
                match (a, b) {
                    (true, true) => s.meet(&other),
                    (false, true) => *s = other,
                    _ => {}
                }
                return a || b;
            }
            Kind::Match(x, arms) => {
                if !self.go(f, s, x) {
                    return false;
                }
                let before = std::mem::take(s);
                let mut after: Option<State> = None;
                for (pat, body) in arms {
                    let mut s = before.clone();
                    moves::binds(pat, &mut |i| s.changed(i));
                    if self.go(f, &mut s, body) {
                        match &mut after {
                            Some(after) => after.meet(&s),
                            None => after = Some(s),
                        }
                    }
                }
                let alive = after.is_some();
                *s = after.unwrap_or(before);
                return alive;
            }
            Kind::While(..) | Kind::ForRange { .. } | Kind::ForList { .. } | Kind::ForMap { .. } => {
                s.repeat(&[n]);
                return true;
            }
            _ if calm(n) && !moves::jumps(n) => {
                s.passed(n);
                return true;
            }
            _ => {
                s.unsure(n);
                if moves::jumps(n) {
                    self.rounds.push(s.clone());
                    self.breaks.push(s.clone());
                }
                return true;
            }
        }
        false
    }
}
