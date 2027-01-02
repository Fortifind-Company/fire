//! The two containers behind structs, enums and maps.

use crate::runtime::{total_order, Value};
use indexmap::map::{Entry, IndexMap};
use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::hash::{BuildHasher, Hash, Hasher};
use std::ops::Deref;
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::sync::OnceLock;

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
///
/// All keys of a map have one type and so have all values. So only one of the first three has items.
#[derive(Clone, Default, Debug)]
#[repr(C)]
pub struct Map {
    /// For keys that are ints and values that are numbers, which need no tags.
    numbers: Table<u64>,
    /// For other values of keys that are ints.
    ints: Table<Value>,
    others: IndexMap<Key, Value, foldhash::fast::RandomState>,
    /// Whether `numbers` has floats.
    floats: bool,
    order: RefCell<Order>,
    /// Where the last key was found in `others`. Programs often use the same key again at once, to
    /// read a value and then change it.
    last: Cell<usize>,
}

/// Positions in the part that has the items.
#[derive(Clone, Default, Debug)]
struct Order {
    /// All of them, with new ones at the end, or none when it has to start over.
    at: Vec<u32>,
    sorted: bool,
}

/// A hash table with the key next to the value, so finding one usually takes a single look at the
/// memory. An item whose place is taken goes into the next free one. `probe` in `jit.rs` does the
/// same as `find`.
#[repr(C)]
struct Table<T: Free> {
    start: *mut Slot<T>,
    /// The number of places minus one. Behind them is one more, for the key `FREE`. Without any
    /// memory this is 0 and `start` is `NOTHING`.
    mask: usize,
    len: usize,
    has_free: bool,
}

#[derive(Clone)]
#[repr(C)]
struct Slot<T> {
    key: i64,
    value: T,
}

/// The key of a free place.
const FREE: i64 = i64::MIN;

/// A free place of any table.
static NOTHING: [u64; 3] = [FREE as u64, 0, 0];

trait Free: Clone {
    /// The value in a free place.
    const VALUE: Self;
}

impl Free for u64 {
    const VALUE: u64 = 0;
}

impl Free for Value {
    const VALUE: Value = Value::Unit;
}

impl<T: Free> Table<T> {
    fn new(slots: Vec<Slot<T>>, len: usize, has_free: bool) -> Table<T> {
        let mask = slots.len().saturating_sub(2);
        let start = if mask == 0 { (&raw const NOTHING).cast_mut().cast() } else { Box::into_raw(slots.into_boxed_slice()).cast() };
        Table { start, mask, len, has_free }
    }

    fn slots(&self) -> &[Slot<T>] {
        if self.mask == 0 { &[] } else { unsafe { std::slice::from_raw_parts(self.start, self.mask + 2) } }
    }

