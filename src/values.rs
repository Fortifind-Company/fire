//! The two containers behind structs, enums and maps.

use crate::runtime::{total_order, Value};
use indexmap::map::{Entry, IndexMap};
use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::mem::MaybeUninit;
use std::ptr::NonNull;

/// The fields of a struct, or the values in an enum variant: a shared, counted slice in one piece
/// of memory. `jit.rs` makes and reads these itself. The count is first, like in `Rc`, and the
/// values start at `Fields::START`.
pub struct Fields(NonNull<Head>);

#[repr(C, align(16))]
struct Head {
    count: Cell<usize>,
    len: usize,
}

impl Fields {
    pub const START: usize = size_of::<Head>();

    fn layout(len: usize) -> Layout {
        let size = Self::START + len * size_of::<Value>();
        Layout::from_size_align(size, align_of::<Head>()).expect("fields fit in memory")
    }

    /// Room for `len` values, with a count of 1. The caller must write all of them.
    pub fn allocate(len: usize) -> *mut u8 {
        let layout = Self::layout(len);
        unsafe {
            let p = alloc(layout);
            if p.is_null() {
                handle_alloc_error(layout);
            }
            p.cast::<Head>().write(Head { count: Cell::new(1), len });
            p
        }
    }

    /// Each field from its number.
    pub fn make<E>(len: usize, mut each: impl FnMut(usize) -> Result<Value, E>) -> Result<Fields, E> {
        let fields = Fields(NonNull::new(Fields::allocate(len).cast()).expect("allocated"));
        unsafe { std::slice::from_raw_parts_mut(fields.values().cast::<MaybeUninit<Value>>(), len) }
            .fill_with(|| MaybeUninit::new(Value::Unit));
        for i in 0..len {
            let v = each(i)?;
            unsafe { fields.values().add(i).write(v) };
        }
        Ok(fields)
    }

    fn values(&self) -> *mut Value {
        unsafe { self.0.as_ptr().cast::<u8>().add(Self::START).cast() }
    }

    fn head(&self) -> &Head {
        unsafe { self.0.as_ref() }
    }

    /// The values, after making sure that nothing else shares them.
    pub fn own_mut(&mut self) -> &mut [Value] {
        self.own();
        unsafe { std::slice::from_raw_parts_mut(self.values(), self.head().len) }
    }

    /// Makes sure that nothing else shares these.
    pub fn own(&mut self) {
        if self.head().count.get() != 1 {
            *self = self.iter().cloned().collect();
        }
    }
}

impl From<Vec<Value>> for Fields {
    fn from(mut from: Vec<Value>) -> Fields {
        let p = Fields::allocate(from.len());
        let fields = Fields(NonNull::new(p.cast()).expect("allocated"));
        unsafe {
            std::ptr::copy_nonoverlapping(from.as_ptr(), fields.values(), from.len());
            // They have moved.
            from.set_len(0);
        }
        fields
    }
}

impl FromIterator<Value> for Fields {
    fn from_iter<I: IntoIterator<Item = Value>>(from: I) -> Fields {
        from.into_iter().collect::<Vec<_>>().into()
    }
}

impl Deref for Fields {
    type Target = [Value];
    fn deref(&self) -> &[Value] {
        unsafe { std::slice::from_raw_parts(self.values(), self.head().len) }
    }
}

impl Clone for Fields {
    fn clone(&self) -> Fields {
        let count = &self.head().count;
        count.set(count.get() + 1);
        Fields(self.0)
    }
}

impl Drop for Fields {
    fn drop(&mut self) {
        let (count, len) = (self.head().count.get(), self.head().len);
        self.head().count.set(count - 1);
        if count == 1 {
            unsafe {
                std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(self.values(), len));
                dealloc(self.0.as_ptr().cast(), Self::layout(len));
            }
        }
    }
}

impl std::fmt::Debug for Fields {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

/// A value in a map's key order.
#[derive(Clone, Debug)]
#[repr(transparent)]
pub struct Key(pub Value);

impl Key {
    pub fn of(v: &Value) -> &Key {
        // The same thing in memory.
        unsafe { &*(v as *const Value).cast() }
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Key) -> Ordering {
        total_order(&self.0, &other.0)
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Key) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        match (&self.0, &other.0) {
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            _ => self.cmp(other).is_eq(),
        }
    }
}

impl Eq for Key {}

