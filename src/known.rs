//! What is known about an int before the program runs: between which two numbers it is. Checks that
//! can never fail are left out, like the one for `n - 1` after `n > 0`, or the one for `xs[i]` in
//! `for i in 0..xs.len()`.

use crate::ast::BinOp;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Known {
    pub low: i64,
    pub high: i64,
    /// It is the length of the list in this variable.
    pub len_of: Option<u32>,
    /// With this number added, it is less than the length of the list in this variable.
    pub inside: Option<(u32, i64)>,
}

/// Nothing is known.
pub const ANY: Known = Known::between(i64::MIN, i64::MAX);
/// The length of something in memory.
pub const LENGTH: Known = Known::between(0, 1 << 48);

impl Known {
    pub const fn between(low: i64, high: i64) -> Known {
        Known { low, high, len_of: None, inside: None }
    }

    pub fn has(self, i: i64) -> bool {
        (self.low..=self.high).contains(&i)
    }

    /// The same as `inside`, which the length itself is too when 1 is taken away.
    pub fn within(self) -> Option<(u32, i64)> {
        self.len_of.map(|list| (list, -1)).or(self.inside)
    }

    /// Whether it is an index of the list in this variable.
    pub fn is_index_of(self, slot: usize) -> bool {
        self.low >= 0 && self.within().is_some_and(|(list, room)| list as usize == slot && room >= 0)
    }

    /// The list in this variable is another one, or has another length.
    pub fn without(self, slot: usize) -> Known {
        let len_of = self.len_of.filter(|list| *list as usize != slot);
        Known { len_of, inside: self.inside.filter(|(list, _)| *list as usize != slot), ..self }
    }

    /// Whether the other says at least as much.
    pub fn covers(self, other: Known) -> bool {
        let inside = |(list, room)| other.within().is_some_and(|o| o.0 == list && o.1 >= room);
        self.low <= other.low
            && self.high >= other.high
            && self.len_of.is_none_or(|_| self.len_of == other.len_of)
            && self.inside.is_none_or(inside)
    }

    /// Something that both fit in. If the bounds go on moving, they soon don't move anymore.
    pub fn wider(self, other: Known, first: bool) -> Known {
        let both = self.or(other);
        if first || both == self {
            return both;
        }
        let low = if both.low == self.low { both.low } else { [1, 0].into_iter().find(|i| *i <= both.low).unwrap_or(i64::MIN) };
        let high = if both.high == self.high { both.high } else { i64::MAX };
        Known { low, high, inside: both.inside.filter(|_| both.inside == self.inside), ..both }
    }

    /// What is known when it is one of the two.
    pub fn or(self, other: Known) -> Known {
        Known {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
            len_of: self.len_of.filter(|_| self.len_of == other.len_of),
            inside: self.within().zip(other.within()).filter(|(a, b)| a.0 == b.0).map(|(a, b)| (a.0, a.1.min(b.1))),
        }
    }

    /// What is known about the left side of a comparison that is true.
    pub fn when(mut self, op: BinOp, right: Known) -> Known {
        match op {
            BinOp::Lt => {
                self.high = self.high.min(right.high.saturating_sub(1));
                let below = right.within().and_then(|(list, room)| Some((list, room.checked_add(1)?)));
                self.inside = closest(below, self.inside);
            }
            BinOp::Le => {
                self.high = self.high.min(right.high);
                self.inside = closest(right.within(), self.inside);
            }
            BinOp::Gt => self.low = self.low.max(right.low.saturating_add(1)),
            BinOp::Ge => self.low = self.low.max(right.low),
            BinOp::Eq => {
                self.low = self.low.max(right.low);
                self.high = self.high.min(right.high);
                self.len_of = self.len_of.or(right.len_of);
                self.inside = closest(self.inside, right.inside);
            }
            BinOp::Ne if right.low == right.high && self.low == right.low => self.low = self.low.saturating_add(1),
            BinOp::Ne if right.low == right.high && self.high == right.low => self.high = self.high.saturating_sub(1),
            _ => {}
        }
        // Code that can never run. A range always has a number in it.
        if self.low > self.high { ANY } else { self }
    }

