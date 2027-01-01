//! Random inputs for tests with parameters, and simpler versions of an input that failed.

use crate::check::Type;
use crate::runtime::Value;
use crate::text::Text;
use crate::values::Key;
use std::rc::Rc;

/// How to make values of a type.
pub enum Gen {
    Int,
    Float,
    Bool,
    Str,
    Bytes,
    Floats,
    Unit,
    /// `None` when items would nest too deeply, so the list stays empty.
    List(Option<Box<Gen>>),
    Opt(Option<Box<Gen>>),
    Map(Option<Box<(Gen, Gen)>>),
    Struct(usize, Vec<Gen>),
    /// The type, then each usable variant with its values.
    Enum(Type, usize, Vec<(usize, Vec<Gen>)>),
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// A number from 0 up to, but not including, `n`.
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let r = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((r as u128 * n as u128) >> 64) as usize
    }
}

const CHARS: &[char] = &['a', 'b', 'c', 'x', 'Z', '0', '7', ' ', ' ', '-', ',', '"', '\n', 'é', '火'];

impl Gen {
    /// `size` starts small and grows, so simple inputs are tried first.
    pub fn make(&self, rng: &mut Rng, size: usize) -> Value {
        let many = |rng: &mut Rng| rng.below(size.min(20) + 1);
        match self {
            Gen::Int => {
                let limit = size * size / 8 + 2;
                Value::Int(rng.below(2 * limit + 1) as i64 - limit as i64)
            }
            Gen::Float => {
                let limit = size * 8 + 8;
                Value::Float((rng.below(2 * limit + 1) as f64 - limit as f64) / 8.0)
            }
            Gen::Bool => Value::Bool(rng.below(2) == 0),
            Gen::Unit => Value::Unit,
            Gen::Str => {
                let n = many(rng);
                Value::Str(Text::from((0..n).map(|_| CHARS[rng.below(CHARS.len())]).collect::<String>()))
            }
            Gen::Bytes => {
                let n = many(rng);
                Value::Bytes(Rc::new((0..n).map(|_| rng.below(256) as u8).collect()))
            }
            Gen::Floats => {
                let n = many(rng);
                let float = |rng: &mut Rng| if let Value::Float(f) = Gen::Float.make(rng, size) { f } else { 0.0 };
                Value::Floats(Rc::new((0..n).map(|_| float(rng)).collect()))
            }
            Gen::List(None) => Value::List(Rc::default()),
            Gen::List(Some(g)) => {
                let n = many(rng);
                Value::list((0..n).map(|_| g.make(rng, size)).collect())
            }
            Gen::Opt(Some(g)) if rng.below(4) > 0 => Value::Some(Rc::new(g.make(rng, size))),
            Gen::Opt(_) => Value::None,
            Gen::Map(None) => Value::Map(Rc::default()),
            Gen::Map(Some(kv)) => {
                let n = many(rng);
                Value::Map(Rc::new((0..n).map(|_| (Key(kv.0.make(rng, size)), kv.1.make(rng, size))).collect()))
            }
            Gen::Struct(id, fields) => {
                Value::Struct(*id as u32, fields.iter().map(|g| g.make(rng, size)).collect())
            }
            Gen::Enum(_, id, variants) => {
                let (i, parts) = &variants[rng.below(variants.len())];
                Value::Variant(*i as u16, *id as u32, parts.iter().map(|g| g.make(rng, size)).collect())
            }
        }
    }