    fn slots_mut(&mut self) -> &mut [Slot<T>] {
        if self.mask == 0 { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(self.start, self.mask + 2) } }
    }

    /// Where the search for a key starts.
    fn home(&self, k: i64) -> usize {
        let mixed = (k as u64 ^ Map::seed()) as u128 * Map::MIX as u128;
        (mixed as u64 ^ (mixed >> 64) as u64) as usize & self.mask
    }

    /// The position of a key, or else of the free place where it belongs.
    fn find(&self, k: i64) -> Result<usize, usize> {
        if k == FREE {
            return if self.has_free { Ok(self.mask + 1) } else { Err(self.mask + 1) };
        }
        let mut i = self.home(k);
        loop {
            match unsafe { (*self.start.add(i)).key } {
                n if n == k => return Ok(i),
                FREE => return Err(i),
                _ => i = (i + 1) & self.mask,
            }
        }
    }

    /// The position of a key, which is added if it isn't there.
    fn place(&mut self, k: i64, order: &mut Order) -> usize {
        let free = match self.find(k) {
            Ok(i) => return i,
            // The fuller it is, the longer a search takes.
            Err(_) if self.mask == 0 || (self.len + 1) * 5 > (self.mask + 1) * 3 => {
                self.grow();
                order.forget();
                self.find(k).expect_err("it wasn't there before")
            }
            Err(i) => i,
        };
        order.add(free, self.len);
        self.slots_mut()[free].key = k;
        self.has_free |= k == FREE;
        self.len += 1;
        free
    }

    fn grow(&mut self) {
        let places = if self.mask == 0 { 8 } else { 2 * (self.mask + 1) };
        let free = Slot { key: FREE, value: T::VALUE };
        let mut more = Table::new(vec![free.clone(); places + 1], self.len, self.has_free);
        let end = self.mask + 1;
        for (i, slot) in self.slots_mut().iter_mut().enumerate() {
            if slot.key != FREE || i == end {
                let (Ok(to) | Err(to)) = more.find(slot.key);
                more.slots_mut()[to] = std::mem::replace(slot, free.clone());
            }
        }
        *self = more;
    }

    fn remove(&mut self, k: i64, order: &mut Order) -> Option<T> {
        let mut free = self.find(k).ok()?;
        let find = |at: &[u32], slots: &[Slot<T>], k: i64| {
            at.binary_search_by(|i| slots[*i as usize].key.cmp(&k)).expect("the order has all keys")
        };
        if order.sorted {
            order.at.remove(find(&order.at, self.slots(), k));
        } else {
            order.forget();
        }
        self.len -= 1;
        let old = std::mem::replace(&mut self.slots_mut()[free], Slot { key: FREE, value: T::VALUE });
        if k == FREE {
            self.has_free = false;
            return Some(old.value);
        }
        // A search ends at a free place. So what comes after this one moves up, unless that would be
        // before the place where its search starts.
        let (mut i, mask) = (free, self.mask);
        loop {
            i = (i + 1) & mask;
            let k = self.slots()[i].key;
            if k == FREE {
                return Some(old.value);
            }
            if i.wrapping_sub(self.home(k)) & mask >= i.wrapping_sub(free) & mask {
                if order.sorted {
                    let n = find(&order.at, self.slots(), k);
                    order.at[n] = free as u32;
                }
                self.slots_mut().swap(free, i);
                free = i;
            }
        }
    }

    /// The positions and the keys of all items.
    fn items(&self) -> impl Iterator<Item = (usize, i64)> + '_ {
        let is_used = |(i, k): &(usize, i64)| *k != FREE || (*i == self.mask + 1 && self.has_free);
        self.slots().iter().enumerate().map(|(i, s)| (i, s.key)).filter(is_used)
    }
}

impl<T: Free> Default for Table<T> {
    fn default() -> Table<T> {
        Table::new(Vec::new(), 0, false)
    }
}

impl<T: Free> Clone for Table<T> {
    fn clone(&self) -> Table<T> {
        Table::new(self.slots().to_vec(), self.len, self.has_free)
    }
}

impl<T: Free> Drop for Table<T> {
    fn drop(&mut self) {
        if self.mask != 0 {
            drop(unsafe { Box::from_raw(self.slots_mut()) });
        }
    }
}

impl<T: Free> std::fmt::Debug for Table<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} items", self.len)
    }
}

/// A number without its tag.
fn word(v: &Value) -> Option<u64> {
    match v {
        Value::Int(i) => Some(*i as u64),
        Value::Float(f) => Some(f.to_bits()),
        _ => None,
    }
}

impl Map {
    /// For machine code. Where a table begins, for values that are numbers, and for others.
    pub const TABLES: [usize; 2] = [std::mem::offset_of!(Map, numbers), std::mem::offset_of!(Map, ints)];
    /// Where `start` and `mask` are in a table.
    pub const START: usize = std::mem::offset_of!(Table<u64>, start);
    pub const MASK: usize = std::mem::offset_of!(Table<u64>, mask);
    pub const HAS_FREE: usize = std::mem::offset_of!(Table<u64>, has_free);
    /// The size of a place in each of the tables. Its key is at the start and the value behind it.
    pub const SLOTS: [usize; 2] = [size_of::<Slot<u64>>(), size_of::<Slot<Value>>()];
    pub const VALUE: usize = std::mem::offset_of!(Slot<Value>, value);
    pub const FREE: i64 = FREE;
    pub const MIX: u64 = 0x9e37_79b9_7f4a_7c15;

    /// Makes the places of keys different each time, so that nobody can choose keys that all have
    /// the same one.
    pub fn seed() -> u64 {
        static SEED: OnceLock<u64> = OnceLock::new();
        *SEED.get_or_init(|| foldhash::fast::RandomState::default().hash_one(0))
    }

