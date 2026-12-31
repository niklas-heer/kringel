//! Slab allocator with per-class free lists for heap objects up to 64 bytes.
//!
//! Plain objects (no `Drop` glue and no `Attributes`) are allocated from these slabs and
//! linked into `Heap::plain_first`, so `Heap::drop` frees their slabs in bulk without
//! walking every object. Droppable small objects (such as `List`, `Instance` with
//! `Attributes`, and `IteratorObject`) also allocate from slabs, stay on
//! `Heap::tracked_first` so their data is dropped exactly once, and return their slots to
//! the free list on sweep.
//!
//! Builds for Miri (`cfg(miri)`) and `AddressSanitizer` (`--cfg kringel_plain_allocation`)
//! bypass slabs so those checkers detect uses of freed objects. Pass
//! `--cfg kringel_force_slabs` to test the slabs themselves under Miri or ASAN.

use std::alloc::{self, Layout};
use std::cell::{Cell, RefCell};
use std::ptr;

use super::{Header, SLAB_MASK, SLAB_SHIFT};
use crate::value::MIN_ALIGNMENT;

/// Whether objects up to [`MAX_SLAB_SIZE`] bytes come from slabs instead of one global
/// allocation per object.
#[allow(
    unexpected_cfgs,
    reason = "declared in Cargo.toml check-cfg for asan and miri slab toggles"
)]
pub(super) const USE_SLABS: bool =
    cfg!(kringel_force_slabs) || !(cfg!(miri) || cfg!(kringel_plain_allocation));

/// Largest object size served from slabs, in bytes.
pub(super) const MAX_SLAB_SIZE: usize = 64;

const CLASS_COUNT: usize = 3;
/// Starting slot count for the first slab of a class (`12 + 24 = 36` fits an idle
/// engine's startup objects in two small slabs without trailing waste).
const INITIAL_SLOTS: usize = 12;
/// Cap on a single slab allocation. Smaller under Miri so reclamation tests stay fast.
const MAX_SLAB_BYTES: usize = if cfg!(miri) { 4096 } else { 32 * 1024 };
/// Alignment of every slab allocation and every carved slot.
const SLAB_ALIGNMENT: usize = 16;

const _: () = assert!(SLAB_ALIGNMENT >= MIN_ALIGNMENT);
const _: () = assert!(SLAB_ALIGNMENT >= align_of::<FreeNode>());
const _: () = assert!(size_of::<FreeNode>() <= 32);

/// Intrusive free-list link written into the first 8 bytes of a freed slab slot.
#[repr(C)]
struct FreeNode {
    next: *mut Self,
}

/// Returns the slab size-class index (`0..3`) for an object of `size` bytes, or `None` if
/// it is larger than [`MAX_SLAB_SIZE`].
#[inline]
pub(super) const fn class_index(size: usize) -> Option<usize> {
    if size == 0 || size > MAX_SLAB_SIZE {
        return None;
    }
    if size <= 32 {
        Some(0)
    } else if size <= 48 {
        Some(1)
    } else {
        Some(2)
    }
}

/// Encodes a slab class index (`0..3`) into [`Header::flags`].
#[inline]
pub(super) const fn flag_for_class(class: usize) -> u8 {
    match class {
        0 => 1 << SLAB_SHIFT,
        1 => 2 << SLAB_SHIFT,
        _ => 3 << SLAB_SHIFT,
    }
}

/// Decodes the slab class index (`0..3`) from [`Header::flags`], or `None` for objects
/// allocated directly from the global allocator.
#[inline]
pub(super) const fn class_from_flags(flags: u8) -> Option<usize> {
    match (flags & SLAB_MASK) >> SLAB_SHIFT {
        1 => Some(0),
        2 => Some(1),
        3 => Some(2),
        _ => None,
    }
}

struct Slab {
    /// Original pointer returned by `alloc::alloc(layout)`.
    base: *mut u8,
    layout: Layout,
    slots: usize,
    /// Scratch count of surviving objects, used only during empty-slab reclamation.
    live: usize,
}

