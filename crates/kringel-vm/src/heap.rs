//! The objects of one engine and the garbage collector that frees them.
//!
//! The collector marks every object that the roots reach, then frees the rest.
//! It runs only when [`Heap::collect`] is called, never during an allocation.
//!
//! The safety comments in this file rely on these rules:
//!
//! 1. Every object in the list that starts at `Heap::first` came from
//!    `Heap::alloc_with_type` and is not freed yet. Objects leave the list
//!    before they are freed.
//! 2. A heap value points to an object in the list of the heap it is used with.
//!    The rule at [`Value`] and the contracts of [`Heap::collect`] and
//!    [`HeapType`] keep this true.
//! 3. A pointer to an object may access the whole object, and starts at its header.
//! 4. Objects are freed only through `&mut Heap`, so no reference from
//!    [`Heap::get`] exists then.

#![allow(
    unsafe_code,
    reason = "the collector decides when an object ends, which Rust cannot check"
)]
#![allow(
    clippy::arithmetic_side_effects,
    reason = "the heap counts objects that exist in memory, so the counts cannot overflow"
)]

use std::alloc::{Layout, handle_alloc_error};
use std::any;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use num_bigint::BigInt;

use crate::value::{MIN_ALIGNMENT, Value};

/// The heap requests its first collection above this size.
const MIN_THRESHOLD: usize = 1 << 20;

/// Identifies a Python type.
///
/// The built-in types count up from 0 without gaps. Types that are created at
/// runtime continue from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeId(pub u32);

impl TypeId {
    /// The type of [`Value::UNSET`], which is not a Python value.
    pub const UNSET: Self = Self(0);
    pub const NONE: Self = Self(1);
    pub const BOOL: Self = Self(2);
    /// Small and big integers. Python has one type for both.
    pub const INT: Self = Self(3);
    pub const STR: Self = Self(4);
    pub const FUNCTION: Self = Self(5);
    pub const BUILT_IN_FUNCTION: Self = Self(6);
}

/// Requests to the interpreter, which another thread can make too.
///
/// The bits carry no other data, so they need no ordering between threads.
#[derive(Debug)]
pub struct Interrupt(AtomicU32);

impl Interrupt {
    const STOP: u32 = 1;
    const COLLECT: u32 = 2;

    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    /// Checks all requests with one read.
    #[inline]
    pub fn is_any_requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) != 0
    }

    pub fn request_stop(&self) {
        self.0.fetch_or(Self::STOP, Ordering::Relaxed);
    }

    pub fn is_stop_requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) & Self::STOP != 0
    }

    pub fn clear_stop(&self) {
        self.0.fetch_and(!Self::STOP, Ordering::Relaxed);
    }

    pub fn request_collection(&self) {
        self.0.fetch_or(Self::COLLECT, Ordering::Relaxed);
    }

    pub fn is_collection_requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) & Self::COLLECT != 0
    }

    pub fn clear_collection(&self) {
        self.0.fetch_and(!Self::COLLECT, Ordering::Relaxed);
    }
}

/// A Rust type whose values can live on the heap.
///
/// Objects are `Send` because the heap can move to another thread.
///
/// # Safety
///
/// [`HeapType::trace`] must visit every [`Value`] that the object holds. The
/// collector frees objects that it does not learn about, even if they are still
/// in use.
pub unsafe trait HeapType: Send + 'static {
    /// The Python type of an object from [`Heap::alloc`].
    ///
    /// Several Rust types can share it, as small and big integers do.
    const TYPE: TypeId;

    /// Calls `visit` with every value in this object.
    fn trace(&self, visit: &mut dyn FnMut(Value));

    /// The memory this object owns outside its own fields, in bytes.
    fn owned_bytes(&self) -> usize {
        0
    }
}

// SAFETY: A string holds no values.
unsafe impl HeapType for String {
    const TYPE: TypeId = TypeId::STR;