    pub fn len(&self) -> usize {
        self.numbers.len + self.ints.len + self.others.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn number(&self, word: u64) -> Value {
        if self.floats { Value::Float(f64::from_bits(word)) } else { Value::Int(word as i64) }
    }

    /// Goes over the keys and values in any order until the function says false. Unlike `iter` this
    /// changes nothing inside and counts nothing, so several threads can do it at once.
    pub fn all(&self, mut f: impl FnMut(&Value, &Value) -> bool) -> bool {
        let (numbers, ints) = (self.numbers.slots(), self.ints.slots());
        self.numbers.items().all(|(i, k)| f(&Value::Int(k), &self.number(numbers[i].value)))
            && self.ints.items().all(|(i, k)| f(&Value::Int(k), &ints[i].value))
            && self.others.iter().all(|(k, v)| f(&k.0, v))
    }

    fn item(&self, i: u32) -> (Key, Value) {
        let i = i as usize;
        if self.numbers.len > 0 {
            let slot = &self.numbers.slots()[i];
            return (Key(Value::Int(slot.key)), self.number(slot.value));
        }
        if self.ints.len > 0 {
            let slot = &self.ints.slots()[i];
            return (Key(Value::Int(slot.key)), slot.value.clone());
        }
        let (k, v) = self.others.get_index(i).expect("the order has the same items");
        (k.clone(), v.clone())
    }

    /// The position in `others` of the key that was found last, if this is the same one.
    fn again(&self, k: &Key) -> Option<usize> {
        let last = self.last.get();
        let same = match (&self.others.get_index(last)?.0 .0, &k.0) {
            (Value::Str(a), Value::Str(b)) => a.same_key(b),
            _ => false,
        };
        same.then_some(last)
    }

    /// Where the value of a key is, or null. When keys are ints and values are numbers, this has no tag, but the value is where it is in a `Value`. Only for machine code that knows which
    /// one it is.
    pub fn address(&self, k: &Key) -> *const Value {
        if let Value::Int(k) = k.0 {
            if let Ok(i) = self.numbers.find(k) {
                return (&raw const self.numbers.slots()[i]).cast();
            }
            return self.ints.find(k).map_or(std::ptr::null(), |i| &self.ints.slots()[i].value);
        }
        let Some(i) = self.again(k).or_else(|| self.others.get_index_of(k)) else { return std::ptr::null() };
        self.last.set(i);
        self.others.get_index(i).expect("just found").1
    }

    /// The same for a map that is about to change.
    pub fn address_mut(&mut self, k: &Key) -> *mut Value {
        if let Value::Int(k) = k.0 {
            if let Ok(i) = self.numbers.find(k) {
                return (&raw mut self.numbers.slots_mut()[i]).cast();
            }
            return self.ints.find(k).map_or(std::ptr::null_mut(), |i| &mut self.ints.slots_mut()[i].value);
        }
        let Some(i) = self.again(k).or_else(|| self.others.get_index_of(k)) else { return std::ptr::null_mut() };
        self.last.set(i);
        self.others.get_index_mut(i).expect("just found").1
    }

    pub fn get(&self, k: &Key) -> Option<Value> {
        if let Value::Int(k) = k.0 {
            if let Ok(i) = self.numbers.find(k) {
                return Some(self.number(self.numbers.slots()[i].value));
            }
        }
        unsafe { self.address(k).as_ref() }.cloned()
    }

    /// Whether the values are kept without tags.
    pub fn has_numbers(&self) -> bool {
        self.numbers.len > 0
    }

    pub fn has(&self, k: &Key) -> bool {
        !self.address(k).is_null()
    }

    /// Adds an item or changes its value.
    pub fn set(&mut self, k: &Key, v: Value) {
        match (&k.0, word(&v)) {
            (Value::Int(k), Some(word)) => {
                let i = self.place_of_number(*k, matches!(v, Value::Float(_)));
                self.numbers.slots_mut()[i].value = word;
            }
            _ => *self.place(k) = v,
        }
    }

    /// The value of a key. A missing one is added, with unit as its value. Not for ints as keys with
    /// numbers as values.
    pub fn place(&mut self, k: &Key) -> &mut Value {
        if let Value::Int(i) = k.0 {
            debug_assert!(self.numbers.len == 0, "the values have no tags");
            let i = self.ints.place(i, self.order.get_mut());
            return &mut self.ints.slots_mut()[i].value;
        }
        if let Some(i) = self.again(k) {
            return self.others.get_index_mut(i).expect("just found").1;
        }
        match self.others.entry(k.clone()) {
            Entry::Occupied(e) => {
                self.last.set(e.index());
                e.into_mut()
            }
            Entry::Vacant(e) => {
                self.order.get_mut().add(e.index(), e.index());
                e.insert(Value::Unit)
            }
        }
    }

    /// The position in `numbers` of a key, which is added if it isn't there.
    fn place_of_number(&mut self, k: i64, floats: bool) -> usize {
        debug_assert!(self.ints.len == 0, "all values have one type");
        self.floats = floats;
        self.numbers.place(k, self.order.get_mut())
    }

    /// Like `address_mut` for a number, whose key is added if it is missing.
    pub fn address_of_number(&mut self, k: i64, floats: bool) -> *mut Value {
        let i = self.place_of_number(k, floats);
        (&raw mut self.numbers.slots_mut()[i]).cast()
    }

    pub fn remove(&mut self, k: &Key) -> Option<Value> {
        let order = self.order.get_mut();
        if let Value::Int(k) = k.0 {
            if let Some(word) = self.numbers.remove(k, order) {
                return Some(self.number(word));
            }
            return self.ints.remove(k, order);
        }
        let (i, last) = (self.others.get_index_of(k)?, self.others.len() - 1);
        if order.sorted {
            let others = &self.others;
            let find = |i: usize| {
                let key = others.get_index(i).expect("in the map").0;
                let place = order.at.binary_search_by(|j| others.get_index(*j as usize).expect("in the map").0.cmp(key));
                place.expect("the order has all keys")
            };
            // The last item is about to move to the place of this one.
            let (gone, moved) = (find(i), find(last));
            order.at[moved] = i as u32;
            order.at.remove(gone);
        } else {
            order.forget();
        }
        self.others.swap_remove_index(i).map(|(_, v)| v)
    }

    /// Sorts the positions by key if they aren't.
    fn sort(&self) {
        let mut order = self.order.borrow_mut();
        if order.sorted {
            return;
        }
        let is_complete = order.at.len() == self.len();
        if self.others.is_empty() {
            let mut all: Vec<(i64, u32)> = match is_complete {
                false => self.numbers.items().chain(self.ints.items()).map(|(i, k)| (k, i as u32)).collect(),
                true if self.numbers.len > 0 => order.at.iter().map(|i| (self.numbers.slots()[*i as usize].key, *i)).collect(),
                true => order.at.iter().map(|i| (self.ints.slots()[*i as usize].key, *i)).collect(),
            };
            // Sorting is quick when most of it is sorted already.
            all.sort();
            order.at.clear();
            order.at.extend(all.iter().map(|(_, i)| *i));
        } else {
            if !is_complete {
                order.at = (0..self.len() as u32).collect();
            }
            let key = |i: u32| self.others.get_index(i as usize).expect("the order has the same items").0;
            order.at.sort_by(|a, b| key(*a).cmp(key(*b)));
        }
        order.sorted = true;
    }

    /// Goes over the items, sorted by key.
    pub fn iter(&self) -> impl Iterator<Item = (Key, Value)> + '_ {
        self.sort();
        (0..self.len()).map(move |i| self.item(self.order.borrow().at[i]))
    }

    pub fn keys(&self) -> impl Iterator<Item = Value> + '_ {
        self.iter().map(|(k, _)| k.0)
    }

    pub fn values(&self) -> impl Iterator<Item = Value> + '_ {
        self.iter().map(|(_, v)| v)
    }
}

impl Order {
    /// A new item at a position, after there were `len`.
    fn add(&mut self, at: usize, len: usize) {
        if self.at.len() == len {
            self.at.push(at as u32);
        }
        self.sorted = false;
    }

    fn forget(&mut self) {
        self.at.clear();
        self.sorted = false;
    }
}

impl FromIterator<(Key, Value)> for Map {
    fn from_iter<I: IntoIterator<Item = (Key, Value)>>(from: I) -> Map {
        let mut map = Map::default();
        from.into_iter().for_each(|(k, v)| map.set(&k, v));
        map
    }
}

impl PartialEq for Map {
    fn eq(&self, other: &Map) -> bool {
        self.len() == other.len() && self.all(|k, v| other.get(Key::of(k)).as_ref() == Some(v))
    }
}