// SAFETY: A `Slab` exclusively owns its raw allocation from `alloc::alloc`.
unsafe impl Send for Slab {}

struct SizeClass {
    slot_size: usize,
    /// Singly-linked list of reusable slots across all live slabs in this class.
    free: Cell<*mut FreeNode>,
    /// Next uncarved slot in the active slab (equal to `bump_end` when exhausted).
    bump: Cell<*mut u8>,
    /// One past the end of the active slab, or null when there is no active bump slab.
    bump_end: Cell<*mut u8>,
    /// Number of slots currently handed out (live objects plus in-flight allocations).
    live: Cell<usize>,
    /// Total bytes across all slabs currently held by this class.
    slab_bytes: Cell<usize>,
    /// Slot count for the next slab, doubling from [`INITIAL_SLOTS`] up to the cap.
    next_slots: Cell<usize>,
    /// Owned slab allocations, kept sorted by `base.addr()` for binary search.
    slabs: RefCell<Vec<Slab>>,
}

impl SizeClass {
    const fn new(slot_size: usize) -> Self {
        Self {
            slot_size,
            free: Cell::new(ptr::null_mut()),
            bump: Cell::new(ptr::null_mut()),
            bump_end: Cell::new(ptr::null_mut()),
            live: Cell::new(0),
            slab_bytes: Cell::new(0),
            next_slots: Cell::new(INITIAL_SLOTS),
            slabs: RefCell::new(Vec::new()),
        }
    }

    #[inline]
    fn alloc(&self) -> Option<*mut u8> {
        let head = self.free.get();
        if !head.is_null() {
            // SAFETY: Every node on `self.free` points to a free, aligned slot in a live
            // slab whose first bytes hold `FreeNode`.
            let next = unsafe { (*head).next };
            self.free.set(next);
            self.live.set(self.live.get() + 1);
            return Some(head.cast());
        }
        let bump = self.bump.get();
        let end = self.bump_end.get();
        if bump != end {
            // SAFETY: `bump` and `end` delimit a non-empty multiple of `self.slot_size`
            // inside the active slab, so `bump.add(self.slot_size)` stays in bounds.
            let next_bump = unsafe { bump.add(self.slot_size) };
            self.bump.set(next_bump);
            self.live.set(self.live.get() + 1);
            return Some(bump);
        }
        self.alloc_from_new_slab()
    }

    #[cold]
    #[inline(never)]
    fn alloc_from_new_slab(&self) -> Option<*mut u8> {
        let max_slots = (MAX_SLAB_BYTES / self.slot_size).max(INITIAL_SLOTS);
        let slots = self.next_slots.get().clamp(INITIAL_SLOTS, max_slots);
        let bytes = slots.checked_mul(self.slot_size)?;
        let layout = Layout::from_size_align(bytes, SLAB_ALIGNMENT).ok()?;
        // SAFETY: `bytes >= INITIAL_SLOTS * 32 > 0`.
        let base = unsafe { alloc::alloc(layout) };
        if base.is_null() {
            return None;
        }
        let mut slabs = self.slabs.borrow_mut();
        if slabs.try_reserve(1).is_err() {
            // SAFETY: `base` was just allocated with `layout` and is not stored.
            unsafe { alloc::dealloc(base, layout) };
            return None;
        }
        let addr = base.addr();
        let position = slabs.partition_point(|slab| slab.base.addr() < addr);
        slabs.insert(
            position,
            Slab {
                base,
                layout,
                slots,
                live: 0,
            },
        );
        drop(slabs);
        self.slab_bytes.set(self.slab_bytes.get() + bytes);
        self.next_slots.set(slots.saturating_mul(2).min(max_slots));
        // SAFETY: `slots >= INITIAL_SLOTS >= 2`, so `slot_size` and `bytes` are within
        // (or one past the end of) the newly allocated slab.
        unsafe {
            self.bump.set(base.add(self.slot_size));
            self.bump_end.set(base.add(bytes));
        }
        self.live.set(self.live.get() + 1);
        Some(base)
    }