    fn trace(&self, _visit: &mut dyn FnMut(Value)) {}

    fn owned_bytes(&self) -> usize {
        self.capacity()
    }
}

// SAFETY: An integer holds no values.
unsafe impl HeapType for BigInt {
    const TYPE: TypeId = TypeId::INT;

    fn trace(&self, _visit: &mut dyn FnMut(Value)) {}

    fn owned_bytes(&self) -> usize {
        usize::try_from(self.bits().div_ceil(8)).unwrap_or(usize::MAX)
    }
}

/// The start of every object, whatever its Rust type is.
struct Header {
    /// The next object in the heap's list, or null.
    next: *mut Self,
    rust_type: &'static RustType,
    type_id: TypeId,
    /// The last collection that reached this object.
    marked_in: u32,
}

// `Value` tells pointers and constants apart by this.
const _: () = assert!(align_of::<Header>() >= MIN_ALIGNMENT);

// The fixed layout puts the header first, so a pointer to one is a pointer to both.
#[repr(C)]
struct Object<T> {
    header: Header,
    data: T,
}

/// What the collector needs to know about the Rust type of an object.
struct RustType {
    id: any::TypeId,
    /// Calls [`HeapType::trace`] and returns the size of the object in bytes.
    ///
    /// The pointer must belong to a live object of this type.
    trace: unsafe fn(*mut Header, &mut dyn FnMut(Value)) -> usize,
    /// Drops the object and frees its memory.
    ///
    /// The pointer must belong to a live object of this type. Nothing may use
    /// the object afterwards.
    free: unsafe fn(*mut Header),
}

impl RustType {
    #[inline]
    fn is<T: HeapType>(&'static self) -> bool {
        // The first comparison is only a shortcut. Equal addresses mean equal
        // contents, but the compiler may store one description several times.
        ptr::eq(self, Object::<T>::RUST_TYPE) || self.id == any::TypeId::of::<T>()
    }
}

impl<T: HeapType> Object<T> {
    const RUST_TYPE: &'static RustType = &RustType {
        id: any::TypeId::of::<T>(),
        trace: Self::trace,
        free: Self::free,
    };

    fn bytes(data: &T) -> usize {
        size_of::<Self>().saturating_add(data.owned_bytes())
    }

    unsafe fn trace(object: *mut Header, visit: &mut dyn FnMut(Value)) -> usize {
        // SAFETY: The caller passes a live object of this type. The reference
        // covers only `data`, so `visit` can still mark the header.
        let data = unsafe { &(*object.cast::<Self>()).data };
        data.trace(visit);
        Self::bytes(data)
    }

    unsafe fn free(object: *mut Header) {
        // SAFETY: The caller passes a live object of this type that nothing uses
        // afterwards. `Heap::alloc_with_type` created it as a box.
        drop(unsafe { Box::from_raw(object.cast::<Self>()) });
    }
}

/// Owns every object of one engine.
pub struct Heap {
    /// The newest object, or null.
    first: *mut Header,
    live_objects: usize,
    /// The size of all objects. An object that grows is counted again at the
    /// next collection.
    bytes: usize,
    /// Above this size, the heap requests a collection.
    threshold: usize,
    /// The number of the last collection. An object is marked if it has this
    /// number, so old marks need no clearing, even after a panic.
    collection: u32,
    interrupt: Arc<Interrupt>,
}

// SAFETY: The heap owns its objects, and `HeapType` requires them to be `Send`.
// The heap is not `Sync`, so only one thread can reach them at a time.
unsafe impl Send for Heap {}

impl Heap {
    pub const fn new(interrupt: Arc<Interrupt>) -> Self {
        Self {
            first: ptr::null_mut(),
            live_objects: 0,
            bytes: 0,
            threshold: MIN_THRESHOLD,
            collection: 0,
            interrupt,
        }
    }

