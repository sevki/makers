//! The open-addressed hash table used for make's file, variable, and
//! directory tables, plus the Jenkins lookup3 hash.
//!
//! Port of `hash.c`. The table stores raw `void *` items and C function
//! pointers because every consumer (file.rs, variable.rs, dir.rs, ...) is
//! still keyed on interned C strings; the layout of `HashTable` is shared
//! through `#[repr(C)]`.

use ::core::{
    ffi::{c_double, c_uint, c_void},
    ptr::null_mut,
};

use libc::free;

use crate::misc::xcalloc;

pub type __compar_fn_t = Option<unsafe extern "C" fn(*const c_void, *const c_void) -> i32>;
pub type hash_func_t = Option<unsafe fn(*const c_void) -> u64>;
pub type hash_cmp_func_t = Option<unsafe fn(*const c_void, *const c_void) -> i32>;
pub type hash_map_func_t = Option<unsafe fn(*const c_void)>;
pub type hash_map_arg_func_t = Option<unsafe fn(*const c_void, *mut c_void)>;
pub type qsort_cmp_t = Option<unsafe extern "C" fn(*const c_void, *const c_void) -> i32>;

/// An open-addressed (double-hashed) table of `void *` items. Deleted
/// slots hold [`hash_deleted_item`]; empty slots hold null.
#[derive(Copy, Clone)]
#[repr(C)]
pub struct HashTable {
    pub ht_vec: *mut *mut c_void,
    pub ht_hash_1: hash_func_t,
    pub ht_hash_2: hash_func_t,
    pub ht_compare: hash_cmp_func_t,
    /// Total slots (a power of two).
    pub ht_size: u64,
    /// Fill threshold that triggers a rehash (15/16 of the size).
    pub ht_capacity: u64,
    /// Items in the table.
    pub ht_fill: u64,
    /// Slots that are neither full nor deleted.
    pub ht_empty_slots: u64,
    pub ht_collisions: u64,
    pub ht_lookups: u64,
    pub ht_rehashes: c_uint,
    pub(crate) ht_in_map: c_uint,
}

impl HashTable {
    pub fn ht_in_map(&self) -> c_uint {
        self.ht_in_map
    }

    pub fn set_ht_in_map(&mut self, val: c_uint) {
        self.ht_in_map = val;
    }
}

pub const MAKE_TROUBLE: i32 = 1;

/// Sentinel stored in slots whose item was deleted. It is only ever compared
/// for pointer identity (never dereferenced), so — unlike the c2rust
/// translation's self-referential `static mut` (whose value was its own
/// address) — any fixed, non-null value works; a `const` inlines this literal
/// at every use site instead of needing a stable process-wide storage
/// location.
pub const hash_deleted_item: *const c_void = ::core::ptr::dangling::<c_void>();

/// Is `item` a real entry (not empty, not the deleted sentinel)?
///
/// Safe: `item` is never dereferenced — it is only compared against null and
/// the deleted-item sentinel.
pub fn is_real_item(item: *const c_void) -> bool {
    !item.is_null() && item != hash_deleted_item
}

pub(crate) unsafe fn table_slots<'a>(ht: *const HashTable) -> &'a [*mut c_void] {
    let ht = ht.as_ref().expect("hash table pointer is null");
    assert!(!ht.ht_vec.is_null(), "hash table without a slot vector");
    ::core::slice::from_raw_parts(ht.ht_vec, ht.ht_size as usize)
}

/// The slot vector's base pointer and length, checked: panics on a table
/// without a slot vector (the precondition every slot walk relies on).
/// Callers build the mutable slice themselves with `from_raw_parts_mut`.
fn slot_vec(ht: &HashTable) -> (*mut *mut c_void, usize) {
    assert!(!ht.ht_vec.is_null(), "hash table without a slot vector");
    let len = usize::try_from(ht.ht_size).expect("hash table size exceeds the address space");
    (ht.ht_vec, len)
}

/// Initialize `ht` with at least `size` slots (rounded up to a power of
/// two) and the given hash/compare callbacks.
///
/// # Safety
/// `ht` must point to writable storage; the callbacks must be non-null and
/// valid for the items later stored.
pub unsafe fn hash_init(
    ht: *mut HashTable,
    size: u64,
    hash_1: hash_func_t,
    hash_2: hash_func_t,
    hash_cmp: hash_cmp_func_t,
) {
    let ht_size = round_up_2(size);
    let slots = usize::try_from(ht_size).expect("hash table size exceeds the address space");
    // `xcalloc` never returns null (it exits on exhaustion), and the zeroed
    // block means every slot starts out empty.
    let ht_vec = xcalloc(::core::mem::size_of::<*mut c_void>() * slots).cast::<*mut c_void>();
    ht.write(HashTable {
        ht_vec,
        ht_hash_1: hash_1,
        ht_hash_2: hash_2,
        ht_compare: hash_cmp,
        ht_size,
        ht_capacity: ht_size - ht_size / 16,
        ht_fill: 0,
        ht_empty_slots: ht_size,
        ht_collisions: 0,
        ht_lookups: 0,
        ht_rehashes: 0,
        ht_in_map: 0,
    });
}

/// Insert every element of `items` into the table, in order.
///
/// The table stores pointers to the elements, so they must outlive it; the
/// `'static` bound enforces that.
///
/// # Safety
/// `ht` must be initialized, and its callbacks must accept pointers to `T`.
pub unsafe fn hash_load<T>(ht: *mut HashTable, items: &'static [T]) {
    for item in items {
        hash_insert(ht, ::core::ptr::from_ref(item));
    }
}

/// Return the slot for `key`: the item's slot if present, otherwise the
/// slot where it would be inserted (reusing the first deleted slot seen).
///
/// # Safety
/// `ht` must be initialized and `key` valid for its callbacks.
pub unsafe fn hash_find_slot(ht: *mut HashTable, key: *const c_void) -> *mut *mut c_void {
    let ht = ht.as_mut().expect("hash table pointer is null");
    let (vec, len) = slot_vec(ht);
    // The slot vector is a separate allocation from the `HashTable` header,
    // so the slice does not alias `ht`.
    let slots = ::core::slice::from_raw_parts_mut(vec, len);
    let hash_1 = ht.ht_hash_1.expect("hash table without ht_hash_1");
    let hash_2 = ht.ht_hash_2.expect("hash table without ht_hash_2");
    let compare = ht.ht_compare.expect("hash table without ht_compare");
    // `ht_size` is a power of two, so masking is "% size". C keeps the probe
    // in an `unsigned int`; because the mask never exceeds 32 bits, wrapping
    // in `u64` and masking selects exactly the same slots.
    let mask = ht.ht_size - 1;

    // Index of the first deleted slot seen, reused for insertion.
    let mut deleted_idx: Option<usize> = None;
    // Secondary hash, computed lazily on the first collision.
    let mut step: Option<u64> = None;
    let mut probe = hash_1(key);
    ht.ht_lookups = ht.ht_lookups.wrapping_add(1);
    loop {
        let idx = usize::try_from(probe & mask).expect("hash index within table size");
        let item = slots[idx];

        if item.is_null() {
            // Empty slot: insert here, or reuse an earlier deleted slot.
            return &raw mut slots[deleted_idx.unwrap_or(idx)];
        }
        if ::core::ptr::eq(item, hash_deleted_item) {
            deleted_idx.get_or_insert(idx);
        } else {
            if ::core::ptr::eq(key, item) || compare(key, item) == 0 {
                return &raw mut slots[idx];
            }
            ht.ht_collisions = ht.ht_collisions.wrapping_add(1);
        }

        // Probe again with the secondary hash (forced odd, so it is coprime
        // with the power-of-two size).
        let stride = match step {
            Some(stride) => stride,
            None => *step.insert(hash_2(key) | 1),
        };
        probe = (probe & mask).wrapping_add(stride);
    }
}

/// Return the item matching `key`, typed as the `T` the table stores, or
/// null if no item matches.
///
/// # Safety
/// `ht` must be initialized and `key` valid for its callbacks; every item
/// in the table must be a `T`.
pub unsafe fn hash_find_item<T>(ht: *mut HashTable, key: *const c_void) -> *mut T {
    // `hash_find_slot` always returns a pointer into the slot vector.
    let item = *hash_find_slot(ht, key);
    if is_real_item(item) {
        item.cast()
    } else {
        null_mut()
    }
}