    /// Returns a slot to this class's free list.
    ///
    /// # Safety
    ///
    /// `slot` must belong to a live slab of this class and must not be used again while
    /// on the free list.
    #[inline]
    unsafe fn free_slot(&self, slot: *mut u8) {
        #[allow(
            clippy::cast_ptr_alignment,
            reason = "every slab slot is aligned to SLAB_ALIGNMENT >= align_of::<FreeNode>()"
        )]
        let node = slot.cast::<FreeNode>();
        let head = self.free.get();
        // SAFETY: `slot` is exclusive, aligned, and at least 32 bytes wide.
        unsafe { node.write(FreeNode { next: head }) };
        self.free.set(node);
        self.live.set(self.live.get().saturating_sub(1));
    }

    /// Frees every slab in this class. Called when `live == 0` or on `Drop`.
    fn free_all(&mut self) {
        let slabs = self.slabs.get_mut();
        for slab in slabs.drain(..) {
            // SAFETY: No live objects remain in these slabs (either `live == 0` or
            // `Heap::drop` already ran all payload drops).
            unsafe { alloc::dealloc(slab.base, slab.layout) };
        }
        self.free.set(ptr::null_mut());
        self.bump.set(ptr::null_mut());
        self.bump_end.set(ptr::null_mut());
        self.slab_bytes.set(0);
        self.next_slots.set(INITIAL_SLOTS);
    }

    /// Frees slabs whose `live` count is 0 after [`Slabs::reclaim_empty`] counted all
    /// surviving objects.
    ///
    /// # Safety
    ///
    /// `slab.live` must equal the exact number of surviving objects in each slab, and no
    /// references to any heap object may exist.
    unsafe fn reclaim_marked_slabs(&mut self) {
        let slabs = self.slabs.get_mut();
        if !slabs.iter().any(|slab| slab.live == 0) {
            return;
        }
        let bump = self.bump.get();
        let bump_end = self.bump_end.get();
        if bump == bump_end || find_slab(slabs, bump.addr()).is_some_and(|slab| slab.live == 0) {
            self.bump.set(ptr::null_mut());
            self.bump_end.set(ptr::null_mut());
        }
        let mut link: *mut *mut FreeNode = self.free.as_ptr();
        loop {
            // SAFETY: `link` is `self.free` or the `next` field of a kept `FreeNode`.
            let node = unsafe { *link };
            if node.is_null() {
                break;
            }
            if find_slab(slabs, node.addr()).is_some_and(|slab| slab.live == 0) {
                // SAFETY: `node` is a valid `FreeNode` on `self.free`.
                unsafe { *link = (*node).next };
            } else {
                // SAFETY: `node` stays on `self.free`; this only takes the address of `next`.
                link = unsafe { &raw mut (*node).next };
            }
        }
        let mut reclaimed_bytes: usize = 0;
        let mut max_retained_slots: usize = INITIAL_SLOTS;
        slabs.retain(|slab| {
            if slab.live == 0 {
                reclaimed_bytes = reclaimed_bytes.saturating_add(slab.layout.size());
                // SAFETY: No live object, free-list node, or bump cursor points into `slab`.
                unsafe { alloc::dealloc(slab.base, slab.layout) };
                false
            } else {
                max_retained_slots = max_retained_slots.max(slab.slots);
                true
            }
        });
        self.slab_bytes
            .set(self.slab_bytes.get().saturating_sub(reclaimed_bytes));
        let max_slots = (MAX_SLAB_BYTES / self.slot_size).max(INITIAL_SLOTS);
        self.next_slots
            .set(max_retained_slots.saturating_mul(2).min(max_slots));
    }
}

impl Drop for SizeClass {
    fn drop(&mut self) {
        self.free_all();
    }
}

// SAFETY: `SizeClass` owns its slab allocations exclusively and is not `Sync`, so moving
// it between threads moves all slabs and free-list pointers together.
unsafe impl Send for SizeClass {}

fn find_slab(slabs: &[Slab], addr: usize) -> Option<&Slab> {
    let position = slabs.partition_point(|slab| slab.base.addr() <= addr);
    let index = position.checked_sub(1)?;
    let slab = slabs.get(index)?;
    let start = slab.base.addr();
    let end = start.saturating_add(slab.layout.size());
    (addr >= start && addr < end).then_some(slab)
}