    /// What is known about the result, and whether it always fits in an int. Division by zero has
    /// its own check.
    pub fn result(op: BinOp, a: Known, b: Known) -> (Known, bool) {
        let (al, ah, bl, bh) = (a.low as i128, a.high as i128, b.low as i128, b.high as i128);
        let (low, high) = match op {
            BinOp::Add => (al + bl, ah + bh),
            BinOp::Sub => (al - bh, ah - bl),
            BinOp::Mul => {
                let all = [al * bl, al * bh, ah * bl, ah * bh];
                (all.into_iter().min().unwrap_or(0), all.into_iter().max().unwrap_or(0))
            }
            BinOp::Div if bl > 0 => (if al < 0 { al / bl } else { al / bh }, if ah < 0 { ah / bh } else { ah / bl }),
            BinOp::Rem => {
                let most = (bl.abs().max(bh.abs()) - 1).max(0);
                (if al < 0 { al.max(-most) } else { 0 }, if ah > 0 { ah.min(most) } else { 0 })
            }
            BinOp::BitAnd if al >= 0 && bl >= 0 => (0, ah.min(bh)),
            BinOp::BitAnd if al >= 0 => (0, ah),
            BinOp::BitAnd if bl >= 0 => (0, bh),
            BinOp::Shr if (0..64).contains(&bl) && bl == bh => (al >> bl, ah >> bl),
            _ => return (ANY, false),
        };
        let fits = low >= i64::MIN as i128 && high <= i64::MAX as i128;
        // A result that doesn't fit stops the program, so what goes on is always an int.
        let mut known = Known::between(low.max(i64::MIN as i128) as i64, high.min(i64::MAX as i128) as i64);
        known.inside = match op {
            BinOp::Add => {
                let less = |k: Known, by: Known| k.within().and_then(|(list, room)| Some((list, room.checked_sub(by.high)?)));
                closest(less(a, b), less(b, a))
            }
            BinOp::Sub => a.within().and_then(|(list, room)| Some((list, room.checked_add(b.low)?))),
            BinOp::Rem if b.low >= 0 && b.within().is_some() => {
                b.within().and_then(|(list, room)| Some((list, room.checked_add(1)?)))
            }
            BinOp::Div | BinOp::Rem | BinOp::BitAnd | BinOp::Shr if a.low >= 0 && b.low >= 0 => a.within(),
            _ => None,
        };
        (known, fits)
    }
}

/// Both are right, but only one can be kept.
fn closest(a: Option<(u32, i64)>, b: Option<(u32, i64)>) -> Option<(u32, i64)> {
    match (a, b) {
        (Some(a), Some(b)) if a.0 == b.0 => Some((a.0, a.1.max(b.1))),
        _ => a.or(b),
    }
}

/// The comparison that is true when this one isn't.
pub fn opposite(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Ge,
        BinOp::Le => BinOp::Gt,
        BinOp::Gt => BinOp::Le,
        BinOp::Ge => BinOp::Lt,
        BinOp::Eq => BinOp::Ne,
        BinOp::Ne => BinOp::Eq,
        op => op,
    }
}