/// Insert `item`, returning the previous item with the same key (or null).
///
/// Generic over the item type so callers keep their typed pointers; the
/// table itself only ever sees them as `void *`.
///
/// # Safety
/// `ht` must be initialized, its callbacks must accept pointers to `T`, and
/// `item` must stay valid for the table's lifetime. Every item already in
/// the table with `item`'s key must also be a `T`.
pub unsafe fn hash_insert<T>(ht: *mut HashTable, item: *const T) -> *mut T {
    let item = item.cast::<c_void>();
    // `hash_find_slot` always returns a pointer into the live slot vector.
    let slot = hash_find_slot(ht, item);
    let old_item = *slot;
    hash_insert_at(ht, item, slot.cast_const().cast());
    if is_real_item(old_item) {
        old_item.cast()
    } else {
        null_mut()
    }
}

/// Insert `item` into the `slot` previously returned by
/// [`hash_find_slot`]. Returns the (possibly moved, after a rehash) slot.
///
/// # Safety
/// `slot` must come from `hash_find_slot` on this table with `item`'s key,
/// with no intervening modification.
pub unsafe fn hash_insert_at(
    ht: *mut HashTable,
    item: *const c_void,
    slot: *const c_void,
) -> *mut c_void {
    let slot = slot
        .cast_mut()
        .cast::<*const c_void>()
        .as_mut()
        .expect("hash_insert_at: null slot");
    let old_item = *slot;

    // `slot` lives in the slot vector, not in the `HashTable` header, so the
    // two borrows do not alias.
    let table = ht.as_mut().expect("hash table pointer is null");
    assert!(table.ht_in_map() == 0, "hash table modified during mapping");

    if !is_real_item(old_item) {
        table.ht_fill = table.ht_fill.wrapping_add(1);
        if old_item.is_null() {
            table.ht_empty_slots = table.ht_empty_slots.wrapping_sub(1);
        }
    }
    *slot = item;

    if table.ht_empty_slots < table.ht_size - table.ht_capacity {
        // The rehash moves every item, so `slot` is stale; look it up again.
        hash_rehash(ht);
        hash_find_slot(ht, item).cast()
    } else {
        ::core::ptr::from_mut(slot).cast()
    }
}

/// Delete the item matching `item`'s key. Returns the deleted item or
/// null.
///
/// # Safety
/// `ht` must be initialized and `item` valid for its callbacks.
pub unsafe fn hash_delete(ht: *mut HashTable, item: *const c_void) -> *mut c_void {
    let slot = hash_find_slot(ht, item)
        .as_mut()
        .expect("hash_find_slot always returns a slot");
    hash_delete_at(ht.as_mut().expect("hash table pointer is null"), slot)
}

/// Delete whatever occupies `slot` (from [`hash_find_slot`] on `ht`, with no
/// intervening modification). Returns the deleted item or null.
///
/// The slot is replaced by the deleted-item sentinel so later probes keep
/// walking past it; empty and already-deleted slots are left untouched.
pub fn hash_delete_at(ht: &mut HashTable, slot: &mut *mut c_void) -> *mut c_void {
    let item = *slot;
    if is_real_item(item) {
        *slot = hash_deleted_item.cast_mut();
        ht.ht_fill = ht.ht_fill.wrapping_sub(1);
        item
    } else {
        null_mut()
    }
}

/// `free` every item and clear the table (the vector itself is kept).
///
/// # Safety
/// `ht` must be initialized (its `ht_vec` holding `ht_size` slots), and
/// every stored item must be an owned `malloc`-family allocation.
pub unsafe fn hash_free_items(ht: &mut HashTable) {
    assert!(ht.ht_in_map() == 0, "hash table modified during mapping");
    // The slot vector is a separate allocation from the `HashTable` header,
    // so the slice does not alias `ht`.
    let (vec, len) = slot_vec(ht);
    for slot in ::core::slice::from_raw_parts_mut(vec, len) {
        let item = ::core::mem::replace(slot, null_mut());
        if is_real_item(item) {
            free(item);
        }
    }
    ht.ht_fill = 0;
    ht.ht_empty_slots = ht.ht_size;
}

/// Clear the table without freeing the items, resetting the statistics.
///
/// # Safety
/// `ht` must be initialized (its `ht_vec` holding `ht_size` slots).
pub unsafe fn hash_delete_items(ht: &mut HashTable) {
    assert!(ht.ht_in_map() == 0, "hash table modified during mapping");
    // The slot vector is a separate allocation from the `HashTable` header,
    // so the slice does not alias `ht`.
    let (vec, len) = slot_vec(ht);
    ::core::slice::from_raw_parts_mut(vec, len).fill(null_mut());
    ht.ht_fill = 0;
    ht.ht_collisions = 0;
    ht.ht_lookups = 0;
    ht.ht_rehashes = 0;
    ht.ht_empty_slots = ht.ht_size;
}

/// Free the table's vector (and, when `free_items`, the items too).
///
/// # Safety
/// `ht` must be initialized (its `ht_vec` a live `xcalloc` allocation); with
/// `free_items` every stored item must be an owned allocation.
pub unsafe fn hash_free(ht: &mut HashTable, free_items: bool) {
    assert!(ht.ht_in_map() == 0, "hash table modified during mapping");
    if free_items {
        hash_free_items(ht);
    } else {
        ht.ht_fill = 0;
        ht.ht_empty_slots = ht.ht_size;
    }
    free(ht.ht_vec.cast());
    ht.ht_vec = null_mut();
    ht.ht_capacity = 0;
}

/// Call `map` on every item. The table must not be modified while mapping.
///
/// # Safety
/// `ht` must be initialized, and `map` must be safe to call on every item
/// stored in it.
pub unsafe fn hash_map(ht: &mut HashTable, map: unsafe fn(*const c_void)) {
    ht.set_ht_in_map(1);
    // The slot vector is separate from the header, so flipping `ht_in_map`
    // afterwards does not alias the borrowed slots.
    let slots = table_slots(ht);
    for &item in slots.iter().filter(|&&item| is_real_item(item)) {
        map(item);
    }
    ht.set_ht_in_map(0);
}

/// Call `map(item, arg)` on every item. The table must not be modified
/// while mapping.
///
/// # Safety
/// `ht` must be initialized, and `map` must be safe to call on every item
/// stored in it together with `arg`.
pub unsafe fn hash_map_arg(
    ht: &mut HashTable,
    map: unsafe fn(*const c_void, *mut c_void),
    arg: *mut c_void,
) {
    ht.set_ht_in_map(1);
    // The slot vector is separate from the header, so flipping `ht_in_map`
    // afterwards does not alias the borrowed slots.
    let slots = table_slots(ht);
    for &item in slots.iter().filter(|&&item| is_real_item(item)) {
        map(item, arg);
    }
    ht.set_ht_in_map(0);
}

/// Re-bucket every item, doubling the size when the table is at capacity
/// (also used as-is to flush deleted slots).
///
/// # Safety
/// `ht` must be initialized.
pub unsafe fn hash_rehash(ht: *mut HashTable) {
    // The old vector stays allocated (and untouched) until the final `free`,
    // so this borrow of it outlives every write below.
    let old_slots = table_slots(ht);
    let table = &mut *ht;
    let old_vec = table.ht_vec;

    if table.ht_fill >= table.ht_capacity {
        table.ht_size *= 2;
        table.ht_capacity = table.ht_size - (table.ht_size >> 4);
    }
    table.ht_rehashes = table.ht_rehashes.wrapping_add(1);
    let slot_count = usize::try_from(table.ht_size).expect("hash table size exceeds usize");
    table.ht_vec = xcalloc(::core::mem::size_of::<*mut c_void>() * slot_count).cast();
    // Re-inserting below only bumps the lookup/collision counters; size and
    // fill are already final, so the empty-slot count can be set up front.
    table.ht_empty_slots = table.ht_size - table.ht_fill;

    for &old_item in old_slots.iter().filter(|&&item| is_real_item(item)) {
        *hash_find_slot(ht, old_item) = old_item;
    }
    free(old_vec.cast());
}