    /// Simpler values than `v`, the simplest first.
    pub fn simpler(&self, v: &Value) -> Vec<Value> {
        match (self, v) {
            (_, Value::Int(n)) => {
                let mut out = Vec::new();
                if *n < 0 {
                    out.push(-n);
                }
                if *n != 0 {
                    out.extend([0, n / 2, n - n.signum()].iter().filter(|x| *x != n));
                }
                out.dedup();
                out.into_iter().map(Value::Int).collect()
            }
            (_, Value::Float(f)) => {
                let mut out = Vec::new();
                if *f < 0.0 {
                    out.push(-f);
                }
                if *f != 0.0 {
                    // Whole numbers are simpler than fractions.
                    let smaller = [0.0, (f / 2.0).trunc(), f.trunc(), f - f.signum()];
                    out.extend(smaller.iter().filter(|x| x.abs() < f.abs()));
                }
                out.into_iter().map(Value::Float).collect()
            }
            (_, Value::Bool(true)) => vec![Value::Bool(false)],
            (_, Value::Str(s)) => {
                let chars: Vec<char> = s.chars().collect();
                let mut out = shorter(&chars);
                for i in (0..chars.len()).filter(|i| chars[*i] != 'a') {
                    let mut plain = chars.clone();
                    plain[i] = 'a';
                    out.push(plain);
                }
                out.into_iter().map(|c| Value::Str(Text::from(c.into_iter().collect::<String>()))).collect()
            }
            (_, Value::Bytes(b)) => {
                let mut out = shorter(b);
                for i in (0..b.len()).filter(|i| b[*i] != 0) {
                    let mut plain = (**b).clone();
                    plain[i] = 0;
                    out.push(plain);
                }
                out.into_iter().map(|b| Value::Bytes(Rc::new(b))).collect()
            }
            (_, Value::Floats(f)) => shorter(f).into_iter().map(|f| Value::Floats(Rc::new(f))).collect(),
            (Gen::List(Some(g)), Value::List(_) | Value::Ints(_) | Value::Reals(_) | Value::Bools(_) | Value::Rows(_)) => {
                let l = v.unpacked();
                let mut out = shorter(&l);
                out.extend(one_simpler(&mut l.iter().map(|v| (&**g, v))));
                out.into_iter().map(Value::list).collect()
            }
            (Gen::Opt(Some(g)), Value::Some(v)) => {
                let inner = g.simpler(v).into_iter().map(|v| Value::Some(Rc::new(v)));
                std::iter::once(Value::None).chain(inner).collect()
            }
            (Gen::Map(Some(kv)), Value::Map(m)) => {
                let pairs: Vec<(Value, Value)> = m.iter().map(|(k, v)| (k.0.clone(), v.clone())).collect();
                let mut out = shorter(&pairs);
                for (i, (k, v)) in pairs.iter().enumerate() {
                    let keys = kv.0.simpler(k).into_iter().map(|k| (k, v.clone()));
                    let values = kv.1.simpler(v).into_iter().map(|v| (k.clone(), v));
                    for pair in keys.chain(values) {
                        let mut next = pairs.clone();
                        next[i] = pair;
                        out.push(next);
                    }
                }
                let map = |ps: Vec<(Value, Value)>| ps.into_iter().map(|(k, v)| (Key(k), v)).collect();
                // Two keys can become equal, which must not count as progress forever.
                out.into_iter().map(|ps| Value::Map(Rc::new(map(ps)))).filter(|n| n != v).collect()
            }
            (Gen::Struct(_, gens), Value::Struct(id, fields)) => one_simpler(&mut gens.iter().zip(fields.iter()))
                .into_iter()
                .map(|f| Value::Struct(*id, f.into()))
                .collect(),
            (Gen::Enum(ty, _, variants), Value::Variant(i, id, parts)) => {
                let Some((_, gens)) = variants.iter().find(|(n, _)| *n == *i as usize) else { return vec![] };
                let bare = variants.iter().filter(|(n, g)| g.is_empty() && (*n < *i as usize || !parts.is_empty()));
                let mut out: Vec<Value> = bare.map(|(n, _)| Value::Variant(*n as u16, *id, vec![].into())).collect();
                // A tree can shrink to one of its branches.
                let same = |g: &Gen| matches!(g, Gen::Enum(t, ..) if t == ty);
                out.extend(gens.iter().zip(parts.iter()).filter(|(g, _)| same(g)).map(|(_, v)| v.clone()));
                let inner = one_simpler(&mut gens.iter().zip(parts.iter()));
                out.extend(inner.into_iter().map(|p| Value::Variant(*i, *id, p.into())));
                out
            }
            _ => vec![],
        }
    }
}

/// Nothing, each half, then everything but one item.
fn shorter<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    let n = items.len();
    let mut out = Vec::new();
    if n > 0 {
        out.push(vec![]);
    }
    if n > 2 {
        out.push(items[..n / 2].to_vec());
        out.push(items[n / 2..].to_vec());
    }
    if n > 1 {
        out.extend((0..n).map(|i| [&items[..i], &items[i + 1..]].concat()));
    }
    out
}

/// The values with one of them made simpler, in every way.
pub fn one_simpler<'a>(values: &mut dyn Iterator<Item = (&'a Gen, &'a Value)>) -> Vec<Vec<Value>> {
    let all: Vec<_> = values.collect();
    let mut out = Vec::new();
    for (i, (g, v)) in all.iter().enumerate() {
        for s in g.simpler(v) {
            let mut next: Vec<Value> = all.iter().map(|(_, v)| (*v).clone()).collect();
            next[i] = s;
            out.push(next);
        }
    }
    out
}