    /// Moves `object` to the heap.
    ///
    /// This never collects. It requests a collection when the heap has grown
    /// past its threshold.
    #[inline]
    pub fn alloc<T: HeapType>(&mut self, object: T) -> Value {
        self.alloc_with_type(object, T::TYPE)
    }

    /// Like [`Heap::alloc`], for a Python type that is only known at runtime.
    pub fn alloc_with_type<T: HeapType>(&mut self, object: T, type_id: TypeId) -> Value {
        let bytes = Object::bytes(&object);
        let object = Box::into_raw(Box::new(Object {
            header: Header {
                next: self.first,
                rust_type: Object::<T>::RUST_TYPE,
                type_id,
                marked_in: self.collection,
            },
            data: object,
        }));
        // SAFETY: The object is complete, and the pointer may access all of it. It
        // joins the list below, before anything can use the value.
        let Some(value) = (unsafe { Value::from_heap_pointer(object.cast()) }) else {
            // The address needs more than 48 bits. Current systems return one
            // only on request, so treat it like memory that cannot be used.
            handle_alloc_error(Layout::new::<Object<T>>());
        };
        self.first = object.cast();
        self.live_objects += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > self.threshold {
            self.interrupt.request_collection();
        }
        value
    }

    /// Returns the object if `value` is on the heap and has the Rust type `T`.
    #[inline]
    #[allow(
        clippy::unused_self,
        reason = "the borrow prevents a collection and proves that the heap still exists"
    )]
    pub fn get<T: HeapType>(&self, value: Value) -> Option<&T> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        let rust_type = unsafe { (*object).rust_type };
        if !rust_type.is::<T>() {
            return None;
        }
        // SAFETY: The object is live by rule 2, and its Rust type is `T`. By
        // rule 4 it stays alive while the result borrows the heap.
        Some(unsafe { &(*object.cast::<Object<T>>()).data })
    }

    /// The Python type of any value.
    #[inline]
    #[allow(
        clippy::unused_self,
        reason = "the borrow prevents a collection and proves that the heap still exists"
    )]
    pub fn type_of(&self, value: Value) -> TypeId {
        if value.as_small_int().is_some() {
            return TypeId::INT;
        }
        if let Some(object) = value.as_heap_pointer() {
            // SAFETY: The object is live by rule 2.
            return unsafe { (*object.cast::<Header>()).type_id };
        }
        match value {
            Value::NONE => TypeId::NONE,
            Value::FALSE | Value::TRUE => TypeId::BOOL,
            _ => TypeId::UNSET,
        }
    }

    /// Frees every object that `roots` do not reach, and clears the request for
    /// a collection.
    ///
    /// # Safety
    ///
    /// - Every heap value in `roots` must come from this heap, and no earlier
    ///   collection may have freed its object.
    /// - Every heap value that is used after this call must be reachable from
    ///   `roots`: it is a root itself, or an object that is reachable holds it.
    pub unsafe fn collect(&mut self, roots: impl Iterator<Item = Value>) {
        self.interrupt.clear_collection();
        self.collection = self.collection.wrapping_add(1);
        self.bytes = self.mark(roots);
        self.threshold = self.bytes.saturating_mul(2).max(MIN_THRESHOLD);
        self.free_unmarked();
    }

    /// Marks every object that `roots` reach and returns their size in bytes.
    fn mark(&self, roots: impl Iterator<Item = Value>) -> usize {
        // Objects that are marked, but whose own values are not. A list instead
        // of recursion keeps long chains from overflowing the Rust stack.
        let mut pending: Vec<*mut Header> = Vec::new();
        let collection = self.collection;
        let mut bytes: usize = 0;
        for root in roots {
            mark_value(root, collection, &mut pending);
            while let Some(object) = pending.pop() {
                let mut visit = |value| mark_value(value, collection, &mut pending);
                // SAFETY: Pending objects are live by rule 2, because marking
                // frees nothing. The function comes from the object itself, so
                // it has the right type.
                let size = unsafe { ((*object).rust_type.trace)(object, &mut visit) };
                bytes = bytes.saturating_add(size);
            }
        }
        bytes
    }

    fn free_unmarked(&mut self) {
        // The place that holds the pointer to the current object.
        let mut link = &raw mut self.first;
        loop {
            // SAFETY: `link` is `self.first` or the `next` field of an object
            // that stays in the list, so it is valid.
            let object = unsafe { *link };
            if object.is_null() {
                break;
            }
            // SAFETY: The object is in the list, so it is live by rule 1.
            if unsafe { (*object).marked_in } == self.collection {
                // SAFETY: As above. This only computes an address.
                link = unsafe { &raw mut (*object).next };
                continue;
            }
            // SAFETY: `link` and the object are valid as above. This removes the
            // object from the list first, which keeps rule 1 if its drop panics.
            unsafe { *link = (*object).next };
            self.live_objects -= 1;
            // SAFETY: The object is live and no longer in the list. No root
            // reaches it, so by the contract of `collect` nothing uses it again.
            // The function comes from the object itself, so it has the right type.
            unsafe { ((*object).rust_type.free)(object) };
        }
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "tests watch the collector"))]
    pub const fn live_objects(&self) -> usize {
        self.live_objects
    }
}