/// The `hash_print_stats` line for the given counters. `{:.0}` rounds
/// half-to-even exactly like the C `%.0f` these lines were printed with.
fn hash_stats_string(
    fill: u64,
    size: u64,
    rehashes: c_uint,
    collisions: u64,
    lookups: u64,
) -> String {
    format!(
        "Load={}/{}={:.0}%, Rehash={}, Collisions={}/{}={:.0}%",
        fill,
        size,
        100.0f64 * fill as c_double / size as c_double,
        rehashes,
        collisions,
        lookups,
        if lookups != 0 {
            100.0f64 * collisions as c_double / lookups as c_double
        } else {
            0.0f64
        },
    )
}

/// Print load/rehash/collision statistics to stdout (used by `make -p`);
/// the caller supplies surrounding prefix/newline bytes. Only the counters
/// are read; the item vector is never touched.
pub fn hash_print_stats(ht: &HashTable) {
    let stats = hash_stats_string(
        ht.ht_fill,
        ht.ht_size,
        ht.ht_rehashes,
        ht.ht_collisions,
        ht.ht_lookups,
    );
    crate::output::trace_out(stats.as_bytes());
}

/// Round up to the next power of two by bit-smearing. Note this is NOT
/// `next_power_of_two`: exact powers of two are doubled (16 -> 32), which
/// the table relies on for its capacity margin. Equivalently, the result is
/// `1 << bit_length(n)` (and `1` for `n == 0`).
pub fn round_up_2(mut n: u64) -> u64 {
    n |= n >> 1;
    n |= n >> 2;
    n |= n >> 4;
    n |= n >> 8;
    n |= n >> 16;
    n |= n >> 32;
    n.wrapping_add(1)
}

// ---------------------------------------------------------------------------
// Jenkins lookup3 hash (jhash), as used by the Linux kernel.

pub const JHASH_INITVAL: c_uint = 0xdeadbeef;
pub const UINTSZ: usize = ::core::mem::size_of::<c_uint>();

/// One round of the lookup3 mixer.
macro_rules! jhash_mix {
    ($a:expr, $b:expr, $c:expr) => {
        $a = $a.wrapping_sub($c);
        $a ^= $c.rotate_left(4);
        $c = $c.wrapping_add($b);
        $b = $b.wrapping_sub($a);
        $b ^= $a.rotate_left(6);
        $a = $a.wrapping_add($c);
        $c = $c.wrapping_sub($b);
        $c ^= $b.rotate_left(8);
        $b = $b.wrapping_add($a);
        $a = $a.wrapping_sub($c);
        $a ^= $c.rotate_left(16);
        $c = $c.wrapping_add($b);
        $b = $b.wrapping_sub($a);
        $b ^= $a.rotate_left(19);
        $a = $a.wrapping_add($c);
        $c = $c.wrapping_sub($b);
        $c ^= $b.rotate_left(4);
        $b = $b.wrapping_add($a);
    };
}

/// The lookup3 finalizer.
macro_rules! jhash_final {
    ($a:expr, $b:expr, $c:expr) => {
        $c ^= $b;
        $c = $c.wrapping_sub($b.rotate_left(14));
        $a ^= $c;
        $a = $a.wrapping_sub($c.rotate_left(11));
        $b ^= $a;
        $b = $b.wrapping_sub($a.rotate_left(25));
        $c ^= $b;
        $c = $c.wrapping_sub($b.rotate_left(16));
        $a ^= $c;
        $a = $a.wrapping_sub($c.rotate_left(4));
        $b ^= $a;
        $b = $b.wrapping_sub($a.rotate_left(14));
        $c ^= $b;
        $c = $c.wrapping_sub($b.rotate_left(24));
    };
}

/// Hash the `bytes` slice (the lookup3 `jhash` mix used by make's hash tables).
pub fn jhash(bytes: &[u8]) -> c_uint {
    let mut c = JHASH_INITVAL.wrapping_add(bytes.len() as c_uint);
    let mut b = c;
    let mut a = b;

    let mut blocks = bytes;
    while blocks.len() > 12 {
        a = a.wrapping_add(load_partial_word(&blocks[..4]));
        b = b.wrapping_add(load_partial_word(&blocks[4..8]));
        c = c.wrapping_add(load_partial_word(&blocks[8..12]));
        jhash_mix!(a, b, c);
        blocks = &blocks[12..];
    }

    if blocks.is_empty() {
        return c;
    }
    if blocks.len() > 8 {
        a = a.wrapping_add(load_partial_word(&blocks[..4]));
        blocks = &blocks[4..];
    }
    if blocks.len() > 4 {
        b = b.wrapping_add(load_partial_word(&blocks[..4]));
        blocks = &blocks[4..];
    }
    if blocks.len() == 4 {
        c = c.wrapping_add((blocks[3] as c_uint) << 24);
    }
    if blocks.len() >= 3 {
        c = c.wrapping_add((blocks[2] as c_uint) << 16);
    }
    if blocks.len() >= 2 {
        c = c.wrapping_add((blocks[1] as c_uint) << 8);
    }
    c = c.wrapping_add(blocks[0] as c_uint);

    jhash_final!(a, b, c);
    c
}

fn load_partial_word(bytes: &[u8]) -> c_uint {
    let mut word = [0u8; UINTSZ];
    let len = bytes.len().min(UINTSZ);
    word[..len].copy_from_slice(&bytes[..len]);
    c_uint::from_ne_bytes(word)
}

/// Hash the byte string `bytes` (lookup3 over words, mixing in the consumed
/// length at the end). Callers pass the string content without its NUL, e.g.
/// `CStr::from_ptr(k).to_bytes()`.
pub fn jhash_string(bytes: &[u8]) -> c_uint {
    let mut chunks = bytes.chunks_exact(UINTSZ);

    let mut a = JHASH_INITVAL;
    let mut b = JHASH_INITVAL;
    let mut c = JHASH_INITVAL;

    loop {
        for lane in 0..3 {
            let word = match chunks.next() {
                Some(chunk) => load_partial_word(chunk),
                None => {
                    let remainder = chunks.remainder();
                    if !remainder.is_empty() {
                        let acc = match lane {
                            0 => &mut a,
                            1 => &mut b,
                            _ => &mut c,
                        };
                        *acc = acc.wrapping_add(load_partial_word(remainder));
                    }
                    jhash_final!(a, b, c);
                    return c.wrapping_add((bytes.len() / UINTSZ * UINTSZ) as c_uint);
                }
            };
            match lane {
                0 => a = a.wrapping_add(word),
                1 => b = b.wrapping_add(word),
                _ => c = c.wrapping_add(word),
            }
        }
        jhash_mix!(a, b, c);
    }
}

#[cfg(test)]
mod tests {
    use libc::exit;

    use super::*;
    use crate::ffi_types::size_t;

    /// The pre-cleanup slot-slice helper, kept verbatim for the oracles below.
    unsafe fn table_slots_mut<'a>(ht: *mut HashTable) -> &'a mut [*mut c_void] {
        let ht = ht.as_mut().expect("hash table pointer is null");
        assert!(!ht.ht_vec.is_null(), "hash table without a slot vector");
        ::core::slice::from_raw_parts_mut(ht.ht_vec, ht.ht_size as usize)
    }

    #[test]
    fn slot_vec_matches_table_slots_mut() {
        let mut ht: HashTable = unsafe { ::core::mem::zeroed() };
        unsafe {
            hash_init(
                &raw mut ht,
                8,
                Some(test_hash_1),
                Some(test_hash_2),
                Some(test_cmp),
            )
        };
        let (vec, len) = slot_vec(&ht);
        let old = unsafe { table_slots_mut(&raw mut ht) };
        assert_eq!(vec, old.as_mut_ptr());
        assert_eq!(len, old.len());
        unsafe { hash_free(&mut ht, false) };
    }

    #[test]
    #[should_panic(expected = "hash table without a slot vector")]
    fn slot_vec_panics_without_vector() {
        let ht: HashTable = unsafe { ::core::mem::zeroed() };
        let _ = slot_vec(&ht);
    }

    #[test]
    fn is_real_item_classifies_null_sentinel_and_real() {
        // Safe `fn`: null and the deleted-item sentinel are not real; any other
        // non-null pointer is.
        assert!(!is_real_item(::core::ptr::null()));
        assert!(!is_real_item(hash_deleted_item));
        let local = 0u8;
        let real = (&raw const local).cast::<c_void>();
        assert!(is_real_item(real));
    }

