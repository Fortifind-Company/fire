//! What can be tested once before a loop starts, instead of in every round.
//!
//! In `for k in 0..n { s += a[i * n + k] }` the index grows by the same amount in every round. When
//! it is inside the list in the first round and in the last, it always is, and nothing on the way to
//! it can overflow either. The same goes for everything that is made of the loop's variable and
//! numbers that stay the same, with `+`, `-` and `*`. So the loop is there twice: without checks for
//! when the test before it says yes, and as usual for when it says no, which finds the exact error.
//!
//! A row like `grid[y]` in a loop over `x` is the same in every round, so it is looked up once.

use crate::ast::BinOp;
use crate::ir::{Func, Kind, Loc, Method, Node, Place, Repr, Step};
use crate::known::Known;
use crate::moves;
use crate::state::{same, State};

/// Loops with more code than this are only there once.
const MOST: usize = 250;

pub struct Plan<'p> {
    /// Calculations that may not overflow.
    pub fits: Vec<&'p Node>,
    /// A list in a variable or the number of a row, the index, and what needs the item.
    pub inside: Vec<(List, &'p Node, User)>,
    pub rows: Vec<Row<'p>>,
    /// Variables that get a new value in every round, which can be worked out before the loop.
    pub lets: Vec<(usize, &'p Node)>,
}

/// The node that reads an item, or the index of an item that changes, and whether it changes. One
/// node can be both: in `a[b[i]] = 1` it is `b[i]`.
pub type User = (*const Node, bool);

#[derive(Clone, Copy, PartialEq)]
pub enum List {
    Variable(usize),
    Row(usize),
}

pub struct Row<'p> {
    /// The variable with the list of lists.
    pub slot: usize,
    pub index: &'p Node,
    /// Whether the loop changes its items.
    pub changes: bool,
}

struct Look<'a, 'p> {
    f: &'p Func,
    /// The variable of the loop.
    slot: usize,
    /// The ones that its body changes.
    changing: Vec<usize>,
    /// Whether the list in a variable stays in its place.
    held: &'a dyn Fn(usize) -> bool,
    /// Lists of lists that are only used row by row, always with a row that stays the same.
    by_row: Vec<usize>,
    /// What is known in every round.
    known: State,
    plan: Plan<'p>,
}

/// What to test before a loop over a range, if that makes sense.
pub fn plan<'p>(f: &'p Func, slot: usize, body: &'p Node, known: State, held: &dyn Fn(usize) -> bool) -> Option<Plan<'p>> {
    if size(body)? > MOST {
        return None;
    }
    let mut changing = vec![];
    moves::changes(body, &mut |i, _| changing.push(i));
    if changing.contains(&slot) {
        return None;
    }
    let plan = Plan { fits: vec![], inside: vec![], rows: vec![], lets: vec![] };
    let mut look = Look { f, slot, changing, held, by_row: vec![], known, plan };
    look.lets(body);
    let mut lists = vec![];
    rows_of(body, &mut |list, _, _| lists.push(list));
    lists.sort_unstable();
    lists.dedup();
    look.by_row = lists.into_iter().filter(|list| !look.changing.contains(list) && look.only_rows(body, *list)).collect();
    look.go(body);
    let plan = look.plan;
    (!plan.inside.is_empty() || !plan.rows.is_empty()).then_some(plan)
}

/// How much code this is, or none when there is another loop in it.
fn size(n: &Node) -> Option<usize> {
    let mut sum = match n.kind {
        Kind::While(..) | Kind::ForRange { .. } | Kind::ForList { .. } | Kind::ForMap { .. } => return None,
        _ => Some(1),
    };
    moves::parts(n, &mut |x, _| sum = sum.and_then(|sum| Some(sum + size(x)?)), &mut |_| {});
    sum
}

/// Gives each `list[row][item]` that is read or changed: the variable, the row and the item.
fn row_item(n: &Node) -> Option<(usize, &Node, &Node)> {
    match &n.kind {
        Kind::Index(whole, i) | Kind::Item(_, whole, i) => match &whole.kind {
            Kind::Index(list, row) => match list.kind {
                Kind::Load(Loc::Local(slot)) => Some((slot, row, i)),
                _ => None,
            },
            _ => None,
        },
        Kind::Assign(Place { root: Loc::Local(slot), steps, .. }, ..) => match steps.as_slice() {
            [Step::Index(row), Step::Index(i) | Step::Item(_, i)] => Some((*slot, row, i)),
            _ => None,
        },
        _ => None,
    }
}

fn rows_of<'p>(n: &'p Node, found: &mut dyn FnMut(usize, &'p Node, &'p Node)) {
    if let Some((slot, row, i)) = row_item(n) {
        found(slot, row, i);
    }
    moves::parts(n, &mut |x, _| rows_of(x, found), &mut |_| {});
}

/// Whether an int is worked out here in a way that could overflow.
fn is_sum(n: &Node) -> bool {
    matches!(n.kind, Kind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul, ..))
}