fn find_slab_mut(slabs: &mut [Slab], addr: usize) -> Option<&mut Slab> {
    let position = slabs.partition_point(|slab| slab.base.addr() <= addr);
    let index = position.checked_sub(1)?;
    let slab = slabs.get_mut(index)?;
    let start = slab.base.addr();
    let end = start.saturating_add(slab.layout.size());
    (addr >= start && addr < end).then_some(slab)
}

/// Three size classes (32, 48 and 64 bytes) owned by one [`super::Heap`].
pub(super) struct Slabs {
    classes: [SizeClass; CLASS_COUNT],
}

impl Slabs {
    pub(super) const fn new() -> Self {
        Self {
            classes: [SizeClass::new(32), SizeClass::new(48), SizeClass::new(64)],
        }
    }

    #[inline]
    pub(super) fn alloc(&self, class: usize) -> Option<*mut u8> {
        self.classes.get(class)?.alloc()
    }

    /// Returns a slot to the free list of `class`.
    ///
    /// # Safety
    ///
    /// `slot` must point to a currently allocated slot of `class` in `self`, and nothing
    /// may access the old object afterwards.
    #[inline]
    pub(super) unsafe fn free_slot(&self, slot: *mut u8, class: usize) {
        if let Some(pool) = self.classes.get(class) {
            // SAFETY: Caller guarantees `slot` belongs to `pool` and is no longer used.
            unsafe { pool.free_slot(slot) };
        }
    }

    /// Frees empty slabs after a sweep.
    ///
    /// Classes with zero live objects release all of their slabs immediately. Classes
    /// whose slab memory exceeds `threshold` release every slab that holds no surviving
    /// object.
    ///
    /// # Safety
    ///
    /// `plain_first` and `tracked_first` must contain every live object of the heap, and
    /// no references to any heap object may exist.
    pub(super) unsafe fn reclaim_empty(
        &mut self,
        plain_first: *mut Header,
        tracked_first: *mut Header,
        threshold: usize,
    ) {
        let mut partial_mask: u8 = 0;
        for (index, pool) in self.classes.iter_mut().enumerate() {
            if pool.live.get() == 0 {
                if !pool.slabs.get_mut().is_empty() {
                    pool.free_all();
                }
                continue;
            }
            if pool.slab_bytes.get() > threshold && pool.slabs.get_mut().len() > 1 {
                for slab in pool.slabs.get_mut() {
                    slab.live = 0;
                }
                partial_mask |= 1 << index;
            }
        }
        if partial_mask == 0 {
            return;
        }
        // SAFETY: Both lists contain only live objects (rule 1).
        unsafe {
            self.count_live_in_list(plain_first, partial_mask);
            self.count_live_in_list(tracked_first, partial_mask);
        }
        for (index, pool) in self.classes.iter_mut().enumerate() {
            if partial_mask & (1 << index) != 0 {
                // SAFETY: `slab.live` now reflects every surviving object in `pool`.
                unsafe { pool.reclaim_marked_slabs() };
            }
        }
    }

    /// # Safety
    ///
    /// `object` must be null or the head of a valid intrusive list of live objects.
    unsafe fn count_live_in_list(&mut self, mut object: *mut Header, partial_mask: u8) {
        while !object.is_null() {
            // SAFETY: `object` is live by rule 1.
            let (flags, next) = unsafe { ((*object).flags, (*object).next) };
            if let Some(class) = class_from_flags(flags)
                && partial_mask & (1 << class) != 0
                && let Some(pool) = self.classes.get_mut(class)
                && let Some(slab) = find_slab_mut(pool.slabs.get_mut(), object.addr())
            {
                slab.live += 1;
            }
            object = next;
        }
    }

    #[cfg(test)]
    pub(super) fn slab_bytes(&self) -> usize {
        self.classes.iter().map(|pool| pool.slab_bytes.get()).sum()
    }
}