    #[test]
    fn hash_stats_string_matches_c_percent_formatting() {
        // The exact `Load=%lu/%lu=%.0f%%, Rehash=%u, Collisions=%lu/%lu=%.0f%%`
        // bytes glibc printed, including rounding of the percentages.
        assert_eq!(
            hash_stats_string(219, 1024, 0, 31, 251),
            "Load=219/1024=21%, Rehash=0, Collisions=31/251=12%"
        );
        assert_eq!(
            hash_stats_string(1, 2, 3, 2, 3),
            "Load=1/2=50%, Rehash=3, Collisions=2/3=67%"
        );
    }

    #[test]
    fn hash_stats_string_zero_lookups_prints_zero_percent() {
        // The lookups==0 guard takes the 0.0 branch instead of dividing.
        assert_eq!(
            hash_stats_string(0, 16, 0, 0, 0),
            "Load=0/16=0%, Rehash=0, Collisions=0/0=0%"
        );
    }

    /// The pre-cleanup `hash_print_stats`, kept verbatim as a differential oracle.
    unsafe fn hash_print_stats_unsafe_oracle(ht: *mut HashTable) {
        let stats = hash_stats_string(
            (*ht).ht_fill,
            (*ht).ht_size,
            (*ht).ht_rehashes,
            (*ht).ht_collisions,
            (*ht).ht_lookups,
        );
        crate::output::trace_out(stats.as_bytes());
    }

    #[test]
    fn hash_print_stats_reads_the_table_counters() {
        // Drive the safe version and the preserved unsafe one over the same
        // real table: both read only the counters, never the item vector.
        unsafe {
            let mut ht: HashTable = ::core::mem::zeroed();
            hash_init(&raw mut ht, 4, None, None, None);
            ht.ht_fill = 3;
            ht.ht_rehashes = 2;
            ht.ht_collisions = 5;
            ht.ht_lookups = 9;
            let before = (ht.ht_fill, ht.ht_size, ht.ht_lookups, ht.ht_vec);
            hash_print_stats(&ht);
            hash_print_stats_unsafe_oracle(&raw mut ht);
            assert_eq!(before, (ht.ht_fill, ht.ht_size, ht.ht_lookups, ht.ht_vec));
            assert_eq!(
                hash_stats_string(ht.ht_fill, ht.ht_size, 2, 5, 9),
                "Load=3/8=38%, Rehash=2, Collisions=5/9=56%"
            );
            ht.ht_fill = 0;
            hash_free(&mut ht, false);
        }
    }

    /// The pre-cleanup `hash_init`, kept verbatim as a differential oracle.
    unsafe fn hash_init_unsafe_oracle(
        ht: *mut HashTable,
        size: u64,
        hash_1: hash_func_t,
        hash_2: hash_func_t,
        hash_cmp: hash_cmp_func_t,
    ) {
        (*ht).ht_size = round_up_2(size);
        (*ht).ht_empty_slots = (*ht).ht_size;
        (*ht).ht_vec = xcalloc(::core::mem::size_of::<*mut c_void>() * (*ht).ht_size as size_t)
            as *mut *mut c_void;
        if (*ht).ht_vec.is_null() {
            use std::io::Write;
            let _ = write!(
                std::io::stderr(),
                "can't allocate {} bytes for hash table: memory exhausted",
                (*ht).ht_size * ::core::mem::size_of::<*mut c_void>() as u64,
            );
            exit(MAKE_TROUBLE);
        }

        (*ht).ht_capacity = (*ht).ht_size - (*ht).ht_size / 16;
        (*ht).ht_fill = 0;
        (*ht).ht_collisions = 0;
        (*ht).ht_lookups = 0;
        (*ht).ht_rehashes = 0;
        (*ht).set_ht_in_map(0);
        (*ht).ht_hash_1 = hash_1;
        (*ht).ht_hash_2 = hash_2;
        (*ht).ht_compare = hash_cmp;
    }