impl<'p> Look<'_, 'p> {
    /// Finds the variables that the body sets once, with `let`, to something that `steps` allows.
    fn lets(&mut self, body: &'p Node) {
        let Kind::Block(xs, _) = &body.kind else { return };
        for x in xs {
            if let Kind::Let(slot, x) = &x.kind {
                if self.changing.iter().filter(|i| *i == slot).count() == 1 && self.steps(x).is_some() {
                    self.plan.lets.push((*slot, x));
                }
            }
        }
    }

    /// Whether this is made of the loop's variable and numbers that stay the same, so that it
    /// changes by the same amount in every round. Says if the loop's variable is in it.
    fn steps(&self, n: &Node) -> Option<bool> {
        if self.f.repr(n.ty) != Repr::Int {
            return None;
        }
        match &n.kind {
            Kind::Int(_) => Some(false),
            Kind::Load(Loc::Local(i)) if *i == self.slot => Some(true),
            Kind::Load(Loc::Local(i)) => match self.plan.lets.iter().find(|(slot, _)| slot == i) {
                Some((_, x)) => self.steps(x),
                None => (!self.changing.contains(i)).then_some(false),
            },
            Kind::Method(Method::ListLen, list, _) => match list.kind {
                Kind::Load(Loc::Local(i)) if (self.held)(i) => Some(false),
                _ => None,
            },
            Kind::Binary(BinOp::Add | BinOp::Sub, a, b) => Some(self.steps(a)? | self.steps(b)?),
            Kind::Binary(BinOp::Mul, a, b) => {
                let (a, b) = (self.steps(a)?, self.steps(b)?);
                (!(a && b)).then_some(a || b)
            }
            _ => None,
        }
    }

    /// Whether the variable is only used like this in the loop: `list[row][item]`, with rows that
    /// stay the same. So nothing changes which rows there are, or how long they are.
    fn only_rows(&self, n: &Node, list: usize) -> bool {
        let mut fine = true;
        if let Some((slot, row, i)) = row_item(n).filter(|r| r.0 == list) {
            let Kind::Assign(place, _, x) = &n.kind else {
                return slot == list && self.steps(row) == Some(false) && self.only_rows(i, list);
            };
            return self.steps(row) == Some(false)
                && matches!(self.f.repr(place.ty), Repr::Int | Repr::Float | Repr::Bool)
                && self.only_rows(i, list)
                && self.only_rows(x, list);
        }
        moves::parts(n, &mut |_, _| {}, &mut |slot| fine &= slot != list);
        moves::parts(n, &mut |x, _| fine = fine && self.only_rows(x, list), &mut |_| {});
        fine
    }

    /// Whether this depends on which round it is.
    fn moving(&self, n: &Node) -> bool {
        let is = |i: usize| i == self.slot || self.plan.lets.iter().any(|(slot, x)| *slot == i && self.steps(x) == Some(true));
        let mut found = false;
        moves::parts(n, &mut |_, _| {}, &mut |slot| found |= is(slot));
        moves::parts(n, &mut |x, _| found = found || self.moving(x), &mut |_| {});
        found
    }

    fn all(&mut self, n: &'p Node) {
        moves::parts(n, &mut |x, _| self.go(x), &mut |_| {});
    }

    fn go(&mut self, n: &'p Node) {
        // What a condition on the loop's variable guards would often fail the test: `if x > 0 { row[x - 1] }`.
        match &n.kind {
            Kind::If(c, ..) | Kind::Match(c, _) | Kind::Binary(BinOp::And | BinOp::Or | BinOp::Coalesce, c, _) if self.moving(c) => {
                return self.go(c);
            }
            _ => {}
        }
        if let Some((slot, row, i)) = row_item(n) {
            let changes = matches!(n.kind, Kind::Assign(..));
            let open = self.f.is_open(if let Kind::Assign(p, ..) = &n.kind { p.ty } else { n.ty });
            let read_only = (self.held)(slot) && self.steps(row) == Some(false);
            if !open && (read_only || self.by_row.contains(&slot)) {
                let found = self.plan.rows.iter().position(|r| r.slot == slot && same(r.index, row));
                let at = found.unwrap_or(self.plan.rows.len());
                match self.plan.rows.get_mut(at) {
                    Some(r) => r.changes |= changes,
                    None => self.plan.rows.push(Row { slot, index: row, changes }),
                }
                self.index(List::Row(at), i, (if changes { i } else { n }, changes));
                if let Kind::Assign(_, _, x) = &n.kind {
                    self.go(x);
                }
                return;
            }
        }
        match &n.kind {
            Kind::Index(list, i) | Kind::Item(_, list, i) => match list.kind {
                Kind::Load(Loc::Local(slot)) if (self.held)(slot) => self.index(List::Variable(slot), i, (n, false)),
                _ => self.all(n),
            },
            Kind::Assign(Place { root: Loc::Local(slot), steps, .. }, _, x) if (self.held)(*slot) => match steps.as_slice() {
                [Step::Index(i) | Step::Item(_, i)] | [Step::Index(i), Step::Field(..)] => {
                    self.index(List::Variable(*slot), i, (i, true));
                    self.go(x);
                }
                _ => self.all(n),
            },
            Kind::Binary(..) if is_sum(n) && self.steps(n).is_some() => {
                if !self.fits(n) {
                    self.plan.fits.push(n);
                }
            }
            _ => self.all(n),
        }
    }

    fn index(&mut self, list: List, i: &'p Node, user: User) {
        if self.steps(i).is_none() {
            return self.go(i);
        }
        let known = matches!(list, List::Variable(slot) if self.known.about(i).is_index_of(slot));
        if !known {
            self.plan.inside.push((list, i, user));
        } else if !self.fits(i) {
            self.plan.fits.push(i);
        }
    }

    /// Whether everything in here is known to fit in an int.
    fn fits(&self, n: &Node) -> bool {
        match &n.kind {
            Kind::Binary(op, a, b) if is_sum(n) => {
                self.fits(a) && self.fits(b) && Known::result(*op, self.known.about(a), self.known.about(b)).1
            }
            _ => true,
        }
    }
}