/// Marks the object behind `value` and adds it to `pending`, unless it is
/// marked already or `value` is not on the heap.
fn mark_value(value: Value, collection: u32, pending: &mut Vec<*mut Header>) {
    let Some(object) = value.as_heap_pointer() else {
        return;
    };
    let object = object.cast::<Header>();
    // SAFETY: The object is live by rule 2. A reference to its data can exist
    // here, but none to its header.
    let marked_in = unsafe { &mut (*object).marked_in };
    if *marked_in != collection {
        *marked_in = collection;
        pending.push(object);
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        while !self.first.is_null() {
            let object = self.first;
            // SAFETY: The object is live by rule 1. It leaves the list here.
            self.first = unsafe { (*object).next };
            // SAFETY: The object is live and no longer in the list. Its values
            // end with the heap, so nothing uses it again. The function comes
            // from the object itself, so it has the right type.
            unsafe { ((*object).rust_type.free)(object) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::iter;
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::atomic::AtomicUsize;
    use std::thread;

    use super::*;

    /// Refers to one other object, and counts how often a node is dropped.
    struct Node {
        next: Cell<Value>,
        drops: Arc<AtomicUsize>,
    }

    impl Node {
        fn new(next: Value, drops: &Arc<AtomicUsize>) -> Self {
            Self {
                next: Cell::new(next),
                drops: Arc::clone(drops),
            }
        }
    }

    impl Drop for Node {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::Relaxed);
        }
    }

    // SAFETY: `next` is the only value in a node.
    unsafe impl HeapType for Node {
        const TYPE: TypeId = TypeId(100);

        fn trace(&self, visit: &mut dyn FnMut(Value)) {
            visit(self.next.get());
        }
    }

    /// Has the same Python type as `Node`, but is another Rust type.
    struct Block([u8; 4096]);

    // SAFETY: This type holds no values.
    unsafe impl HeapType for Block {
        const TYPE: TypeId = Node::TYPE;

        fn trace(&self, _visit: &mut dyn FnMut(Value)) {}
    }

    #[repr(align(64))]
    struct Aligned(u8);

    // SAFETY: This type holds no values.
    unsafe impl HeapType for Aligned {
        const TYPE: TypeId = TypeId(101);

        fn trace(&self, _visit: &mut dyn FnMut(Value)) {}
    }

    fn new_heap() -> (Heap, Arc<Interrupt>) {
        let interrupt = Arc::new(Interrupt::new());
        (Heap::new(Arc::clone(&interrupt)), interrupt)
    }

    fn collect(heap: &mut Heap, roots: impl Iterator<Item = Value>) {
        // SAFETY: Each test below only uses values that its roots reach. Miri
        // reports a test that breaks this.
        unsafe { heap.collect(roots) };
    }

    #[test]
    fn objects_can_be_read() {
        let (mut heap, _) = new_heap();
        let text = heap.alloc("größe".to_owned());
        let int = heap.alloc(BigInt::from(u128::MAX));
        let aligned = heap.alloc(Aligned(7));
        assert_eq!(heap.get::<String>(text).unwrap(), "größe");
        assert_eq!(heap.get::<BigInt>(int).unwrap(), &BigInt::from(u128::MAX));
        assert_eq!(heap.get::<Aligned>(aligned).unwrap().0, 7);
        assert!(text.is_heap() && int.is_heap() && aligned.is_heap());
        assert_eq!(text.as_small_int(), None);
    }

    #[test]
    fn wrong_type_gives_none() {
        let (mut heap, _) = new_heap();
        let text = heap.alloc("1".to_owned());
        assert!(heap.get::<BigInt>(text).is_none());
        for value in [
            Value::small_int(1).unwrap(),
            Value::small_int(-1).unwrap(),
            Value::NONE,
            Value::FALSE,
            Value::TRUE,
            Value::UNSET,
        ] {
            assert!(heap.get::<BigInt>(value).is_none());
            assert!(heap.get::<String>(value).is_none());
        }
    }

    #[test]
    fn a_shared_python_type_does_not_confuse_rust_types() {
        let (mut heap, _) = new_heap();
        let block = heap.alloc(Block([1; 4096]));
        assert_eq!(heap.type_of(block), Node::TYPE);
        assert!(heap.get::<Node>(block).is_none());
        assert_eq!(heap.get::<Block>(block).unwrap().0[4095], 1);
    }

    #[test]
    fn type_of_unset_is_safe() {
        let (heap, _) = new_heap();
        assert_eq!(heap.type_of(Value::UNSET), TypeId::UNSET);
    }

    #[test]
    fn every_value_has_a_type() {
        let (mut heap, _) = new_heap();
        assert_eq!(heap.type_of(Value::NONE), TypeId::NONE);
        assert_eq!(heap.type_of(Value::FALSE), TypeId::BOOL);
        assert_eq!(heap.type_of(Value::TRUE), TypeId::BOOL);
        assert_eq!(heap.type_of(Value::small_int(-5).unwrap()), TypeId::INT);
        let big = heap.alloc(BigInt::from(u128::MAX));
        assert_eq!(heap.type_of(big), TypeId::INT);
        let text = heap.alloc(String::new());
        assert_eq!(heap.type_of(text), TypeId::STR);
    }

    #[test]
    fn objects_can_have_a_type_chosen_at_runtime() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        for id in [200, 201] {
            let object = heap.alloc_with_type(Node::new(Value::NONE, &drops), TypeId(id));
            assert_eq!(heap.type_of(object), TypeId(id));
            assert!(heap.get::<Node>(object).is_some());
        }
    }

    #[test]
    fn collect_keeps_roots_and_frees_the_rest() {
        let (mut heap, _) = new_heap();
        let strings: Vec<Value> = (0..100)
            .map(|number: i32| heap.alloc(number.to_string()))
            .collect();
        assert_eq!(heap.live_objects(), 100);
        let root = strings[57];
        // The same root twice, and roots that are not on the heap.
        let roots = [root, Value::UNSET, Value::small_int(3).unwrap(), root];
        collect(&mut heap, roots.into_iter());
        assert_eq!(heap.live_objects(), 1);
        assert_eq!(heap.get::<String>(root).unwrap(), "57");
        // The heap still works, also for the object that survived.
        let other = heap.alloc("new".to_owned());
        collect(&mut heap, [other, root].into_iter());
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(heap.get::<String>(root).unwrap(), "57");
        assert_eq!(heap.get::<String>(other).unwrap(), "new");
        collect(&mut heap, iter::empty());
        assert_eq!(heap.live_objects(), 0);
    }

    #[test]
    fn collect_follows_references_and_cycles() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let first = heap.alloc(Node::new(Value::NONE, &drops));
        let second = heap.alloc(Node::new(first, &drops));
        heap.get::<Node>(first).unwrap().next.set(second);
        let itself = heap.alloc(Node::new(Value::NONE, &drops));
        heap.get::<Node>(itself).unwrap().next.set(itself);

        for root in [first, second] {
            collect(&mut heap, [root, itself].into_iter());
            assert_eq!(heap.live_objects(), 3);
            assert_eq!(heap.get::<Node>(first).unwrap().next.get(), second);
            assert_eq!(heap.get::<Node>(second).unwrap().next.get(), first);
        }
        assert_eq!(drops.load(Ordering::Relaxed), 0);

        collect(&mut heap, iter::empty());
        assert_eq!(heap.live_objects(), 0);
        assert_eq!(drops.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn long_chains_do_not_use_rust_recursion() {
        const LENGTH: usize = if cfg!(miri) { 2_000 } else { 200_000 };

        fn build_chain(heap: &mut Heap, drops: &Arc<AtomicUsize>) -> Value {
            (0..LENGTH).fold(Value::NONE, |next, _| heap.alloc(Node::new(next, drops)))
        }

        thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let (mut heap, _) = new_heap();
                let drops = Arc::default();
                let last = build_chain(&mut heap, &drops);
                collect(&mut heap, iter::once(last));
                assert_eq!(heap.live_objects(), LENGTH);
                collect(&mut heap, iter::empty());
                assert_eq!(heap.live_objects(), 0);
                assert_eq!(drops.load(Ordering::Relaxed), LENGTH);
                // Dropping the heap must not recurse either.
                build_chain(&mut heap, &drops);
                drop(heap);
                assert_eq!(drops.load(Ordering::Relaxed), 2 * LENGTH);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn passing_the_threshold_requests_a_collection() {
        let (mut heap, interrupt) = new_heap();
        for _ in 0..MIN_THRESHOLD / size_of::<Object<Block>>() {
            heap.alloc(Block([0; 4096]));
            assert!(!interrupt.is_collection_requested());
        }
        heap.alloc(Block([0; 4096]));
        assert!(interrupt.is_collection_requested());
        assert!(!interrupt.is_stop_requested());

        collect(&mut heap, iter::empty());
        assert!(!interrupt.is_collection_requested());
        heap.alloc(Block([0; 4096]));
        assert!(!interrupt.is_collection_requested());
    }

    #[test]
    fn owned_memory_counts_toward_the_threshold() {
        let (mut heap, interrupt) = new_heap();
        heap.alloc(String::with_capacity(MIN_THRESHOLD));
        assert!(interrupt.is_collection_requested());

        collect(&mut heap, iter::empty());
        assert!(!interrupt.is_collection_requested());
        let bits = MIN_THRESHOLD * 8;
        heap.alloc(BigInt::from(1) << bits);
        assert!(interrupt.is_collection_requested());
    }

    #[test]
    fn threshold_is_twice_the_live_size() {
        let (mut heap, interrupt) = new_heap();
        let kept = heap.alloc(String::with_capacity(3 * MIN_THRESHOLD));
        collect(&mut heap, iter::once(kept));
        assert!(!interrupt.is_collection_requested());
        // Together with `kept`, this stays just below the threshold.
        let headers = 2 * size_of::<Object<String>>();
        heap.alloc(String::with_capacity(3 * MIN_THRESHOLD - headers));
        assert!(!interrupt.is_collection_requested());
        heap.alloc(String::with_capacity(headers));
        assert!(interrupt.is_collection_requested());
    }

    #[test]
    fn dropping_the_heap_frees_everything() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let first = heap.alloc(Node::new(Value::NONE, &drops));
        let second = heap.alloc(Node::new(first, &drops));
        heap.get::<Node>(first).unwrap().next.set(second);
        heap.alloc("text".to_owned());
        heap.alloc(BigInt::from(u128::MAX));
        drop(heap);
        assert_eq!(drops.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_panic_while_marking_does_not_break_the_next_collection() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let inner = heap.alloc(Node::new(Value::NONE, &drops));
        let outer = heap.alloc(Node::new(inner, &drops));
        // `outer` is already marked when the second root panics.
        let roots = [Some(outer), None].into_iter().map(Option::unwrap);
        let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, roots)));
        assert!(result.is_err());
        assert_eq!(heap.live_objects(), 2);

        collect(&mut heap, iter::once(outer));
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(heap.get::<Node>(inner).unwrap().next.get(), Value::NONE);
    }

    #[test]
    fn a_panic_in_trace_does_not_break_the_next_collection() {
        struct PanicsOnce {
            inner: Value,
            has_panicked: Cell<bool>,
        }

        // SAFETY: `inner` is the only value in this type.
        unsafe impl HeapType for PanicsOnce {
            const TYPE: TypeId = TypeId(103);

            fn trace(&self, visit: &mut dyn FnMut(Value)) {
                assert!(self.has_panicked.replace(true), "expected by this test");
                visit(self.inner);
            }
        }

        let (mut heap, _) = new_heap();
        let inner = heap.alloc("inner".to_owned());
        let outer = heap.alloc(PanicsOnce {
            inner,
            has_panicked: Cell::new(false),
        });
        heap.alloc("garbage".to_owned());
        let result =
            panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(outer))));
        assert!(result.is_err());
        assert_eq!(heap.live_objects(), 3);

        // `outer` was already marked when it panicked. It must be traced again.
        collect(&mut heap, iter::once(outer));
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(heap.get::<String>(inner).unwrap(), "inner");
    }

    #[test]
    fn a_panic_while_freeing_does_not_break_the_next_collection() {
        struct PanicsOnDrop;

        impl Drop for PanicsOnDrop {
            fn drop(&mut self) {
                panic!("expected by this test");
            }
        }

        // SAFETY: This type holds no values.
        unsafe impl HeapType for PanicsOnDrop {
            const TYPE: TypeId = TypeId(102);

            fn trace(&self, _visit: &mut dyn FnMut(Value)) {}
        }

        let (mut heap, _) = new_heap();
        let kept = heap.alloc("kept".to_owned());
        heap.alloc("freed later".to_owned());
        heap.alloc(PanicsOnDrop);
        let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(kept))));
        assert!(result.is_err());
        assert_eq!(heap.live_objects(), 2);

        collect(&mut heap, iter::once(kept));
        assert_eq!(heap.live_objects(), 1);
        assert_eq!(heap.get::<String>(kept).unwrap(), "kept");
    }

    #[test]
    fn heap_moves_between_threads() {
        let (mut heap, _) = new_heap();
        let text = heap.alloc("text".to_owned());
        let heap = thread::spawn(move || {
            collect(&mut heap, iter::once(text));
            assert_eq!(heap.get::<String>(text).unwrap(), "text");
            heap
        })
        .join()
        .unwrap();
        assert_eq!(heap.live_objects(), 1);
    }

    #[test]
    fn interrupt_bits_are_independent() {
        let interrupt = Interrupt::new();
        assert!(!interrupt.is_any_requested());
        interrupt.request_stop();
        assert!(interrupt.is_any_requested());
        assert!(interrupt.is_stop_requested() && !interrupt.is_collection_requested());
        interrupt.request_collection();
        assert!(interrupt.is_stop_requested() && interrupt.is_collection_requested());
        interrupt.clear_stop();
        assert!(!interrupt.is_stop_requested() && interrupt.is_collection_requested());
        interrupt.request_stop();
        interrupt.clear_collection();
        assert!(interrupt.is_stop_requested() && !interrupt.is_collection_requested());
    }
}