    #[test]
    fn hash_init_matches_unsafe_oracle() {
        for size in [0u64, 1, 4, 7, 8, 500, 1000, 8000] {
            // Start from garbage counters so every field must be overwritten.
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for ht in &mut tables {
                ht.ht_fill = 99;
                ht.ht_collisions = 7;
                ht.ht_lookups = 11;
                ht.ht_rehashes = 3;
                ht.ht_in_map = 1;
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_init(
                    a,
                    size,
                    Some(test_hash_1),
                    Some(test_hash_2),
                    Some(test_cmp),
                );
                hash_init_unsafe_oracle(
                    b,
                    size,
                    Some(test_hash_1),
                    Some(test_hash_2),
                    Some(test_cmp),
                );
            }
            assert_eq!(
                table_snapshot(a, &[]),
                table_snapshot(b, &[]),
                "size={size}"
            );
            assert_eq!(a.ht_in_map(), b.ht_in_map(), "size={size}");
            assert_eq!(a.ht_hash_1, b.ht_hash_1);
            assert_eq!(a.ht_hash_2, b.ht_hash_2);
            assert_eq!(a.ht_compare, b.ht_compare);
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    /// The pre-cleanup `hash_rehash`, kept verbatim as a differential oracle.
    unsafe fn hash_rehash_unsafe_oracle(ht: *mut HashTable) {
        let old_ht_size = (*ht).ht_size;
        let old_vec = (*ht).ht_vec;
        let old_slots = ::core::slice::from_raw_parts(old_vec, old_ht_size as usize);

        if (*ht).ht_fill >= (*ht).ht_capacity {
            (*ht).ht_size *= 2;
            (*ht).ht_capacity = (*ht).ht_size - ((*ht).ht_size >> 4);
        }
        (*ht).ht_rehashes = (*ht).ht_rehashes.wrapping_add(1);
        (*ht).ht_vec = xcalloc(::core::mem::size_of::<*mut c_void>() * (*ht).ht_size as size_t)
            as *mut *mut c_void;

        for &old_item in old_slots {
            if is_real_item(old_item) {
                let slot = hash_find_slot(ht, old_item)
                    .as_mut()
                    .expect("hash_find_slot always returns a slot");
                *slot = old_item;
            }
        }
        (*ht).ht_empty_slots = (*ht).ht_size - (*ht).ht_fill;
        free(old_vec as *mut c_void);
    }

    unsafe fn test_hash_1(key: *const c_void) -> u64 {
        *key.cast::<u64>()
    }

    unsafe fn test_hash_2(key: *const c_void) -> u64 {
        (*key.cast::<u64>()).wrapping_mul(0x9e37_79b9)
    }

    unsafe fn test_cmp(a: *const c_void, b: *const c_void) -> i32 {
        i32::from(*a.cast::<u64>() != *b.cast::<u64>())
    }

    /// Snapshot of a table: counters plus slot contents (as indices into
    /// `keys`, so two tables over the same keys compare equal).
    fn table_snapshot(ht: &HashTable, keys: &[u64]) -> (Vec<u64>, Vec<Option<usize>>) {
        let counters = vec![
            ht.ht_size,
            ht.ht_capacity,
            ht.ht_fill,
            ht.ht_empty_slots,
            ht.ht_collisions,
            ht.ht_lookups,
            u64::from(ht.ht_rehashes),
        ];
        // SAFETY: `ht` is an initialized table owned by the test.
        let slots = unsafe { table_slots(::core::ptr::from_ref(ht)) };
        let positions = slots
            .iter()
            .map(|&item| {
                if is_real_item(item) {
                    keys.iter().position(|k| ::core::ptr::eq(k, item.cast()))
                } else if item.is_null() {
                    None
                } else {
                    Some(usize::MAX)
                }
            })
            .collect();
        (counters, positions)
    }

    #[test]
    fn hash_rehash_matches_unsafe_oracle() {
        let keys: Vec<u64> = (0..40u64).map(|i| i * 13 + 5).collect();
        // (items to insert, items to delete afterwards) — covers both the
        // grow path and the same-size flush of deleted slots.
        for (insert, delete) in [(0usize, 0usize), (3, 0), (12, 0), (14, 6), (30, 25)] {
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for ht in &mut tables {
                unsafe {
                    hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                    // Insert directly into slots (bypassing auto-rehash) so
                    // the table may sit at capacity before the explicit call.
                    for key in &keys[..insert.min(15)] {
                        let p = ::core::ptr::from_ref(key).cast::<c_void>();
                        let slot = hash_find_slot(ht, p);
                        if (*slot).is_null() {
                            ht.ht_empty_slots -= 1;
                        }
                        *slot = p.cast_mut();
                        ht.ht_fill += 1;
                    }
                    for key in &keys[..delete.min(insert.min(15))] {
                        hash_delete(ht, ::core::ptr::from_ref(key).cast());
                    }
                }
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_rehash(a);
                hash_rehash_unsafe_oracle(b);
            }
            assert_eq!(
                table_snapshot(a, &keys),
                table_snapshot(b, &keys),
                "insert={insert} delete={delete}"
            );
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    /// The pre-cleanup `hash_free`, kept verbatim as a differential oracle.
    unsafe fn hash_free_unsafe_oracle(ht: *mut HashTable, free_items: i32) {
        assert!(
            ht.as_ref().expect("hash table pointer is null").ht_in_map() == 0,
            "hash table modified during mapping"
        );
        if free_items != 0 {
            hash_free_items_unsafe_oracle(ht);
        } else {
            let htr = ht.as_mut().expect("hash table pointer is null");
            htr.ht_fill = 0;
            htr.ht_empty_slots = htr.ht_size;
        }
        let htr = ht.as_mut().expect("hash table pointer is null");
        free(htr.ht_vec as *mut c_void);
        htr.ht_vec = null_mut();
        htr.ht_capacity = 0;
    }

    #[test]
    fn hash_free_matches_unsafe_oracle() {
        // (items to insert, items to delete, free the items too?) — covers
        // empty tables, deleted-slot sentinels, a rehashed table, and both
        // the free-items and keep-items paths.
        for (insert, delete, free_items) in [
            (0usize, 0usize, false),
            (0, 0, true),
            (5, 2, false),
            (5, 2, true),
            (20, 7, true),
            (20, 20, false),
        ] {
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            // Items owned by the test when the table does not free them.
            let mut kept: Vec<*mut c_void> = Vec::new();
            for ht in &mut tables {
                unsafe {
                    hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                    let mut items = Vec::new();
                    for i in 0..insert {
                        let item = libc::malloc(::core::mem::size_of::<u64>()).cast::<u64>();
                        item.write(u64::try_from(i).unwrap() * 13 + 5);
                        hash_insert(ht, item.cast_const());
                        items.push(item.cast::<c_void>());
                    }
                    for &item in &items[..delete] {
                        hash_delete(ht, item);
                        free(item);
                    }
                    if !free_items {
                        kept.extend_from_slice(&items[delete..]);
                    }
                }
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_free(a, free_items);
                hash_free_unsafe_oracle(b, i32::from(free_items));
            }
            let counters = |ht: &HashTable| {
                (
                    ht.ht_vec.is_null(),
                    ht.ht_size,
                    ht.ht_capacity,
                    ht.ht_fill,
                    ht.ht_empty_slots,
                    ht.ht_collisions,
                    ht.ht_lookups,
                    ht.ht_rehashes,
                )
            };
            assert_eq!(
                counters(a),
                counters(b),
                "insert={insert} delete={delete} free_items={free_items}"
            );
            assert!(a.ht_vec.is_null());
            assert_eq!(a.ht_capacity, 0);
            for item in kept {
                unsafe { free(item) };
            }
        }
    }

    /// The pre-cleanup `hash_free_items`, kept verbatim as a differential oracle.
    unsafe fn hash_free_items_unsafe_oracle(ht: *mut HashTable) {
        assert!(
            ht.as_ref().expect("hash table pointer is null").ht_in_map() == 0,
            "hash table modified during mapping"
        );
        for slot in table_slots_mut(ht) {
            if is_real_item(*slot) {
                free(*slot);
            }
            *slot = null_mut();
        }
        let htr = ht.as_mut().expect("hash table pointer is null");
        htr.ht_fill = 0;
        htr.ht_empty_slots = htr.ht_size;
    }

    #[test]
    fn hash_free_items_matches_unsafe_oracle() {
        // (items to insert, items to delete) — covers an empty table,
        // deleted-slot sentinels, a rehashed table, and a fully deleted one.
        for (insert, delete) in [(0usize, 0usize), (5, 0), (5, 2), (20, 7), (20, 20)] {
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for ht in &mut tables {
                unsafe {
                    hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                    let mut items = Vec::new();
                    for i in 0..insert {
                        let item = libc::malloc(::core::mem::size_of::<u64>()).cast::<u64>();
                        item.write(u64::try_from(i).unwrap() * 13 + 5);
                        hash_insert(ht, item.cast_const());
                        items.push(item.cast::<c_void>());
                    }
                    for &item in &items[..delete] {
                        hash_delete(ht, item);
                        free(item);
                    }
                }
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_free_items(a);
                hash_free_items_unsafe_oracle(b);
            }
            let state = |ht: &HashTable| {
                let slots = unsafe { table_slots(ht) };
                (
                    slots.iter().all(|item| item.is_null()),
                    ht.ht_size,
                    ht.ht_capacity,
                    ht.ht_fill,
                    ht.ht_empty_slots,
                    ht.ht_collisions,
                    ht.ht_lookups,
                    ht.ht_rehashes,
                )
            };
            assert_eq!(state(a), state(b), "insert={insert} delete={delete}");
            assert!(state(a).0, "every slot is emptied");
            assert_eq!(a.ht_fill, 0);
            assert_eq!(a.ht_empty_slots, a.ht_size);
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    /// The pre-cleanup `hash_delete_items`, kept verbatim as a differential oracle.
    unsafe fn hash_delete_items_unsafe_oracle(ht: *mut HashTable) {
        assert!(
            ht.as_ref().expect("hash table pointer is null").ht_in_map() == 0,
            "hash table modified during mapping"
        );
        table_slots_mut(ht).fill(null_mut());
        let htr = ht.as_mut().expect("hash table pointer is null");
        htr.ht_fill = 0;
        htr.ht_collisions = 0;
        htr.ht_lookups = 0;
        htr.ht_rehashes = 0;
        htr.ht_empty_slots = htr.ht_size;
    }

    #[test]
    fn hash_delete_items_matches_unsafe_oracle() {
        // (items to insert, items to delete) — covers an empty table,
        // deleted-slot sentinels, a rehashed table, and a fully deleted one.
        let keys: Vec<u64> = (0..20u64).map(|i| i * 13 + 5).collect();
        for (insert, delete) in [(0usize, 0usize), (5, 0), (5, 2), (20, 7), (20, 20)] {
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for ht in &mut tables {
                unsafe {
                    hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                    for key in &keys[..insert] {
                        hash_insert(ht, ::core::ptr::from_ref(key).cast::<c_void>());
                    }
                    for key in &keys[..delete] {
                        hash_delete(ht, ::core::ptr::from_ref(key).cast());
                    }
                }
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_delete_items(a);
                hash_delete_items_unsafe_oracle(b);
            }
            assert_eq!(
                table_snapshot(a, &keys),
                table_snapshot(b, &keys),
                "insert={insert} delete={delete}"
            );
            assert!(unsafe { table_slots(a) }.iter().all(|item| item.is_null()));
            assert_eq!(a.ht_fill, 0);
            assert_eq!(a.ht_empty_slots, a.ht_size);
            assert_eq!((a.ht_collisions, a.ht_lookups, a.ht_rehashes), (0, 0, 0));
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    /// The pre-cleanup `hash_find_slot`, kept verbatim as a differential oracle.
    unsafe fn hash_find_slot_unsafe_oracle(
        ht: *mut HashTable,
        key: *const c_void,
    ) -> *mut *mut c_void {
        let mut deleted_idx: Option<usize> = None;
        let mut hash_2: c_uint = 0;
        let mut hash_1 = ht
            .as_ref()
            .expect("hash table pointer is null")
            .ht_hash_1
            .expect("hash table without ht_hash_1")(key) as c_uint;

        ht.as_mut().expect("hash table pointer is null").ht_lookups = ht
            .as_ref()
            .expect("hash table pointer is null")
            .ht_lookups
            .wrapping_add(1);
        loop {
            hash_1 = (hash_1 as u64
                & (ht.as_ref().expect("hash table pointer is null").ht_size - 1)) as c_uint;
            let idx = hash_1 as usize;
            let slot_val = *table_slots_mut(ht)
                .get(idx)
                .expect("hash index within table size");

            if slot_val.is_null() {
                let target = deleted_idx.unwrap_or(idx);
                return &raw mut table_slots_mut(ht)[target];
            }
            if ::core::ptr::eq(slot_val, hash_deleted_item as *mut c_void) {
                if deleted_idx.is_none() {
                    deleted_idx = Some(idx);
                }
            } else {
                if ::core::ptr::eq(key, slot_val) {
                    return &raw mut table_slots_mut(ht)[idx];
                }
                if ht
                    .as_ref()
                    .expect("hash table pointer is null")
                    .ht_compare
                    .expect("hash table without ht_compare")(key, slot_val)
                    == 0
                {
                    return &raw mut table_slots_mut(ht)[idx];
                }
                ht.as_mut()
                    .expect("hash table pointer is null")
                    .ht_collisions = ht
                    .as_ref()
                    .expect("hash table pointer is null")
                    .ht_collisions
                    .wrapping_add(1);
            }

            if hash_2 == 0 {
                hash_2 = (ht
                    .as_ref()
                    .expect("hash table pointer is null")
                    .ht_hash_2
                    .expect("hash table without ht_hash_2")(key)
                    | 1) as c_uint;
            }
            hash_1 = hash_1.wrapping_add(hash_2);
        }
    }

    /// Hash whose secondary value exceeds 32 bits, to exercise the C
    /// `unsigned int` truncation of the probe.
    unsafe fn test_wide_hash_2(key: *const c_void) -> u64 {
        (*key.cast::<u64>()).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    #[test]
    fn hash_find_slot_matches_unsafe_oracle() {
        let keys: Vec<u64> = (0..64u64).map(|i| i * 13 + 5).collect();
        let probes: Vec<u64> = keys.iter().copied().chain([1, 2, 1000, 7, 99]).collect();
        for hash_2 in [
            test_hash_2 as unsafe fn(*const c_void) -> u64,
            test_wide_hash_2,
        ] {
            for (size, insert, delete)
                in [(8u64, 0usize, 0usize), (8, 6, 2), (16, 14, 5), (64, 50, 20)]
            {
                let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
                for ht in &mut tables {
                    unsafe {
                        hash_init(ht, size, Some(test_hash_1), Some(hash_2), Some(test_cmp));
                        // Populate through the oracle on both tables so the
                        // layouts are identical before comparing lookups.
                        for key in &keys[..insert] {
                            let p = ::core::ptr::from_ref(key).cast::<c_void>();
                            *hash_find_slot_unsafe_oracle(ht, p) = p.cast_mut();
                        }
                        for key in &keys[..delete] {
                            let p = ::core::ptr::from_ref(key).cast::<c_void>();
                            *hash_find_slot_unsafe_oracle(ht, p) = hash_deleted_item.cast_mut();
                        }
                    }
                }
                let [a, b] = &mut tables;
                for probe in &probes {
                    // Look up both by the stored pointer (identity hit) and by
                    // an equal copy (comparator hit).
                    let copy = *probe;
                    for key in [::core::ptr::from_ref(probe), &raw const copy] {
                        let key = key.cast::<c_void>();
                        let (got, want) = unsafe {
                            (hash_find_slot(a, key), hash_find_slot_unsafe_oracle(b, key))
                        };
                        let got_idx = got.addr() - a.ht_vec.addr();
                        let want_idx = want.addr() - b.ht_vec.addr();
                        assert_eq!(got_idx, want_idx, "size={size} probe={probe}");
                    }
                }
                assert_eq!(table_snapshot(a, &keys), table_snapshot(b, &keys));
                for ht in &mut tables {
                    unsafe { hash_free(ht, false) };
                }
            }
        }
    }

    /// The pre-cleanup `hash_insert_at`, kept verbatim as a differential oracle.
    unsafe fn hash_insert_at_unsafe_oracle(
        ht: *mut HashTable,
        item: *const c_void,
        slot: *const c_void,
    ) -> *mut c_void {
        let slot = (slot as *mut *const c_void)
            .as_mut()
            .expect("hash_insert_at: null slot");
        let old_item: *const c_void = *slot;

        assert!((*ht).ht_in_map() == 0, "hash table modified during mapping");

        if !is_real_item(old_item) {
            (*ht).ht_fill = (*ht).ht_fill.wrapping_add(1);
            if old_item.is_null() {
                (*ht).ht_empty_slots = (*ht).ht_empty_slots.wrapping_sub(1);
            }
        }
        *slot = item;

        if (*ht).ht_empty_slots < (*ht).ht_size - (*ht).ht_capacity {
            hash_rehash(ht);
            hash_find_slot(ht, item) as *mut c_void
        } else {
            (&raw mut *slot) as *mut c_void
        }
    }

    #[test]
    fn hash_insert_at_matches_unsafe_oracle() {
        // The second half holds equal-valued copies, which replace existing
        // items via the comparator.
        let all: Vec<u64> = (0..128u64).map(|i| (i % 64) * 13 + 5).collect();
        let (keys, copies) = all.split_at(64);
        let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
        for ht in &mut tables {
            unsafe { hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp)) };
        }
        let [a, b] = &mut tables;
        // Insert enough to force several rehashes, delete some to leave
        // tombstones, then reinsert (reusing deleted slots) and replace.
        let ops = keys
            .iter()
            .map(|k| (k, false))
            .chain(keys[..20].iter().map(|k| (k, true)))
            .chain(keys[..30].iter().map(|k| (k, false)))
            .chain(copies[..40].iter().map(|k| (k, false)));
        for (n, (key, delete)) in ops.enumerate() {
            let p = ::core::ptr::from_ref(key).cast::<c_void>();
            if delete {
                unsafe {
                    hash_delete(a, p);
                    hash_delete(b, p);
                }
                continue;
            }
            let (got, want) = unsafe {
                let sa = hash_find_slot(a, p).cast_const().cast::<c_void>();
                let sb = hash_find_slot(b, p).cast_const().cast::<c_void>();
                (
                    hash_insert_at(a, p, sa),
                    hash_insert_at_unsafe_oracle(b, p, sb),
                )
            };
            let got_idx = got.addr() - a.ht_vec.addr();
            let want_idx = want.addr() - b.ht_vec.addr();
            assert_eq!(got_idx, want_idx, "op {n}");
            assert_eq!(table_snapshot(a, &all), table_snapshot(b, &all), "op {n}");
        }
        assert!(a.ht_rehashes > 0, "test must exercise the rehash path");
        for ht in &mut tables {
            unsafe { hash_free(ht, false) };
        }
    }

    /// The pre-cleanup `hash_insert`, kept verbatim as a differential oracle.
    unsafe fn hash_insert_unsafe_oracle(ht: *mut HashTable, item: *const c_void) -> *mut c_void {
        let slot = hash_find_slot(ht, item)
            .as_mut()
            .expect("hash_find_slot always returns a slot");
        let old_item: *mut c_void = *slot;
        hash_insert_at(ht, item, (&raw mut *slot).cast());
        if is_real_item(old_item) {
            old_item
        } else {
            null_mut()
        }
    }

    #[test]
    fn hash_insert_matches_unsafe_oracle() {
        // The second half holds equal-valued copies, which replace existing
        // items via the comparator and so return the displaced original.
        let all: Vec<u64> = (0..128u64).map(|i| (i % 64) * 13 + 5).collect();
        let (keys, copies) = all.split_at(64);
        let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
        for ht in &mut tables {
            unsafe { hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp)) };
        }
        let [a, b] = &mut tables;
        let ops = keys
            .iter()
            .map(|k| (k, false))
            .chain(keys[..20].iter().map(|k| (k, true)))
            .chain(keys[..30].iter().map(|k| (k, false)))
            .chain(copies[..40].iter().map(|k| (k, false)))
            .chain(keys[..10].iter().map(|k| (k, false)));
        let mut replaced = 0;
        for (n, (key, delete)) in ops.enumerate() {
            let p = ::core::ptr::from_ref(key);
            if delete {
                unsafe {
                    hash_delete(a, p.cast());
                    hash_delete(b, p.cast());
                }
                continue;
            }
            let (got, want) =
                unsafe { (hash_insert(a, p), hash_insert_unsafe_oracle(b, p.cast())) };
            assert_eq!(got.cast::<c_void>(), want, "op {n}");
            replaced += usize::from(!got.is_null());
            assert_eq!(a.ht_fill, b.ht_fill, "op {n}");
            assert_eq!(a.ht_empty_slots, b.ht_empty_slots, "op {n}");
            assert_eq!(a.ht_lookups, b.ht_lookups, "op {n}");
            assert_eq!(table_snapshot(a, &all), table_snapshot(b, &all), "op {n}");
        }
        assert!(replaced > 0, "test must exercise the replace path");
        assert!(a.ht_rehashes > 0, "test must exercise the rehash path");
        for ht in &mut tables {
            unsafe { hash_free(ht, false) };
        }
    }

    /// The pre-cleanup `hash_delete_at`, kept verbatim as a differential oracle.
    unsafe fn hash_delete_at_unsafe_oracle(ht: *mut HashTable, slot: *const c_void) -> *mut c_void {
        let slot = (slot as *mut *const c_void)
            .as_mut()
            .expect("hash_delete_at: null slot");
        let item = *slot as *mut c_void;
        if is_real_item(item) {
            *slot = hash_deleted_item;
            (*ht).ht_fill = (*ht).ht_fill.wrapping_sub(1);
            item
        } else {
            null_mut()
        }
    }

    #[test]
    fn hash_delete_at_matches_unsafe_oracle() {
        let keys: Vec<u64> = (0..24u64).map(|i| i * 7 + 3).collect();
        let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
        for ht in &mut tables {
            unsafe {
                hash_init(ht, 16, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                for key in &keys[..16] {
                    hash_insert(ht, ::core::ptr::from_ref(key));
                }
            }
        }
        let [a, b] = &mut tables;
        // Present keys (real slots), repeats (now deleted slots), and absent
        // keys (empty slots).
        let ops = keys[..10].iter().chain(&keys[..5]).chain(&keys[16..]);
        for (n, key) in ops.enumerate() {
            let p = ::core::ptr::from_ref(key).cast::<c_void>();
            let (got, want) = unsafe {
                let sa = hash_find_slot(a, p).as_mut().expect("slot");
                let sb = hash_find_slot(b, p).cast_const().cast::<c_void>();
                (hash_delete_at(a, sa), hash_delete_at_unsafe_oracle(b, sb))
            };
            assert_eq!(got, want, "op {n}");
            assert_eq!(table_snapshot(a, &keys), table_snapshot(b, &keys), "op {n}");
        }
        assert_eq!(a.ht_fill, 6);
        for ht in &mut tables {
            unsafe { hash_free(ht, false) };
        }
    }

    /// The pre-cleanup `hash_find_item`, kept verbatim as a differential oracle.
    unsafe fn hash_find_item_unsafe_oracle(ht: *mut HashTable, key: *const c_void) -> *mut c_void {
        let slot = hash_find_slot(ht, key)
            .as_mut()
            .expect("hash_find_slot always returns a slot");
        if is_real_item(*slot) {
            *slot
        } else {
            null_mut()
        }
    }

    #[test]
    fn hash_find_item_matches_unsafe_oracle() {
        let keys: Vec<u64> = (0..24u64).map(|i| i * 11 + 2).collect();
        let mut ht: HashTable = unsafe { ::core::mem::zeroed() };
        unsafe {
            hash_init(
                &raw mut ht,
                8,
                Some(test_hash_1),
                Some(test_hash_2),
                Some(test_cmp),
            );
            for key in &keys[..16] {
                hash_insert(&raw mut ht, ::core::ptr::from_ref(key).cast::<c_void>());
            }
            // Leave deleted slots behind so lookups probe past them.
            for key in &keys[..4] {
                hash_delete(&raw mut ht, ::core::ptr::from_ref(key).cast());
            }
        }
        // Deleted keys, present keys, and keys never inserted; each looked up
        // through an equal-valued copy so the compare callback decides.
        for (n, key) in keys.iter().enumerate() {
            let probe = *key;
            let p = (&raw const probe).cast::<c_void>();
            let (got, want) = unsafe {
                (
                    hash_find_item::<u64>(&raw mut ht, p),
                    hash_find_item_unsafe_oracle(&raw mut ht, p),
                )
            };
            assert_eq!(got.cast::<c_void>(), want, "key {n}");
            let expected = (4..16).contains(&n).then(|| ::core::ptr::from_ref(key));
            assert_eq!(
                got.cast_const(),
                expected.unwrap_or(::core::ptr::null()),
                "key {n}"
            );
        }
        unsafe { hash_free(&mut ht, false) };
    }

    /// The pre-cleanup `hash_load`, kept verbatim as a differential oracle.
    unsafe fn hash_load_unsafe_oracle(
        ht: *mut HashTable,
        item_table: *const c_void,
        cardinality: u64,
        size: u64,
    ) {
        if cardinality == 0 {
            return;
        }
        let row_size = size as usize;
        let total_size = (cardinality as usize)
            .checked_mul(row_size)
            .expect("hash_load item table size overflow");
        let items = ::core::slice::from_raw_parts(item_table as *const u8, total_size);
        for item in items.chunks_exact(row_size) {
            hash_insert(ht, item.as_ptr() as *const c_void);
        }
    }

    #[test]
    fn hash_load_matches_unsafe_oracle() {
        // Includes a duplicate key so the "replace existing" path is hit, and
        // enough items to force rehashes from a small initial size.
        let all: &'static [u64] = Box::leak(
            (0..40u64)
                .map(|i| i * 13 + 5)
                .chain([5, 18])
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        for count in [0usize, 1, 7, 15, 40, all.len()] {
            let items = &all[..count];
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for ht in &mut tables {
                unsafe { hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp)) };
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_load(a, items);
                hash_load_unsafe_oracle(
                    b,
                    items.as_ptr().cast(),
                    count as u64,
                    ::core::mem::size_of::<u64>() as u64,
                );
            }
            assert_eq!(
                table_snapshot(a, all),
                table_snapshot(b, all),
                "count={count}"
            );
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    /// The pre-cleanup `hash_map`, kept verbatim as a differential oracle.
    unsafe fn hash_map_unsafe_oracle(ht: *mut HashTable, map: hash_map_func_t) {
        let map = map.expect("hash_map without callback");
        ht.as_mut()
            .expect("hash table pointer is null")
            .set_ht_in_map(1);
        for &item in table_slots(ht) {
            if is_real_item(item) {
                map(item);
            }
        }
        ht.as_mut()
            .expect("hash table pointer is null")
            .set_ht_in_map(0);
    }

    /// The pre-cleanup `hash_map_arg`, kept verbatim as a differential oracle.
    unsafe fn hash_map_arg_unsafe_oracle(
        ht: *mut HashTable,
        map: hash_map_arg_func_t,
        arg: *mut c_void,
    ) {
        let map = map.expect("hash_map_arg without callback");
        (*ht).set_ht_in_map(1);
        for &item in table_slots(ht) {
            if is_real_item(item) {
                map(item, arg);
            }
        }
        (*ht).set_ht_in_map(0);
    }

    /// Map-with-arg callback: add the item's value to the `u64` sum in `arg`
    /// and bump the item, so both visit order-independence and per-item
    /// visits are observable.
    unsafe fn sum_and_bump_item(item: *const c_void, arg: *mut c_void) {
        let item = item.cast_mut().cast::<u64>();
        *arg.cast::<u64>() += *item;
        *item += 1000;
    }

    #[test]
    fn hash_map_arg_matches_unsafe_oracle() {
        for (insert, delete) in [(0usize, 0usize), (5, 0), (5, 2), (30, 11)] {
            let key_of = |i: usize| u64::try_from(i).unwrap() * 13 + 5;
            let mut items: [Vec<u64>; 2] = [
                (0..insert).map(key_of).collect(),
                (0..insert).map(key_of).collect(),
            ];
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for (ht, keys) in tables.iter_mut().zip(&mut items) {
                unsafe {
                    hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                    for key in keys.iter_mut() {
                        hash_insert(ht, ::core::ptr::from_mut(key).cast_const());
                    }
                    for key in &keys[..delete] {
                        hash_delete(ht, ::core::ptr::from_ref(key).cast());
                    }
                }
            }
            let mut sums = [0u64; 2];
            let [a, b] = &mut tables;
            let [sum_a, sum_b] = &mut sums;
            unsafe {
                hash_map_arg(a, sum_and_bump_item, ::core::ptr::from_mut(sum_a).cast());
                hash_map_arg_unsafe_oracle(
                    b,
                    Some(sum_and_bump_item),
                    ::core::ptr::from_mut(sum_b).cast(),
                );
            }
            assert_eq!(a.ht_in_map(), 0);
            assert_eq!(a.ht_in_map(), b.ht_in_map());
            assert_eq!(sums[0], sums[1], "insert={insert} delete={delete}");
            assert_eq!(items[0], items[1], "insert={insert} delete={delete}");
            let want_sum: u64 = (delete..insert).map(key_of).sum();
            assert_eq!(sums[0], want_sum);
            for (i, &v) in items[0].iter().enumerate() {
                let base = key_of(i);
                let want = if i < delete { base } else { base + 1000 };
                assert_eq!(v, want, "item {i}");
            }
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    /// Map callback: bump the `u64` item in place so each visit is visible.
    unsafe fn bump_item(item: *const c_void) {
        *item.cast_mut().cast::<u64>() += 1000;
    }

    #[test]
    fn hash_map_matches_unsafe_oracle() {
        // (items to insert, items to delete): covers empty tables, tombstones
        // (which must be skipped), and a rehashed table.
        for (insert, delete) in [(0usize, 0usize), (5, 0), (5, 2), (30, 11)] {
            let key_of = |i: usize| u64::try_from(i).unwrap() * 13 + 5;
            let mut items: [Vec<u64>; 2] = [
                (0..insert).map(key_of).collect(),
                (0..insert).map(key_of).collect(),
            ];
            let mut tables: [HashTable; 2] = unsafe { ::core::mem::zeroed() };
            for (ht, keys) in tables.iter_mut().zip(&mut items) {
                unsafe {
                    hash_init(ht, 8, Some(test_hash_1), Some(test_hash_2), Some(test_cmp));
                    for key in keys.iter_mut() {
                        hash_insert(ht, ::core::ptr::from_mut(key).cast_const());
                    }
                    for key in &keys[..delete] {
                        hash_delete(ht, ::core::ptr::from_ref(key).cast());
                    }
                }
            }
            let [a, b] = &mut tables;
            unsafe {
                hash_map(a, bump_item);
                hash_map_unsafe_oracle(b, Some(bump_item));
            }
            assert_eq!(a.ht_in_map(), 0);
            assert_eq!(a.ht_in_map(), b.ht_in_map());
            assert_eq!(items[0], items[1], "insert={insert} delete={delete}");
            // Deleted items were not visited; live ones were, exactly once.
            for (i, &v) in items[0].iter().enumerate() {
                let base = key_of(i);
                let want = if i < delete { base } else { base + 1000 };
                assert_eq!(v, want, "item {i}");
            }
            for ht in &mut tables {
                unsafe { hash_free(ht, false) };
            }
        }
    }

    #[test]
    fn round_up_2_known_values() {
        // 0 maps to 1; otherwise the result is the next power of two strictly
        // above the input's top set bit, so exact powers of two are doubled.
        assert_eq!(round_up_2(0), 1);
        assert_eq!(round_up_2(1), 2);
        assert_eq!(round_up_2(2), 4);
        assert_eq!(round_up_2(3), 4);
        assert_eq!(round_up_2(15), 16);
        assert_eq!(round_up_2(16), 32);
        assert_eq!(round_up_2(17), 32);
        assert_eq!(round_up_2(1000), 1024);
    }

    #[test]
    fn round_up_2_matches_bit_length_formula() {
        // For every input the result equals `1 << bit_length(n)` (with
        // `bit_length(0) == 0`), which is what the hash table relies on.
        for n in (0u64..4096).chain([
            65_535,
            65_536,
            65_537,
            (1 << 31) - 1,
            1 << 31,
            (1 << 32) + 1,
            (1 << 62) + 12345,
        ]) {
            let expected = 1u64 << (64 - n.leading_zeros());
            assert_eq!(round_up_2(n), expected, "round_up_2({n})");
        }
    }

    fn legacy_jhash(bytes: &[u8]) -> c_uint {
        let mut length = bytes.len();
        let mut offset = 0usize;
        let mut c = JHASH_INITVAL.wrapping_add(length as c_uint);
        let mut b = c;
        let mut a = b;

        while length > 12 {
            a = a.wrapping_add(load_partial_word(&bytes[offset..offset + 4]));
            b = b.wrapping_add(load_partial_word(&bytes[offset + 4..offset + 8]));
            c = c.wrapping_add(load_partial_word(&bytes[offset + 8..offset + 12]));
            jhash_mix!(a, b, c);
            length -= 12;
            offset += 12;
        }

        if length == 0 {
            return c;
        }
        if length > 8 {
            a = a.wrapping_add(load_partial_word(&bytes[offset..offset + 4]));
            length -= 4;
            offset += 4;
        }
        if length > 4 {
            b = b.wrapping_add(load_partial_word(&bytes[offset..offset + 4]));
            length -= 4;
            offset += 4;
        }
        if length == 4 {
            c = c.wrapping_add((bytes[offset + 3] as c_uint) << 24);
        }
        if length >= 3 {
            c = c.wrapping_add((bytes[offset + 2] as c_uint) << 16);
        }
        if length >= 2 {
            c = c.wrapping_add((bytes[offset + 1] as c_uint) << 8);
        }
        c = c.wrapping_add(bytes[offset] as c_uint);

        jhash_final!(a, b, c);
        c
    }

    #[test]
    fn jhash_matches_legacy_pointer_loop() {
        for input in [
            &b""[..],
            b"a",
            b"abc",
            b"abcd",
            b"abcde",
            b"abcdefgh",
            b"abcdefghijkl",
            b"abcdefghijklm",
            b"abcdefghijklmnopqrstuvw",
        ] {
            let actual = jhash(input);
            assert_eq!(actual, legacy_jhash(input), "{input:?}");
        }
    }

    fn legacy_string_word(bytes: &[u8], remaining: usize) -> (c_uint, c_uint) {
        let mut word = [0u8; UINTSZ];
        let len = remaining.min(UINTSZ);
        word[..len].copy_from_slice(&bytes[..len]);
        let val = c_uint::from_ne_bytes(word);
        let have_nul = val.wrapping_sub(0x01010101) & !val & 0x80808080;
        (val, have_nul)
    }

    fn legacy_add_until_nul(acc: c_uint, val: c_uint, have_nul: c_uint) -> c_uint {
        if have_nul == 0 {
            acc.wrapping_add(val)
        } else if val & 0xff != 0 {
            if val & 0xff00 == 0 {
                acc.wrapping_add(val & 0xff)
            } else if val & 0xff0000 == 0 {
                acc.wrapping_add(val & 0xffff)
            } else {
                acc.wrapping_add(val)
            }
        } else {
            acc
        }
    }

    fn legacy_jhash_string(bytes: &[u8]) -> c_uint {
        let mut offset = 0usize;
        let mut remaining = bytes.len();
        let mut a = JHASH_INITVAL;
        let mut b = JHASH_INITVAL;
        let mut c = JHASH_INITVAL;

        'words: loop {
            for lane in 0..3 {
                let (val, have_nul) = legacy_string_word(&bytes[offset..], remaining);
                let acc = match lane {
                    0 => &mut a,
                    1 => &mut b,
                    _ => &mut c,
                };
                *acc = legacy_add_until_nul(*acc, val, have_nul);
                if have_nul != 0 {
                    break 'words;
                }
                offset += UINTSZ;
                assert!(remaining >= UINTSZ);
                remaining -= UINTSZ;
            }
            jhash_mix!(a, b, c);
        }

        jhash_final!(a, b, c);
        c.wrapping_add(offset as c_uint)
    }

    #[test]
    fn jhash_string_matches_legacy_word_loop() {
        for input in [
            "",
            "a",
            "abc",
            "abcd",
            "abcde",
            "abcdefgh",
            "abcdefghijkl",
            "abcdefghijklm",
            "target%pattern",
        ] {
            let actual = jhash_string(input.as_bytes());
            assert_eq!(actual, legacy_jhash_string(input.as_bytes()), "{input:?}");
        }
    }
}
