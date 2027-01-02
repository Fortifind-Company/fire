//! Lists of small structs that have only numbers and bools. The fields of all of them lie next to
//! each other, without a piece of memory for each struct, so going over them is as fast as over
//! numbers.

use crate::ir::{Flat, Repr};
use crate::runtime::Value;
use std::mem::ManuallyDrop;

/// Machine code reads and changes the items itself. To `jit.rs` this looks like any other list,
/// because the vector comes first and counts whole structs. Every field takes 8 bytes.
#[repr(C)]
pub struct Rows {
    /// Its memory has `flat.len` numbers for each struct that it counts. So it is only used
    /// through `words` and `take`, which say how many numbers there really are.
    structs: ManuallyDrop<Vec<u64>>,
    flat: Flat,
}

/// A field as it is kept here.
fn word(v: &Value) -> u64 {
    match v {
        Value::Int(i) => *i as u64,
        Value::Float(f) => f.to_bits(),
        Value::Bool(b) => *b as u64,
        v => unreachable!("expected a number or a bool, got {v:?}"),
    }
}

impl Rows {
    pub fn with_capacity(flat: Flat, n: usize) -> Rows {
        Rows::of(flat, Vec::with_capacity(n * flat.len))
    }

    fn of(flat: Flat, words: Vec<u64>) -> Rows {
        let mut words = ManuallyDrop::new(words);
        let (at, len, room) = (words.as_mut_ptr(), words.len(), words.capacity());
        assert!(len % flat.len == 0 && room % flat.len == 0, "there are only whole structs");
        // Nothing uses this vector before `take` turns it back.
        let structs = unsafe { Vec::from_raw_parts(at, len / flat.len, room / flat.len) };
        Rows { structs: ManuallyDrop::new(structs), flat }
    }

    /// The memory with its real length, which leaves nothing here.
    fn take(&mut self) -> Vec<u64> {
        let mut old = ManuallyDrop::new(std::mem::take(&mut *self.structs));
        let (len, room) = (old.len() * self.flat.len, old.capacity() * self.flat.len);
        unsafe { Vec::from_raw_parts(old.as_mut_ptr(), len, room) }
    }

    pub fn len(&self) -> usize {
        self.structs.len()
    }

    fn words(&self) -> &[u64] {
        unsafe { std::slice::from_raw_parts(self.structs.as_ptr(), self.len() * self.flat.len) }
    }

    fn row(&self, i: usize) -> std::ops::Range<usize> {
        i * self.flat.len..(i + 1) * self.flat.len
    }

    /// All fields of all structs, one after the other.
    pub fn fields(&self) -> impl Iterator<Item = Value> + '_ {
        self.words().iter().enumerate().map(|(i, w)| self.field(i % self.flat.len, *w))
    }

    fn field(&self, i: usize, word: u64) -> Value {
        match self.flat.field(i) {
            Repr::Float => Value::Float(f64::from_bits(word)),
            Repr::Bool => Value::Bool(word != 0),
            _ => Value::Int(word as i64),
        }
    }

    pub fn get(&self, i: usize) -> Value {
        let row = &self.words()[self.row(i)];
        let fields = row.iter().enumerate().map(|(i, w)| self.field(i, *w));
        Value::Struct(self.flat.id, fields.collect())
    }

    pub fn set(&mut self, i: usize, v: &Value) {
        let Value::Struct(_, fields) = v else { unreachable!("expected a struct, got {v:?}") };
        assert!(i < self.len() && fields.len() == self.flat.len, "it was checked");
        let at = self.row(i).start;
        for (k, v) in fields.iter().enumerate() {
            unsafe { self.structs.as_mut_ptr().add(at + k).write(word(v)) };
        }
    }

    /// One field of an item.
    pub fn part(&self, i: usize, field: usize) -> Value {
        self.field(field, self.words()[self.row(i)][field])
    }

    pub fn set_part(&mut self, i: usize, field: usize, v: &Value) {
        assert!(i < self.len() && field < self.flat.len, "it was checked");
        let at = self.row(i).start + field;
        unsafe { self.structs.as_mut_ptr().add(at).write(word(v)) };
    }

    pub fn push(&mut self, v: &Value) {
        let Value::Struct(_, fields) = v else { unreachable!("expected a struct, got {v:?}") };
        let mut words = [0; Flat::MOST];
        words.iter_mut().zip(fields.iter()).for_each(|(w, v)| *w = word(v));
        self.extend(&words[..self.flat.len]);
    }

    fn extend(&mut self, more: &[u64]) {
        let mut words = self.take();
        let (len, room) = (words.len(), words.capacity());
        if len + more.len() > room {
            // Always room for whole structs.
            let enough = (len + more.len()).max(2 * room).max(4 * self.flat.len);
            words.reserve_exact(enough - len);
        }
        words.extend_from_slice(more);
        *self = Rows::of(self.flat, words);
    }

    /// Adds all of another list with the same kind of structs.
    pub fn append(&mut self, more: &Rows) {
        self.extend(more.words());
    }

    pub fn pop(&mut self) -> Option<Value> {
        let last = self.get(self.len().checked_sub(1)?);
        let mut words = self.take();
        words.truncate(words.len() - self.flat.len);
        *self = Rows::of(self.flat, words);
        Some(last)
    }

    /// A new list with the items at these positions.
    pub fn pick(&self, at: impl ExactSizeIterator<Item = usize>) -> Rows {
        let mut words = Vec::with_capacity(at.len() * self.flat.len);
        at.for_each(|i| words.extend_from_slice(&self.words()[self.row(i)]));
        Rows::of(self.flat, words)
    }
}

impl Clone for Rows {
    fn clone(&self) -> Rows {
        Rows::of(self.flat, self.words().to_vec())
    }
}

impl Drop for Rows {
    fn drop(&mut self) {
        drop(self.take());
    }
}

impl PartialEq for Rows {
    fn eq(&self, other: &Rows) -> bool {
        self.len() == other.len() && self.fields().eq(other.fields())
    }
}

impl std::fmt::Debug for Rows {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_list().entries((0..self.len()).map(|i| self.get(i))).finish()
    }
}