/// The same comparison with its sides changed over.
pub fn turned(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::Le => BinOp::Ge,
        BinOp::Gt => BinOp::Lt,
        BinOp::Ge => BinOp::Le,
        op => op,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tries every pair of small numbers in every pair of small ranges.
    #[test]
    fn results_are_inside() {
        let ranges: Vec<Known> = (-5..=5).flat_map(|l| (l..=5).map(move |h| Known::between(l, h))).collect();
        let ops = [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem, BinOp::BitAnd, BinOp::Shr];
        for (a, b) in ranges.iter().flat_map(|a| ranges.iter().map(move |b| (*a, *b))) {
            for (x, y) in (a.low..=a.high).flat_map(|x| (b.low..=b.high).map(move |y| (x, y))) {
                for op in ops {
                    let v = match op {
                        BinOp::Add => x + y,
                        BinOp::Sub => x - y,
                        BinOp::Mul => x * y,
                        BinOp::Div if y != 0 => x / y,
                        BinOp::Rem if y != 0 => x % y,
                        BinOp::BitAnd => x & y,
                        BinOp::Shr if y >= 0 => x >> y,
                        _ => continue,
                    };
                    assert!(Known::result(op, a, b).0.has(v), "{x} {op:?} {y} = {v}, not in {:?}", Known::result(op, a, b));
                }
                for (op, holds) in [
                    (BinOp::Lt, x < y),
                    (BinOp::Le, x <= y),
                    (BinOp::Gt, x > y),
                    (BinOp::Ge, x >= y),
                    (BinOp::Eq, x == y),
                    (BinOp::Ne, x != y),
                ] {
                    let op = if holds { op } else { opposite(op) };
                    assert!(a.when(op, b).has(x) && b.when(turned(op), a).has(y), "{x} {op:?} {y}");
                }
            }
        }
    }

    /// Code behind conditions that contradict each other is compiled too.
    #[test]
    fn contradictions() {
        let known = Known::between(1, 3).when(BinOp::Lt, Known::between(0, 1));
        assert_eq!(known, ANY);
        assert_eq!(Known::between(2, 2).when(BinOp::Ne, Known::between(2, 2)), ANY);
        assert_eq!(ANY.when(BinOp::Gt, Known::between(i64::MAX, i64::MAX)).high, i64::MAX);
        let ranges = [ANY, LENGTH, known, Known::between(0, 0), Known::between(i64::MAX, i64::MAX), Known::between(i64::MIN, i64::MIN)];
        let ops = [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem, BinOp::BitAnd, BinOp::Shr];
        for (a, b) in ranges.iter().flat_map(|a| ranges.iter().map(move |b| (*a, *b))) {
            for op in ops {
                let k = Known::result(op, a, b).0;
                assert!(k.low <= k.high, "{a:?} {op:?} {b:?} is {k:?}");
            }
        }
    }

    /// Tries what is known about numbers below the length of a list.
    #[test]
    fn inside_a_list() {
        let inside = |k: Known, v: i64, len: i64| {
            k.has(v) && k.len_of.is_none_or(|_| v == len) && k.inside.is_none_or(|(_, room)| v + room < len)
        };
        for (len, x) in (0..6i64).flat_map(|len| (-3..8i64).map(move |x| (len, x))) {
            let whole = Known { len_of: Some(1), ..LENGTH };
            let mut all = vec![(whole, len)];
            for room in (-4..4).filter(|room| x + room < len) {
                all.push((Known { inside: Some((1, room)), ..Known::between(x.min(0), 9) }, x));
            }
            for ((k, v), (low, high)) in all.iter().flat_map(|a| (-3..5).flat_map(|l| (l..5).map(move |h| (l, h))).map(move |b| (*a, b))) {
                for y in low..=high {
                    let other = Known::between(low, high);
                    let mut results = vec![(BinOp::Add, v + y), (BinOp::Sub, v - y), (BinOp::Mul, v * y), (BinOp::BitAnd, v & y)];
                    if y != 0 {
                        results.extend([(BinOp::Div, v / y), (BinOp::Rem, v % y)]);
                    }
                    if y >= 0 {
                        results.push((BinOp::Shr, v >> y));
                    }
                    for (op, result) in results {
                        assert!(inside(Known::result(op, k, other).0, result, len), "{v} {op:?} {y}, length {len}, {k:?}");
                    }
                    if v != 0 {
                        assert!(inside(Known::result(BinOp::Rem, other, k).0, y % v, len), "{y} % {v}, length {len}, {k:?}");
                    }
                    for (op, holds) in [(BinOp::Lt, y < v), (BinOp::Le, y <= v), (BinOp::Eq, y == v), (BinOp::Ne, y != v)] {
                        let op = if holds { op } else { opposite(op) };
                        assert!(inside(other.when(op, k), y, len) && inside(k.when(turned(op), other), v, len), "{y} {op:?} {v}");
                    }
                }
            }
        }
    }

    #[test]
    fn large_numbers() {
        let most = Known::between(i64::MAX, i64::MAX);
        let least = Known::between(i64::MIN, i64::MIN);
        let one = Known::between(1, 1);
        assert!(!Known::result(BinOp::Add, most, one).1 && !Known::result(BinOp::Sub, least, one).1);
        assert!(!Known::result(BinOp::Mul, least, Known::between(-1, 1)).1);
        assert!(!Known::result(BinOp::Add, ANY, one).1 && Known::result(BinOp::Add, ANY.when(BinOp::Lt, ANY), one).1);
        assert!(Known::result(BinOp::Sub, ANY.when(BinOp::Ge, Known::between(2, 2)), Known::between(2, 2)).1);
    }
}