/// Equal keys must have equal hashes, and `total_order` says which are equal.
impl Hash for Key {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let all = |vs: &[Value], h: &mut H| vs.iter().for_each(|v| Key::of(v).hash(h));
        match &self.0 {
            Value::Str(s) => s.hash(h),
            Value::Int(i) => i.hash(h),
            Value::Float(f) if *f == 0.0 => 0.hash(h),
            Value::Float(f) => f.to_bits().hash(h),
            Value::Bool(b) => b.hash(h),
            Value::Unit | Value::None => 0.hash(h),
            Value::Some(v) => Key::of(v).hash(h),
            Value::List(vs) => all(vs, h),
            Value::Ints(_) | Value::Reals(_) | Value::Bools(_) => {
                self.0.items().for_each(|v| Key::of(&v).hash(h));
            }
            Value::Rows(l) => l.fields().for_each(|v| Key::of(&v).hash(h)),
            Value::Struct(_, vs) => all(vs, h),
            Value::Variant(i, _, vs) => {
                i.hash(h);
                all(vs, h);
            }
            // Maps with the same number of items are compared when it matters.
            Value::Map(m) => m.len().hash(h),
            Value::Fn(f) => std::rc::Rc::as_ptr(f).hash(h),
            Value::Bytes(b) => b.hash(h),
            Value::Floats(f) => f.iter().for_each(|f| if *f == 0.0 { 0.hash(h) } else { f.to_bits().hash(h) }),
        }
    }
}

/// A map that finds keys by hash and goes over them in order. Most maps are filled and searched far
/// more often than they are gone over, so the order is only worked out when something asks for it.
#[derive(Clone, Default, Debug)]
pub struct Map {
    items: IndexMap<Key, Value, foldhash::fast::RandomState>,
    order: RefCell<Order>,
    /// Where the last key was found. Programs often use the same key again at once, to read a value
    /// and then change it.
    last: Cell<usize>,
}

/// Positions in `items`.
#[derive(Clone, Default, Debug)]
struct Order {
    /// All of them, with new ones at the end, or none when it has to start over.
    at: Vec<u32>,
    sorted: bool,
}

impl Map {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The items in any order. Unlike `iter` this changes nothing inside.
    pub fn unordered(&self) -> impl Iterator<Item = (&Key, &Value)> {
        self.items.iter()
    }

    /// The position of the key that was found last, if this is the same one.
    fn again(&self, k: &Key) -> Option<usize> {
        let last = self.last.get();
        let same = match (&self.items.get_index(last)?.0 .0, &k.0) {
            (Value::Str(a), Value::Str(b)) => a.same_key(b),
            (Value::Int(a), Value::Int(b)) => a == b,
            _ => false,
        };
        same.then_some(last)
    }

    fn find(&self, k: &Key) -> Option<usize> {
        if let Some(i) = self.again(k) {
            return Some(i);
        }
        let found = self.items.get_index_of(k)?;
        self.last.set(found);
        Some(found)
    }

    pub fn get(&self, k: &Key) -> Option<&Value> {
        self.items.get_index(self.find(k)?).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, k: &Key) -> Option<&mut Value> {
        let i = self.find(k)?;
        self.items.get_index_mut(i).map(|(_, v)| v)
    }

    /// The value of a key. A missing one is added, with unit as its value.
    pub fn place(&mut self, k: &Key) -> &mut Value {
        if let Some(i) = self.again(k) {
            return self.items.get_index_mut(i).expect("just found").1;
        }
        match self.items.entry(k.clone()) {
            Entry::Occupied(e) => {
                self.last.set(e.index());
                e.into_mut()
            }
            Entry::Vacant(e) => {
                let order = self.order.get_mut();
                // Sorting is quick when most of it is sorted already.
                if order.at.len() == e.index() {
                    order.at.push(e.index() as u32);
                }
                order.sorted = false;
                e.insert(Value::Unit)
            }
        }
    }

    pub fn remove(&mut self, k: &Key) -> Option<Value> {
        let (i, last) = (self.items.get_index_of(k)?, self.items.len() - 1);
        let order = self.order.get_mut();
        if order.sorted {
            let items = &self.items;
            let find = |i: usize| {
                let key = items.get_index(i).expect("in the map").0;
                let place = order.at.binary_search_by(|j| items.get_index(*j as usize).expect("in the map").0.cmp(key));
                place.expect("the order has all keys")
            };
            // The last item is about to move to the place of this one.
            let (gone, moved) = (find(i), find(last));
            order.at[moved] = i as u32;
            order.at.remove(gone);
        } else {
            order.at.clear();
        }
        self.items.swap_remove_index(i).map(|(_, v)| v)
    }

    /// Goes over the items, sorted by key.
    pub fn iter(&self) -> impl Iterator<Item = (&Key, &Value)> {
        let item = |i: u32| self.items.get_index(i as usize).expect("the order has the same items");
        let mut order = self.order.borrow_mut();
        if !order.sorted {
            if order.at.len() != self.len() {
                order.at = (0..self.len() as u32).collect();
            }
            order.at.sort_by(|a, b| item(*a).0.cmp(item(*b).0));
            order.sorted = true;
        }
        drop(order);
        (0..self.len()).map(move |i| item(self.order.borrow().at[i]))
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(_, v)| v)
    }
}

impl FromIterator<(Key, Value)> for Map {
    fn from_iter<I: IntoIterator<Item = (Key, Value)>>(from: I) -> Map {
        Map { items: from.into_iter().collect(), ..Default::default() }
    }
}

impl PartialEq for Map {
    fn eq(&self, other: &Map) -> bool {
        self.len() == other.len() && self.items.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}
