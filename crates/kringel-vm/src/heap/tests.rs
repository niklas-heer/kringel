//! Tests of the collector and of the layout of objects.

use std::iter;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::AtomicUsize;
use std::thread;

use super::*;
use crate::table::Table;
use crate::types::shape::{Shapes, Symbol};

#[test]
fn symbol_allocation_failure_leaves_names_and_class_ids_available_for_retry() {
    use crate::types::{NameTable, NewClass, Special};

    let mut vm = crate::Engine::builder().build().0;
    let mro = vm.type_object(TypeId::STR).mro.to_vec();
    let subclass = || NewClass {
        name: "S".into(),
        bases: vec![TypeId::STR],
        mro: mro.clone(),
        metaclass: TypeId::TYPE,
        attributes: NameTable::new(),
    };
    let next = vm.types.next_id().unwrap();
    vm.heap.fails_to_allocate.set(true);
    let error = vm.add_class(subclass()).unwrap_err();
    assert_eq!(error.native().0, ErrorKind::MemoryError);
    assert_eq!(vm.types.next_id(), Ok(next));
    assert!(!vm.type_object(TypeId::STR).subclasses.contains(&next));
    vm.heap.fails_to_allocate.set(false);
    assert_eq!(vm.add_class(subclass()), Ok(next));

    vm.ensure_mro_filled(TypeId::TYPE).unwrap();
    let target = vm.type_value(next);
    let name = vm.alloc_str_as("computed_name", next).unwrap();
    let plain = vm.heap.alloc_str("exact_name").unwrap();
    let special = Special::Len.symbol();
    let count = vm.symbol_count();
    vm.heap.fails_to_allocate.set(true);
    for error in [
        vm.intern("new_name").unwrap_err(),
        vm.set_attr_value(target, name, Value::TRUE).unwrap_err(),
        vm.symbol_value(special).unwrap_err(),
    ] {
        assert_eq!(error.native().0, ErrorKind::MemoryError);
    }
    assert!(vm.intern_value(Value::NONE).is_err());
    assert_eq!(vm.symbol_count(), count);
    assert_eq!(vm.find_symbol("computed_name"), None);
    assert_eq!(vm.find_symbol("new_name"), None);
    // Exact strings and subsequent lookups need no new heap string.
    let exact = vm.intern_value(plain).unwrap();
    assert_eq!(vm.intern("exact_name"), Ok(exact));
    assert_eq!(vm.symbol_value(exact), Ok(plain));

    vm.heap.fails_to_allocate.set(false);
    vm.set_attr_value(target, name, Value::TRUE).unwrap();
    let copied = vm.intern_value(name).unwrap();
    assert_eq!(vm.get_attr(target, copied), Ok(Value::TRUE));
    let len = vm.symbol_value(special).unwrap();
    vm.collect();
    assert_eq!(vm.intern("computed_name"), Ok(copied));
    assert_eq!(vm.type_of(vm.symbol_value(copied).unwrap()), TypeId::STR);
    assert_eq!(vm.heap.str(len).unwrap().as_str(), "__len__");
    assert_eq!(vm.symbol_value(special), Ok(len));
}

/// Refers to one other object, counts how often an object is dropped, and can panic.
pub struct Probe {
    next: Value,
    drops: Arc<AtomicUsize>,
    fault: Fault,
}

enum Fault {
    None,
    /// The first call of `trace` panics. The flag says whether that has happened.
    FirstTrace(Cell<bool>),
    Drop,
}

impl Probe {
    fn new(next: Value, drops: &Arc<AtomicUsize>) -> Self {
        Self::with_fault(next, drops, Fault::None)
    }

    fn with_fault(next: Value, drops: &Arc<AtomicUsize>, fault: Fault) -> Self {
        Self {
            next,
            drops: Arc::clone(drops),
            fault,
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::Relaxed);
        assert!(!matches!(self.fault, Fault::Drop), "expected by a test");
    }
}

// SAFETY: `next` is the only value in a probe. After a panic, a collection frees nothing.
unsafe impl Trace for Probe {
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        if let Fault::FirstTrace(has_panicked) = &self.fault {
            assert!(has_panicked.replace(true), "expected by a test");
        }
        visit(self.next);
    }

    fn owned_bytes(&self) -> usize {
        0
    }
}

impl HeapType for Probe {
    const TYPE: TypeId = TypeId(200);
}

/// The type and the root shape of a class.
const CLASS: (TypeId, ShapeId) = (TypeId(300), ShapeId(400));

pub fn new_heap() -> (Heap, Arc<Interrupt>) {
    let interrupt = Arc::new(Interrupt::new());
    (Heap::new(Arc::clone(&interrupt)), interrupt)
}

pub fn collect(heap: &mut Heap, roots: impl Iterator<Item = Value>) {
    // SAFETY: Each test only uses values that its roots reach. Miri reports a test
    // that breaks this.
    unsafe { heap.collect(roots) };
}

/// Adds up the size of every object in both heap lists.
fn measured_bytes(heap: &Heap) -> usize {
    let mut bytes = 0;
    for head in [heap.plain_first.get(), heap.tracked_first.get()] {
        let mut object = head;
        while !object.is_null() {
            // SAFETY: The object is live by rule 1, and no reference to it exists.
            unsafe {
                bytes += size_of_object(object);
                object = (*object).next;
            }
        }
    }
    bytes
}

fn text(heap: &Heap, value: Value) -> &str {
    heap.str(value).unwrap().as_str()
}

fn list(heap: &Heap, items: Vec<Value>) -> Value {
    heap.alloc(List {
        items,
        is_sorting: false,
    })
}

fn buffer(bytes: usize) -> Bytes {
    Bytes {
        data: vec![0; bytes].into_boxed_slice(),
    }
}

#[test]
fn objects_have_their_planned_size() {
    assert_eq!(size_of::<Header>(), 16);
    assert_eq!(size_of::<Attributes>(), 48);
    assert_eq!(size_of::<ObjectWithAttributes<Instance>>(), 64);
    let sizes = [
        (Kind::BigInt, 48),
        (Kind::Float, 24),
        (Kind::Bytes, 32),
        (Kind::List, 48),
        (Kind::Range, 48),
        (Kind::Slice, 40),
        (Kind::Dict, 80),
        (Kind::Set, 80),
        (Kind::DictView, 32),
        (Kind::Iterator, 48),
        (Kind::Cell, 24),
        (Kind::Function, 64),
        (Kind::NativeFunction, 32),
        (Kind::BoundMethod, 32),
        (Kind::Type, 24),
        (Kind::Instance, 16),
        (Kind::Property, 56),
        (Kind::ClassMethod, 24),
        (Kind::StaticMethod, 24),
        (Kind::Super, 32),
        (Kind::MappingProxy, 24),
        (Kind::Member, 40),
        (Kind::Exception, 168),
        (Kind::Traceback, 32),
    ];
    for (kind, size) in sizes {
        assert_eq!(fixed_size(kind), size, "{kind:?}");
    }
}

#[test]
fn get_finds_only_its_own_kind() {
    let (mut heap, _) = new_heap();
    let int = heap.alloc(BigInt::from(7));
    let items = list(&heap, vec![int]);
    let string = heap.alloc_str("7").unwrap();
    assert_eq!(heap.get::<BigInt>(int), Some(&BigInt::from(7)));
    assert_eq!(heap.get::<List>(items).unwrap().items, [int]);
    for other in [items, string] {
        assert!(heap.get::<BigInt>(other).is_none());
        assert!(heap.get_mut::<BigInt>(other).is_none());
    }
    for other in [int, string] {
        assert!(heap.get::<List>(other).is_none());
        assert!(heap.get_mut::<List>(other).is_none());
    }
    for other in [int, items] {
        assert!(heap.str(other).is_none());
    }
    // Both hold one `Value`.
    let method = heap.alloc(ClassMethod { function: int });
    assert!(heap.get::<StaticMethod>(method).is_none());
    assert!(heap.get::<CellObject>(method).is_none());
}

const OTHER_VALUES: [(Value, TypeId); 11] = [
    (Value::UNSET, TypeId::UNSET),
    (Value::NONE, TypeId::NONE),
    (Value::FALSE, TypeId::BOOL),
    (Value::TRUE, TypeId::BOOL),
    (Value::ELLIPSIS, TypeId::ELLIPSIS),
    (Value::NOT_IMPLEMENTED, TypeId::NOT_IMPLEMENTED),
    (Value::from_i32(-5), TypeId::INT),
    (Value::from_i32(8), TypeId::INT),
    (Value::float(0.0), TypeId::FLOAT),
    (Value::float(f64::NEG_INFINITY), TypeId::FLOAT),
    (Value::float(f64::NAN), TypeId::FLOAT),
];

#[test]
fn values_outside_the_heap_are_no_objects() {
    let (mut heap, _) = new_heap();
    for (value, type_id) in OTHER_VALUES {
        assert_eq!(heap.type_of(value), type_id);
        assert_eq!(heap.shape(value), ShapeId(u32::from(type_id.0)));
        assert!(heap.str(value).is_none());
        assert!(heap.get::<BigInt>(value).is_none());
        assert!(heap.get_mut::<Float>(value).is_none());
        assert!(heap.attributes(value).is_none());
        assert!(heap.attributes_mut(value).is_none());
    }
}

#[test]
fn get_mut_changes_the_object() {
    let (mut heap, _) = new_heap();
    let items = list(&heap, vec![]);
    for number in 0..100 {
        let list = heap.get_mut::<List>(items).unwrap();
        list.items.push(Value::from_i32(number));
    }
    assert_eq!(heap.get::<List>(items).unwrap().items.len(), 100);
    assert_eq!(
        heap.get::<List>(items).unwrap().items[99],
        Value::from_i32(99)
    );
}

type Create = fn(&Heap, &mut dyn FnMut() -> Value, Option<(TypeId, ShapeId)>) -> Value;

#[allow(
    clippy::too_many_lines,
    reason = "one list of all types is easy to check"
)]
/// Creates one object of every kind and of every state of an iterator. `new` creates
/// the values inside, which are all different.
fn all_objects() -> Vec<(Kind, Create)> {
    fn add<T: HeapType>(heap: &Heap, object: T, class: Option<(TypeId, ShapeId)>) -> Value {
        match class {
            Some((type_id, shape)) => heap.alloc_subclass(object, type_id, shape),
            None => heap.alloc(object),
        }
    }
    macro_rules! objects {
        ($($kind:ident: |$new:ident| $object:expr,)+) => {
            vec![$((Kind::$kind, |heap, $new, class| {
                let _ = &$new;
                add(heap, $object, class)
            })),+]
        };
    }
    macro_rules! iterators {
        ($(|$new:ident| $state:expr,)+) => {
            objects![$(Iterator: |$new| IteratorObject { state: $state },)+]
        };
    }

    let mut objects: Vec<(Kind, Create)> = objects![
        BigInt: |new| BigInt::from(u128::MAX),
        Float: |new| Float { value: 1.5 },
        Bytes: |new| buffer(5),
        List: |new| List { items: vec![new(), new(), new()], is_sorting: false },
        Range: |new| Range { start: new(), stop: new(), step: new(), length: new() },
        Slice: |new| Slice { start: new(), stop: new(), step: new() },
        Dict: |new| {
            // Enough entries for a table with positions, and one gap.
            let mut table = Table::new();
            for hash in 0..12 {
                table.insert_new(hash, new(), new()).unwrap();
            }
            table.insert_new(12, Value::NONE, Value::NONE).unwrap();
            table.insert_new(13, new(), new()).unwrap();
            table.remove(12);
            Dict { table }
        },
        Set: |new| {
            let mut table = Table::new();
            for hash in 0..3 {
                table.insert_new(hash, new(), ()).unwrap();
            }
            Set { table }
        },
        DictView: |new| DictView { dict: new(), part: DictPart::Items },
        Cell: |new| CellObject { value: new() },
        Function: |new| Function {
            code: crate::interpreter::CodeId::for_tests(),
            defaults: new(),
            keyword_defaults: new(),
            closure: Box::new([new(), new()]),
            details: Some(Box::new(FunctionDetails {
                module_name: new(),
                builtins: new(),
                name: new(),
                qualified_name: new(),
                doc: new(),
                annotations: new(),
                attributes: new(),
            })),
        },
        NativeFunction: |new| NativeFunction {
            function: &crate::builtins::BUILT_INS[0],
            kind: NativeKind::Method(TypeId::LIST),
        },
        BoundMethod: |new| BoundMethod { function: new(), receiver: new() },
        Type: |new| Type { id: TypeId::INT },
        Instance: |new| Instance {},
        Property: |new| Property {
            getter: new(),
            setter: new(),
            deleter: new(),
            doc: new(),
            name: new(),
        },
        ClassMethod: |new| ClassMethod { function: new() },
        StaticMethod: |new| StaticMethod { function: new() },
        Super: |new| Super { class: TypeId::INT, object_type: TypeId::BOOL, object: new() },
        MappingProxy: |new| MappingProxy { object: new() },
        Member: |new| MemberDescriptor {
            class: TypeId::INT,
            member: Member::Slot { name: Symbol(0), place: Symbol(1) },
        },
    ];
    objects.push((Kind::Tuple, |heap, new, class| {
        let items = [new(), new()];
        match class {
            Some((type_id, shape)) => heap.alloc_tuple_subclass(&items, type_id, shape).unwrap(),
            None => heap.alloc_tuple(&items).unwrap(),
        }
    }));
    objects.extend::<Vec<(Kind, Create)>>(iterators![
        |new| IteratorState::Done {},
        |new| IteratorState::Range {
            next: 1,
            step: 1,
            remaining: 1
        },
        |new| IteratorState::LongRange {
            next: new(),
            step: new(),
            remaining: new()
        },
        |new| IteratorState::List {
            list: new(),
            index: 0
        },
        |new| IteratorState::ListReversed {
            list: new(),
            index: 0
        },
        |new| IteratorState::Tuple {
            tuple: new(),
            index: 0
        },
        |new| IteratorState::Str {
            text: new(),
            offset: 0
        },
        |new| IteratorState::Bytes {
            bytes: new(),
            index: 0
        },
        |new| IteratorState::Dict {
            dict: new(),
            index: 0,
            size: 0,
            remaining: 0,
            moves: 0,
            part: DictPart::Keys
        },
        |new| IteratorState::DictReversed {
            dict: new(),
            index: 0,
            size: 0,
            remaining: 0,
            moves: 0,
            part: DictPart::Keys
        },
        |new| IteratorState::Set {
            set: new(),
            index: 0,
            size: 0,
            remaining: 0,
            moves: 0
        },
        |new| IteratorState::Sequence {
            object: new(),
            index: 0
        },
        |new| IteratorState::SequenceReversed {
            object: new(),
            index: 0
        },
        |new| IteratorState::Callable {
            function: new(),
            sentinel: new()
        },
        |new| IteratorState::Enumerate {
            iterator: new(),
            count: new()
        },
        |new| IteratorState::Zip {
            iterators: Box::new([new(), new()]),
            is_strict: true
        },
        |new| IteratorState::Map {
            function: new(),
            iterators: Box::new([new(), new()])
        },
        |new| IteratorState::Filter {
            function: new(),
            iterator: new()
        },
    ]);
    objects
}

/// Every field of every object, with and without attributes, keeps its value alive.
#[test]
fn collections_trace_and_count_every_field() {
    for (kind, create) in all_objects() {
        for class in [None, Some(CLASS)] {
            let (mut heap, _) = new_heap();
            let mut inner = Vec::new();
            let object = create(
                &heap,
                &mut || {
                    let value = heap.alloc_str(&inner.len().to_string()).unwrap();
                    inner.push(value);
                    value
                },
                class,
            );
            let header = object.as_heap_pointer().unwrap().cast::<Header>();
            // SAFETY: The object was just created.
            let actual = unsafe { (*header).kind };
            assert_eq!(actual, kind);
            if class.is_some() {
                for index in 0..6 {
                    let value = heap.alloc_str(&inner.len().to_string()).unwrap();
                    inner.push(value);
                    let (shape, attributes) = heap.attributes_mut(object).unwrap();
                    assert!(ptr::from_ref(attributes).is_aligned());
                    let growth = attributes.push(value).unwrap();
                    *shape = ShapeId(401 + index);
                    heap.grew(growth);
                }
            }
            let bytes = heap.bytes();
            assert_eq!(bytes, measured_bytes(&heap), "{kind:?}");

            heap.alloc_str("garbage").unwrap();
            for _ in 0..2 {
                collect(&mut heap, iter::once(object));
                assert_eq!(heap.live_objects(), inner.len() + 1, "{kind:?}");
                assert_eq!(heap.bytes(), bytes, "{kind:?}");
                for (index, &value) in inner.iter().enumerate() {
                    assert_eq!(text(&heap, value), index.to_string());
                }
            }
            collect(&mut heap, iter::empty());
            assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
        }
    }
}

#[test]
fn subclasses_have_the_data_of_their_base_and_attributes() {
    fn check<T: HeapType + PartialEq + std::fmt::Debug>(create: fn() -> T) {
        let (mut heap, _) = new_heap();
        let exact = heap.alloc(create());
        let (type_id, shape) = CLASS;
        let instance = heap.alloc_subclass(create(), type_id, shape);
        assert_eq!(heap.get::<T>(exact), Some(&create()));
        assert_eq!(heap.get::<T>(instance), Some(&create()));
        assert_eq!(heap.get_mut::<T>(instance), Some(&mut create()));

        assert_eq!(heap.type_of(exact), T::TYPE);
        assert_eq!(heap.shape(exact), ShapeId(u32::from(T::TYPE.0)));
        assert!(heap.attributes(exact).is_none());
        assert!(heap.attributes_mut(exact).is_none());

        assert_eq!(heap.type_of(instance), type_id);
        assert_eq!(heap.shape(instance), shape);
        let (header_shape, attributes) = heap.attributes_mut(instance).unwrap();
        for number in 0..4 {
            assert_eq!(attributes.push(Value::from_i32(number)), Ok(0));
            *header_shape = ShapeId(401);
        }
        *header_shape = ShapeId(500);
        assert_eq!(heap.get::<T>(instance), Some(&create()));
        assert_eq!(heap.shape(instance), ShapeId(500));
        assert_eq!(
            heap.attributes(instance).unwrap().slot(3),
            Value::from_i32(3)
        );
    }

    check(|| BigInt::from(5));
    check(|| Float { value: -0.5 });
    check(|| buffer(3));
    check(|| List {
        items: vec![Value::NONE; 3],
        is_sorting: true,
    });
    check(|| Instance {});
}

#[test]
fn a_type_without_a_shape_of_its_own_is_never_cached() {
    let (heap, _) = new_heap();
    let object = heap.alloc_with_type(Instance {}, TypeId(256));
    assert_eq!(heap.shape(object), ShapeId::IN_TABLE);
    let frozen = heap.alloc_with_type(
        Set {
            table: Table::new(),
        },
        TypeId::FROZEN_SET,
    );
    assert_eq!(heap.shape(frozen), ShapeId(u32::from(TypeId::FROZEN_SET.0)));
    let ended = heap.alloc_iterator(IteratorState::Range {
        next: 0,
        step: 1,
        remaining: 0,
    });
    assert_eq!(heap.type_of(ended), TypeId::RANGE_ITERATOR);
}

#[test]
fn classes_functions_and_super_always_have_in_table_shape() {
    let (heap, _) = new_heap();
    let plain_type = heap.alloc(Type { id: TypeId::INT });
    let meta_type = heap.alloc_subclass(Type { id: TypeId::INT }, CLASS.0, CLASS.1);
    let plain_function = heap.alloc(Function {
        code: crate::interpreter::CodeId::for_tests(),
        defaults: Value::UNSET,
        keyword_defaults: Value::UNSET,
        closure: Box::new([]),
        details: None,
    });
    let plain_super = heap.alloc(Super {
        class: TypeId::INT,
        object_type: TypeId::BOOL,
        object: Value::TRUE,
    });
    let sub_super = heap.alloc_subclass(
        Super {
            class: TypeId::INT,
            object_type: TypeId::BOOL,
            object: Value::TRUE,
        },
        CLASS.0,
        CLASS.1,
    );
    for value in [
        plain_type,
        meta_type,
        plain_function,
        plain_super,
        sub_super,
    ] {
        assert_eq!(heap.shape(value), ShapeId::IN_TABLE);
    }
}

#[test]
fn collect_keeps_roots_and_frees_the_rest() {
    let (mut heap, _) = new_heap();
    let strings: Vec<Value> = (0..100)
        .map(|number: i32| heap.alloc_str(&number.to_string()).unwrap())
        .collect();
    assert_eq!(heap.live_objects(), 100);
    let root = strings[57];
    // The same root twice, and roots that are not on the heap.
    let others = OTHER_VALUES.into_iter().map(|(value, _)| value);
    collect(&mut heap, others.chain([root, root]));
    assert_eq!(heap.live_objects(), 1);
    assert_eq!(text(&heap, root), "57");
    // The heap still works, also for the object that survived.
    let other = heap.alloc_str("new").unwrap();
    collect(&mut heap, [other, root].into_iter());
    assert_eq!(heap.live_objects(), 2);
    assert_eq!(text(&heap, root), "57");
    assert_eq!(text(&heap, other), "new");
    collect(&mut heap, iter::empty());
    assert_eq!(heap.live_objects(), 0);
}

#[test]
fn collect_follows_references_and_cycles() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let first = heap.alloc(Probe::new(Value::NONE, &drops));
    let second = heap.alloc(Probe::new(first, &drops));
    heap.get_mut::<Probe>(first).unwrap().next = second;
    let itself = heap.alloc(Probe::new(Value::NONE, &drops));
    heap.get_mut::<Probe>(itself).unwrap().next = itself;

    for root in [first, second] {
        collect(&mut heap, [root, itself].into_iter());
        assert_eq!(heap.live_objects(), 3);
        assert_eq!(heap.get::<Probe>(first).unwrap().next, second);
        assert_eq!(heap.get::<Probe>(second).unwrap().next, first);
    }
    assert_eq!(drops.load(Ordering::Relaxed), 0);

    collect(&mut heap, iter::empty());
    assert_eq!(heap.live_objects(), 0);
    assert_eq!(drops.load(Ordering::Relaxed), 3);
}

/// Runs `test` with a Rust stack that recursion would overflow.
fn with_small_stack(test: fn()) {
    thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

const LONG: usize = if cfg!(miri) { 2_000 } else { 200_000 };

#[test]
fn long_chains_do_not_use_rust_recursion() {
    with_small_stack(|| {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let build = |heap: &Heap| {
            (0..LONG).fold(Value::NONE, |next, _| heap.alloc(Probe::new(next, &drops)))
        };
        let last = build(&heap);
        collect(&mut heap, iter::once(last));
        assert_eq!(heap.live_objects(), LONG);
        collect(&mut heap, iter::empty());
        assert_eq!(heap.live_objects(), 0);
        assert_eq!(drops.load(Ordering::Relaxed), LONG);
        // Dropping the heap must not recurse either.
        build(&heap);
        drop(heap);
        assert_eq!(drops.load(Ordering::Relaxed), 2 * LONG);
    });
}

#[test]
fn nested_lists_and_instances_do_not_use_rust_recursion() {
    with_small_stack(|| {
        let (mut heap, _) = new_heap();
        let mut outer = Value::NONE;
        for depth in 0..LONG {
            outer = if depth % 2 == 0 {
                list(&heap, vec![outer, outer])
            } else {
                let instance = heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1);
                let (shape, attributes) = heap.attributes_mut(instance).unwrap();
                attributes.push(outer).unwrap();
                *shape = ShapeId(401);
                instance
            };
        }
        collect(&mut heap, iter::once(outer));
        assert_eq!(heap.live_objects(), LONG);
        assert_eq!(heap.bytes(), measured_bytes(&heap));
    });
}

/// The mark is one bit that flips on each collection, and new objects get the current bit.
#[test]
fn marks_alternate_across_collections_and_new_objects() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let inner = heap.alloc(Probe::new(Value::NONE, &drops));
    let outer = heap.alloc(Probe::new(inner, &drops));
    for round in 1..=6 {
        let fresh = heap.alloc(Probe::new(outer, &drops));
        // Fresh objects must start with the current mark bit, so the next flip clears them.
        let header = fresh.as_heap_pointer().unwrap().cast::<Header>();
        // SAFETY: The object was just created.
        assert_eq!(unsafe { (*header).flags } & MARK_BIT, heap.mark_bit);
        collect(&mut heap, iter::once(outer));
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(drops.load(Ordering::Relaxed), round);
    }
    assert_eq!(heap.get::<Probe>(outer).unwrap().next, inner);
}

#[test]
fn type_id_raises_memory_error_at_65536() {
    assert_eq!(TypeId::from_index(0), Ok(TypeId(0)));
    assert_eq!(
        TypeId::from_index(usize::from(u16::MAX)),
        Ok(TypeId(u16::MAX))
    );
    let error = TypeId::from_index(usize::from(u16::MAX) + 1).unwrap_err();
    assert_eq!(error.native().0, ErrorKind::MemoryError);
}

#[test]
fn exact_accessors_match_only_exact_built_in_types() {
    let (mut heap, _) = new_heap();
    let exact_list = list(&heap, vec![Value::from_i32(1)]);
    let sub_list = heap.alloc_subclass(
        List {
            items: vec![Value::from_i32(2)],
            is_sorting: false,
        },
        CLASS.0,
        CLASS.1,
    );
    let exact_str = heap.alloc_str("abc").unwrap();
    let sub_str = heap.alloc_str_subclass("def", CLASS.0, CLASS.1).unwrap();
    let exact_set = heap.alloc(Set {
        table: Table::new(),
    });
    let frozen_set = heap.alloc_with_type(
        Set {
            table: Table::new(),
        },
        TypeId::FROZEN_SET,
    );

    assert_eq!(heap.get_exact::<List>(exact_list).unwrap().items.len(), 1);
    assert!(heap.get_exact::<List>(sub_list).is_none());
    assert!(heap.get_exact_mut::<List>(sub_list).is_none());
    assert!(heap.get_exact::<List>(exact_str).is_none());
    assert!(heap.get_exact::<List>(Value::NONE).is_none());
    assert!(heap.get::<List>(sub_list).is_some());

    heap.get_exact_mut::<List>(exact_list)
        .unwrap()
        .items
        .push(Value::from_i32(3));
    assert_eq!(heap.get_exact::<List>(exact_list).unwrap().items.len(), 2);

    assert_eq!(heap.str_exact(exact_str).map(Str::as_str), Some("abc"));
    assert!(heap.str_exact(sub_str).is_none());
    assert!(heap.str_exact(exact_list).is_none());
    assert!(heap.str_exact(Value::from_i32(7)).is_none());
    assert_eq!(heap.str(sub_str).map(Str::as_str), Some("def"));

    // `frozenset` shares `Kind::Set` with `set`, so `get` accepts both while `get_exact`
    // accepts only exact `set`.
    assert!(heap.get::<Set>(frozen_set).is_some());
    assert!(heap.get_exact::<Set>(frozen_set).is_none());
    assert!(heap.get_exact::<Set>(exact_set).is_some());

    // Mismatched built-in type ids are rejected so rule 6 holds.
    assert!(!type_matches_kind(TypeId::LIST, Kind::Instance));
    assert!(!type_matches_kind(TypeId::NONE, Kind::Instance));
    assert_eq!(
        heap.alloc_str_subclass("x", TypeId::LIST, CLASS.1)
            .unwrap_err()
            .native()
            .0,
        ErrorKind::TypeError
    );
    assert_eq!(
        heap.alloc_tuple_subclass(&[], TypeId::LIST, CLASS.1)
            .unwrap_err()
            .native()
            .0,
        ErrorKind::TypeError
    );
}

#[test]
fn mismatched_built_in_type_id_panics_and_leaves_heap_unchanged() {
    let (mut heap, _) = new_heap();
    let kept = heap.alloc_str("kept").unwrap();
    let before = (heap.live_objects(), heap.bytes());

    let bad_allocs: [fn(&Heap); 5] = [
        |h: &Heap| {
            let _ = h.alloc_with_type(Instance {}, TypeId::LIST);
        },
        |h: &Heap| {
            let _ = h.alloc_with_type(
                List {
                    items: vec![Value::NONE],
                    is_sorting: false,
                },
                TypeId::DICT,
            );
        },
        |h: &Heap| {
            let _ = h.alloc_with_type(Instance {}, TypeId::NONE);
        },
        |h: &Heap| {
            let _ = h.alloc_subclass(Instance {}, TypeId::LIST, CLASS.1);
        },
        |h: &Heap| {
            let _ = h.alloc_subclass(
                List {
                    items: vec![Value::NONE],
                    is_sorting: false,
                },
                TypeId::DICT,
                CLASS.1,
            );
        },
    ];
    for bad_alloc in bad_allocs {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bad_alloc(&heap)));
        assert!(result.is_err());
        assert_eq!((heap.live_objects(), heap.bytes()), before);
        assert_eq!(heap.bytes(), measured_bytes(&heap));
    }

    assert_eq!(
        heap.alloc_str_subclass("x", TypeId::LIST, CLASS.1)
            .unwrap_err()
            .native()
            .0,
        ErrorKind::TypeError
    );
    assert_eq!(
        heap.alloc_tuple_subclass(&[], TypeId::LIST, CLASS.1)
            .unwrap_err()
            .native()
            .0,
        ErrorKind::TypeError
    );
    assert_eq!((heap.live_objects(), heap.bytes()), before);
    assert_eq!(heap.bytes(), measured_bytes(&heap));

    collect(&mut heap, iter::once(kept));
    assert_eq!((heap.live_objects(), heap.bytes()), before);
    collect(&mut heap, iter::empty());
    assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
}

#[test]
fn failed_push_cached_slot_leaves_shape_and_bytes_unchanged() {
    let (mut heap, _) = new_heap();
    let mut shapes = Shapes::new();
    let root = shapes.add_root();
    let mut chain = vec![root];
    for index in 0..9 {
        let next = shapes
            .with_name(*chain.last().unwrap(), Symbol(index))
            .unwrap();
        chain.push(next);
    }

    // Failing on the 5th attribute in `push_cached_slot` keeps the old shape and leaves
    // zero uncounted `Overflow` bytes behind.
    let cached = heap.alloc_subclass(Instance {}, CLASS.0, root);
    for slot in 0..4 {
        assert_eq!(
            heap.push_cached_slot(
                cached,
                chain[slot],
                chain[slot + 1],
                Value::from_i32(i32::try_from(slot).unwrap()),
            ),
            Ok(true)
        );
    }
    let snap_4 = heap.bytes();
    assert_eq!(heap.attributes(cached).unwrap().owned_bytes(), 0);
    objects::fail_next_attribute_growth();
    assert_eq!(
        heap.push_cached_slot(cached, chain[4], chain[5], Value::from_i32(4))
            .unwrap_err()
            .native()
            .0,
        ErrorKind::MemoryError
    );
    assert_eq!(heap.shape(cached), chain[4]);
    assert_eq!(heap.attributes(cached).unwrap().owned_bytes(), 0);
    assert_eq!(heap.bytes(), snap_4);
    assert_eq!(heap.bytes(), measured_bytes(&heap));

    // Retrying succeeds and grows overflow storage; failing again at slot 8 keeps s8.
    for slot in 4..8 {
        assert_eq!(
            heap.push_cached_slot(
                cached,
                chain[slot],
                chain[slot + 1],
                Value::from_i32(i32::try_from(slot).unwrap()),
            ),
            Ok(true)
        );
    }
    let snap_8 = heap.bytes();
    objects::fail_next_attribute_growth();
    assert_eq!(
        heap.push_cached_slot(cached, chain[8], chain[9], Value::from_i32(8))
            .unwrap_err()
            .native()
            .0,
        ErrorKind::MemoryError
    );
    assert_eq!(heap.shape(cached), chain[8]);
    assert_eq!(heap.bytes(), snap_8);
    assert_eq!(heap.bytes(), measured_bytes(&heap));
}

#[test]
fn failed_set_attr_and_table_push_leave_state_unchanged() {
    let (mut heap, _) = new_heap();
    let mut shapes = Shapes::new();
    let root = shapes.add_root();

    // `Attributes::set` failing on 5th attribute and on 129th (table move) leaves shape,
    // values, and heap byte accounting untouched.
    let instance = heap.alloc_subclass(Instance {}, CLASS.0, root);
    for number in 0..4 {
        assert_eq!(
            heap.set_attr(
                instance,
                &mut shapes,
                Symbol(number),
                Value::from_i32(i32::try_from(number).unwrap()),
            ),
            Ok(true)
        );
    }
    let before_5 = (heap.shape(instance), heap.bytes());
    objects::fail_next_attribute_growth();
    assert_eq!(
        heap.set_attr(instance, &mut shapes, Symbol(4), Value::from_i32(4))
            .unwrap_err()
            .native()
            .0,
        ErrorKind::MemoryError
    );
    assert_eq!((heap.shape(instance), heap.bytes()), before_5);
    assert_eq!(heap.get_attr(instance, &shapes, Symbol(4)), None);
    assert_eq!(heap.bytes(), measured_bytes(&heap));

    for number in 4..128 {
        assert_eq!(
            heap.set_attr(
                instance,
                &mut shapes,
                Symbol(number),
                Value::from_i32(i32::try_from(number).unwrap()),
            ),
            Ok(true)
        );
    }
    let before_table = (heap.shape(instance), heap.bytes());
    assert_ne!(before_table.0, ShapeId::IN_TABLE);
    assert!(!heap.attributes(instance).unwrap().has_table());
    objects::fail_next_attribute_growth();
    assert_eq!(
        heap.set_attr(instance, &mut shapes, Symbol(128), Value::from_i32(128))
            .unwrap_err()
            .native()
            .0,
        ErrorKind::MemoryError
    );
    assert_eq!((heap.shape(instance), heap.bytes()), before_table);
    assert!(!heap.attributes(instance).unwrap().has_table());
    assert_eq!(heap.get_attr(instance, &shapes, Symbol(128)), None);
    assert_eq!(
        heap.get_attr(instance, &shapes, Symbol(127)),
        Some(Value::from_i32(127))
    );
    assert_eq!(heap.bytes(), measured_bytes(&heap));

    // Retrying transitions atomically to a table with all 129 attributes counted.
    assert_eq!(
        heap.set_attr(instance, &mut shapes, Symbol(128), Value::from_i32(128)),
        Ok(true)
    );
    assert_eq!(heap.shape(instance), ShapeId::IN_TABLE);
    assert!(heap.attributes(instance).unwrap().has_table());
    assert_eq!(heap.bytes(), measured_bytes(&heap));

    // Failing an insertion into an existing table also changes nothing.
    let before_130 = heap.bytes();
    objects::fail_next_attribute_growth();
    assert_eq!(
        heap.set_attr(instance, &mut shapes, Symbol(129), Value::from_i32(129))
            .unwrap_err()
            .native()
            .0,
        ErrorKind::MemoryError
    );
    assert_eq!(heap.get_attr(instance, &shapes, Symbol(129)), None);
    assert_eq!(heap.bytes(), before_130);
    assert_eq!(heap.bytes(), measured_bytes(&heap));
}

#[test]
fn push_rejects_table_backed_attributes_and_handles_shrunk_slots() {
    let (mut heap, _) = new_heap();
    let mut shapes = Shapes::new();
    let root = shapes.add_root();
    let instance = heap.alloc_subclass(Instance {}, CLASS.0, root);
    for number in 0..129 {
        assert_eq!(
            heap.set_attr(
                instance,
                &mut shapes,
                Symbol(number),
                Value::from_i32(i32::try_from(number).unwrap()),
            ),
            Ok(true)
        );
    }
    assert!(heap.attributes(instance).unwrap().has_table());

    // Direct `Attributes::push` on table-backed attributes returns an error without
    // changing anything.
    let (_, attrs) = heap.attributes_mut(instance).unwrap();
    let owned_before = attrs.owned_bytes();
    assert_eq!(
        attrs.push(Value::TRUE).unwrap_err().native().0,
        ErrorKind::RuntimeError
    );
    assert_eq!(attrs.owned_bytes(), owned_before);
    assert_eq!(attrs.slot(0), Value::UNSET);
    assert_eq!(
        heap.get_attr(instance, &shapes, Symbol(128)),
        Some(Value::from_i32(128))
    );

    // Shrinking overflow slots below `INLINE` and pushing again writes inline slots.
    let shrinking = heap.alloc_subclass(Instance {}, CLASS.0, root);
    for number in 0..5 {
        assert_eq!(
            heap.set_attr(
                shrinking,
                &mut shapes,
                Symbol(number),
                Value::from_i32(i32::try_from(number).unwrap()),
            ),
            Ok(true)
        );
    }
    assert_eq!(
        heap.remove_attr(shrinking, &mut shapes, Symbol(4)),
        Ok(Some(Value::from_i32(4)))
    );
    assert_eq!(
        heap.remove_attr(shrinking, &mut shapes, Symbol(3)),
        Ok(Some(Value::from_i32(3)))
    );
    assert_eq!(
        heap.set_attr(shrinking, &mut shapes, Symbol(3), Value::from_i32(33)),
        Ok(true)
    );
    assert_eq!(
        heap.get_attr(shrinking, &shapes, Symbol(3)),
        Some(Value::from_i32(33))
    );
    assert_eq!(heap.bytes(), measured_bytes(&heap));
}

#[test]
fn cached_slot_helpers_work_and_stay_sound_on_bad_inputs() {
    let (mut heap, _) = new_heap();
    let mut shapes = Shapes::new();
    let root = shapes.add_root();
    let s1 = shapes.with_name(root, Symbol(0)).unwrap();
    let s2 = shapes.with_name(s1, Symbol(1)).unwrap();
    let s3 = shapes.with_name(s2, Symbol(2)).unwrap();
    let s4 = shapes.with_name(s3, Symbol(3)).unwrap();
    let s5 = shapes.with_name(s4, Symbol(4)).unwrap();

    // Test both a plain instance and a subclass of a built-in type (`List`).
    for object in [
        heap.alloc_subclass(Instance {}, CLASS.0, root),
        heap.alloc_subclass(
            List {
                items: vec![Value::TRUE],
                is_sorting: false,
            },
            CLASS.0,
            root,
        ),
    ] {
        let transitions = [(root, s1), (s1, s2), (s2, s3), (s3, s4), (s4, s5)];
        for (slot, (old, new)) in transitions.into_iter().enumerate() {
            let val = Value::from_i32(i32::try_from(slot).unwrap());
            assert_eq!(heap.push_cached_slot(object, old, new, val), Ok(true));
            assert_eq!(heap.shape(object), new);
            assert_eq!(heap.get_cached_slot(object, new, slot), Some(val));
            assert_eq!(heap.bytes(), measured_bytes(&heap));
        }

        // Update both inline and overflow slots.
        assert!(heap.set_cached_slot(object, s5, 0, Value::from_i32(100)));
        assert!(heap.set_cached_slot(object, s5, 4, Value::from_i32(400)));
        assert_eq!(
            heap.get_cached_slot(object, s5, 0),
            Some(Value::from_i32(100))
        );
        assert_eq!(
            heap.get_cached_slot(object, s5, 4),
            Some(Value::from_i32(400))
        );

        // Wrong shapes, IN_TABLE, and out-of-range slots must stay safe and report miss.
        assert_eq!(heap.get_cached_slot(object, root, 0), None);
        assert_eq!(heap.get_cached_slot(object, s5, 5), None);
        assert_eq!(heap.get_cached_slot(object, s5, usize::MAX), None);
        assert!(!heap.set_cached_slot(object, root, 0, Value::NONE));
        assert!(!heap.set_cached_slot(object, s5, 5, Value::NONE));
        assert!(!heap.set_cached_slot(object, s5, usize::MAX, Value::NONE));
        assert_eq!(
            heap.push_cached_slot(object, root, s1, Value::NONE),
            Ok(false)
        );
        assert_eq!(
            heap.push_cached_slot(object, s5, ShapeId::IN_TABLE, Value::NONE),
            Ok(false)
        );
    }

    // Built-in shapes and immediates have no attributes and must return miss cleanly.
    let plain_list = list(&heap, vec![Value::NONE]);
    let list_shape = ShapeId(u32::from(TypeId::LIST.0));
    assert_eq!(heap.get_cached_slot(plain_list, list_shape, 0), None);
    assert!(!heap.set_cached_slot(plain_list, list_shape, 0, Value::TRUE));
    assert_eq!(
        heap.push_cached_slot(plain_list, list_shape, s1, Value::TRUE),
        Ok(false)
    );
    assert_eq!(heap.get_cached_slot(Value::NONE, ShapeId(1), 0), None);
    assert!(!heap.set_cached_slot(Value::NONE, ShapeId(1), 0, Value::TRUE));
    assert_eq!(
        heap.push_cached_slot(Value::NONE, ShapeId(1), s1, Value::TRUE),
        Ok(false)
    );

    // A table-backed instance with ShapeId::IN_TABLE must never be updated by cached slots.
    let in_table = heap.alloc_subclass(Instance {}, CLASS.0, ShapeId::IN_TABLE);
    assert_eq!(heap.get_cached_slot(in_table, ShapeId::IN_TABLE, 0), None);
    assert!(!heap.set_cached_slot(in_table, ShapeId::IN_TABLE, 0, Value::TRUE));
    assert_eq!(
        heap.push_cached_slot(in_table, ShapeId::IN_TABLE, s1, Value::TRUE),
        Ok(false)
    );
}

#[test]
fn heap_attr_helpers_update_shape_and_accounting() {
    let (mut heap, _) = new_heap();
    let mut shapes = Shapes::new();
    let root = shapes.add_root();
    let instance = heap.alloc_subclass(Instance {}, CLASS.0, root);
    assert_eq!(heap.shape(instance), root);

    for number in 0..8 {
        assert_eq!(
            heap.set_attr(
                instance,
                &mut shapes,
                Symbol(number),
                Value::from_i32(i32::try_from(number).unwrap())
            ),
            Ok(true)
        );
        assert_eq!(heap.bytes(), measured_bytes(&heap));
    }
    assert_ne!(heap.shape(instance), root);
    assert_eq!(
        heap.get_attr(instance, &shapes, Symbol(5)),
        Some(Value::from_i32(5))
    );
    assert_eq!(
        heap.remove_attr(instance, &mut shapes, Symbol(0)),
        Ok(Some(Value::from_i32(0)))
    );
    assert_eq!(heap.get_attr(instance, &shapes, Symbol(0)), None);
    // Objects without attributes report false / None.
    assert_eq!(
        heap.set_attr(Value::NONE, &mut shapes, Symbol(0), Value::TRUE),
        Ok(false)
    );
    assert_eq!(
        heap.remove_attr(Value::NONE, &mut shapes, Symbol(0)),
        Ok(None)
    );
}

#[test]
fn passing_the_threshold_requests_a_collection() {
    let (mut heap, interrupt) = new_heap();
    let block = 4096;
    for _ in 0..MIN_THRESHOLD / (block + size_of::<Object<Bytes>>()) {
        heap.alloc(buffer(block));
        assert!(!interrupt.is_collection_requested());
    }
    heap.alloc(buffer(block));
    assert!(interrupt.is_collection_requested());
    assert!(!interrupt.is_stop_requested());

    collect(&mut heap, iter::empty());
    assert!(!interrupt.is_collection_requested());
    heap.alloc(buffer(block));
    assert!(!interrupt.is_collection_requested());
}

#[test]
fn grew_requests_collection_once_per_crossed_threshold() {
    let (mut heap, interrupt) = new_heap();
    heap.alloc(buffer(MIN_THRESHOLD));
    assert!(interrupt.is_collection_requested());

    // Simulate `without_collection` clearing the interrupt bit before collecting.
    interrupt.clear_collection();
    heap.alloc(buffer(64));
    heap.alloc_str("more").unwrap();
    heap.grew(1024);
    assert!(!interrupt.is_collection_requested());

    // A collection arms the next crossing again.
    collect(&mut heap, iter::empty());
    assert!(!interrupt.is_collection_requested());
    heap.alloc(buffer(MIN_THRESHOLD));
    assert!(interrupt.is_collection_requested());

    // A panic during marking cleared the interrupt, so further growth asks again.
    let drops = Arc::default();
    let probe = heap.alloc(Probe::with_fault(
        Value::NONE,
        &drops,
        Fault::FirstTrace(Cell::new(false)),
    ));
    let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(probe))));
    assert!(result.is_err());
    assert!(!interrupt.is_collection_requested());
    heap.alloc(buffer(64));
    assert!(interrupt.is_collection_requested());
}

#[test]
fn owned_memory_counts_toward_the_threshold() {
    let create: [fn(&Heap); 3] = [
        |heap| {
            heap.alloc_str(&"x".repeat(MIN_THRESHOLD)).unwrap();
        },
        |heap| {
            heap.alloc(BigInt::from(1) << (MIN_THRESHOLD * 8));
        },
        |heap| {
            list(heap, Vec::with_capacity(MIN_THRESHOLD / size_of::<Value>()));
        },
    ];
    for create in create {
        let (mut heap, interrupt) = new_heap();
        create(&heap);
        assert!(interrupt.is_collection_requested());
        collect(&mut heap, iter::empty());
        assert!(!interrupt.is_collection_requested());
    }
}

/// The other tests compare `owned_bytes` with itself, so they cannot notice that it is
/// too small. These numbers come from the sizes of the parts.
#[test]
fn owned_memory_has_the_expected_size() {
    const SMALL_ENTRIES: usize = 8;
    // A table with nine entries has 32 positions and room for 21 entries.
    const ENTRIES: usize = 21;
    const POSITIONS: usize = 32 * 4;

    fn table<V: Copy>(count: i64, value: V) -> Table<V> {
        let mut table = Table::new();
        for hash in 0..count {
            table.insert_new(hash, Value::NONE, value).unwrap();
        }
        table
    }

    fn assert_owns<T: HeapType>(object: T, expected: usize) {
        let (mut heap, _) = new_heap();
        let value = heap.alloc(object);
        let bytes = size_of::<Object<T>>() + expected;
        assert_eq!(heap.bytes(), bytes);
        collect(&mut heap, iter::once(value));
        assert_eq!(heap.bytes(), bytes);
    }

    // An entry is a hash and a key, and in a dictionary also a value.
    let dict = |count| Dict {
        table: table(count, Value::NONE),
    };
    assert_owns(dict(0), 0);
    assert_owns(dict(5), SMALL_ENTRIES * 24);
    assert_owns(dict(9), ENTRIES * 24 + POSITIONS);
    let set = |count| Set {
        table: table(count, ()),
    };
    assert_owns(set(5), SMALL_ENTRIES * 16);
    assert_owns(set(9), ENTRIES * 16 + POSITIONS);

    assert_owns(buffer(5), 5);
    assert_owns(BigInt::from(u128::MAX), 16);
    let items = Vec::with_capacity(6);
    let is_sorting = false;
    assert_owns(List { items, is_sorting }, 6 * 8);
    let pair = || Box::new([Value::NONE; 2]);
    let iterators = pair();
    let is_strict = false;
    let state = IteratorState::Zip {
        iterators,
        is_strict,
    };
    assert_owns(IteratorObject { state }, 2 * 8);
    let function = Function {
        code: crate::interpreter::CodeId::for_tests(),
        defaults: Value::UNSET,
        keyword_defaults: Value::UNSET,
        closure: pair(),
        details: Some(Box::new(FunctionDetails {
            module_name: Value::UNSET,
            builtins: Value::UNSET,
            name: Value::UNSET,
            qualified_name: Value::UNSET,
            doc: Value::UNSET,
            annotations: Value::UNSET,
            attributes: Value::UNSET,
        })),
    };
    assert_owns(function, 2 * 8 + size_of::<FunctionDetails>());
}

#[test]
fn owned_memory_of_attributes_has_the_expected_size() {
    // `Overflow`, which is as large as a `Vec`.
    const OVERFLOW: usize = 24;

    let (mut heap, _) = new_heap();
    let mut shapes = Shapes::new();
    let instance = heap.alloc_subclass(Instance {}, CLASS.0, shapes.add_root());
    for (count, expected) in [
        (4, 0),
        (5, OVERFLOW + 4 * 8),
        (9, OVERFLOW + 8 * 8),
        // The table moves here. It gets 256 positions and room for 170 entries.
        (
            129,
            OVERFLOW + size_of::<Table<Value>>() + 256 * 4 + 170 * 24,
        ),
    ] {
        for number in 0..count {
            let name = Symbol(number);
            assert_eq!(
                heap.set_attr(instance, &mut shapes, name, Value::NONE),
                Ok(true)
            );
        }
        assert_eq!(
            heap.attributes(instance).unwrap().owned_bytes(),
            expected,
            "{count} attributes"
        );
        collect(&mut heap, iter::once(instance));
        assert_eq!(heap.bytes(), 64 + expected, "{count} attributes");
    }
}

#[test]
fn growth_requests_a_collection() {
    // 39 rounds are enough. If the count is wrong, the list still stays small.
    const MAX_ROUNDS: usize = 50;

    let (mut heap, interrupt) = new_heap();
    let items = list(&heap, vec![]);
    for _ in 0..MAX_ROUNDS {
        if interrupt.is_collection_requested() {
            break;
        }
        assert!(heap.bytes() <= MIN_THRESHOLD);
        let list = heap.get_mut::<List>(items).unwrap();
        let before = list.owned_bytes();
        let more = list.items.len() / 3 + 1;
        list.items.extend(iter::repeat_n(Value::NONE, more));
        let growth = list.owned_bytes() - before;
        heap.grew(growth);
        assert_eq!(heap.bytes(), measured_bytes(&heap));
    }
    assert!(
        interrupt.is_collection_requested(),
        "collection was not requested within {MAX_ROUNDS} rounds"
    );
    let bytes = heap.bytes();
    assert!(bytes > MIN_THRESHOLD);
    collect(&mut heap, iter::once(items));
    assert_eq!(heap.bytes(), bytes);

    // Memory that an object gives back is counted at the next collection.
    let list = heap.get_mut::<List>(items).unwrap();
    list.items = Vec::new();
    collect(&mut heap, iter::once(items));
    assert_eq!(heap.bytes(), 48);
}

#[test]
fn threshold_is_twice_the_live_size() {
    let (mut heap, interrupt) = new_heap();
    let kept = heap.alloc(buffer(3 * MIN_THRESHOLD));
    collect(&mut heap, iter::once(kept));
    assert!(!interrupt.is_collection_requested());
    // Together with `kept`, this just reaches the threshold.
    heap.alloc(buffer(3 * MIN_THRESHOLD));
    assert!(!interrupt.is_collection_requested());
    heap.alloc(buffer(0));
    assert!(interrupt.is_collection_requested());
}

/// Creates, grows, shrinks and frees objects in a random order.
#[test]
fn the_size_never_drifts() {
    let (mut heap, _) = new_heap();
    let mut roots = Vec::new();
    let mut random: u64 = 1;
    for round in 0..if cfg!(miri) { 300 } else { 20_000 } {
        random = random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let choice = usize::try_from(random >> 33).unwrap();
        match choice % 6 {
            0 => roots.push(list(&heap, vec![Value::NONE; choice % 7])),
            1 => roots.push(heap.alloc_str(&"é".repeat(choice % 40)).unwrap()),
            2 => roots.push(heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1)),
            3 if !roots.is_empty() => {
                roots.swap_remove(choice % roots.len());
            }
            _ if !roots.is_empty() => {
                let root = roots[choice % roots.len()];
                let mut growth = 0;
                if let Some(list) = heap.get_mut::<List>(root) {
                    let before = list.owned_bytes();
                    list.items.push(root);
                    growth = list.owned_bytes() - before;
                } else if let Some((shape, attributes)) = heap.attributes_mut(root) {
                    growth = attributes.push(root).unwrap();
                    *shape = ShapeId(401);
                }
                heap.grew(growth);
            }
            _ => {}
        }
        assert!(round % 50 > 0 || heap.bytes() == measured_bytes(&heap));
        if round % 100 == 99 {
            collect(&mut heap, roots.iter().copied());
            assert_eq!(heap.bytes(), measured_bytes(&heap));
            assert_eq!(heap.live_objects(), roots.len());
        }
    }
}

#[test]
fn dropping_the_heap_frees_everything_once() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let first = heap.alloc(Probe::new(Value::NONE, &drops));
    let second = heap.alloc_subclass(Probe::new(first, &drops), CLASS.0, CLASS.1);
    heap.get_mut::<Probe>(first).unwrap().next = second;
    heap.alloc_str("text").unwrap();
    heap.alloc(BigInt::from(u128::MAX));
    drop(heap);
    assert_eq!(drops.load(Ordering::Relaxed), 2);
}

#[test]
fn a_collection_frees_objects_with_attributes_once() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let kept = heap.alloc_subclass(Probe::new(Value::NONE, &drops), CLASS.0, CLASS.1);
    let freed = heap.alloc_subclass(Probe::new(kept, &drops), CLASS.0, CLASS.1);
    for object in [kept, freed] {
        for _ in 0..9 {
            let (shape, attributes) = heap.attributes_mut(object).unwrap();
            let growth = attributes.push(object).unwrap();
            *shape = ShapeId(401);
            heap.grew(growth);
        }
    }
    collect(&mut heap, iter::once(kept));
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    collect(&mut heap, iter::once(kept));
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    drop(heap);
    assert_eq!(drops.load(Ordering::Relaxed), 2);
}

#[test]
fn a_panic_while_marking_does_not_break_the_next_collection() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let inner = heap.alloc(Probe::new(Value::NONE, &drops));
    let outer = heap.alloc(Probe::new(inner, &drops));
    // `outer` is already marked when the second root panics.
    let roots = [Some(outer), None].into_iter().map(Option::unwrap);
    let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, roots)));
    assert!(result.is_err());
    assert_eq!(heap.live_objects(), 2);

    collect(&mut heap, iter::once(outer));
    assert_eq!(heap.live_objects(), 2);
    assert_eq!(heap.get::<Probe>(inner).unwrap().next, Value::NONE);
}

#[test]
fn a_panic_in_trace_does_not_break_the_next_collection() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let inner = heap.alloc_str("inner").unwrap();
    let outer = heap.alloc(Probe::with_fault(
        inner,
        &drops,
        Fault::FirstTrace(Cell::new(false)),
    ));
    heap.alloc_str("garbage").unwrap();
    let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(outer))));
    assert!(result.is_err());
    assert_eq!(heap.live_objects(), 3);

    // `outer` was already marked when it panicked, and an allocation before the next
    // collection gets the same mark bit. Both must be reset before the next flip.
    let fresh = heap.alloc_str("fresh").unwrap();
    collect(&mut heap, [outer, fresh].into_iter());
    assert_eq!(heap.live_objects(), 3);
    assert_eq!(text(&heap, inner), "inner");
    assert_eq!(text(&heap, fresh), "fresh");
}

#[test]
fn a_panic_while_freeing_does_not_break_the_next_collection() {
    let (mut heap, _) = new_heap();
    let drops = Arc::default();
    let kept = heap.alloc_str("kept").unwrap();
    heap.alloc_str("freed later").unwrap();
    heap.alloc(Probe::with_fault(Value::NONE, &drops, Fault::Drop));
    let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(kept))));
    assert!(result.is_err());
    assert_eq!(heap.live_objects(), 2);

    collect(&mut heap, iter::once(kept));
    assert_eq!(heap.live_objects(), 1);
    assert_eq!(text(&heap, kept), "kept");
    assert_eq!(drops.load(Ordering::Relaxed), 1);
}

#[test]
fn heap_moves_between_threads() {
    let (mut heap, _) = new_heap();
    let string = heap.alloc_str("text").unwrap();
    let heap = thread::spawn(move || {
        collect(&mut heap, iter::once(string));
        assert_eq!(text(&heap, string), "text");
        heap
    })
    .join()
    .unwrap();
    assert_eq!(heap.live_objects(), 1);
}

#[test]
fn every_built_in_type_has_a_name() {
    let names = TypeId::BUILT_IN_NAMES;
    assert_eq!(names.len(), TypeId::BUILT_IN_COUNT);
    for (index, name) in names.iter().enumerate() {
        if index == usize::from(TypeId::BUILT_IN_METHOD.0) {
            // Two ids for one type of Python: `len` and `[].append`.
            assert_eq!(*name, names[usize::from(TypeId::BUILT_IN_FUNCTION.0)]);
            continue;
        }
        assert!(!names[..index].contains(name), "{name} repeats");
    }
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

/// Slab-allocated types whose data needs `Drop` (`Probe`, size 40 <= 64) are dropped
/// exactly once on sweep, reuse, and heap drop.
#[test]
fn slab_objects_with_drop_run_drop_exactly_once() {
    assert!(size_of::<Object<Probe>>() <= slab::MAX_SLAB_SIZE);
    let (mut heap, _) = new_heap();
    let drops = Arc::default();

    let kept = heap.alloc(Probe::new(Value::NONE, &drops));
    for _ in 0..40 {
        heap.alloc(Probe::new(kept, &drops));
    }
    assert_eq!(drops.load(Ordering::Relaxed), 0);

    // Sweep frees the 40 unreachable probes once each and recycles their slab slots.
    collect(&mut heap, iter::once(kept));
    assert_eq!(heap.live_objects(), 1);
    assert_eq!(drops.load(Ordering::Relaxed), 40);

    // Reusing recycled slots for new probes drops only the newly swept ones.
    let kept_second = heap.alloc(Probe::new(kept, &drops));
    for _ in 0..40 {
        heap.alloc(Probe::new(kept_second, &drops));
    }
    collect(&mut heap, [kept, kept_second].into_iter());
    assert_eq!(heap.live_objects(), 2);
    assert_eq!(drops.load(Ordering::Relaxed), 80);

    // Dropping the heap drops the remaining 2 live slab probes once each.
    drop(heap);
    assert_eq!(drops.load(Ordering::Relaxed), 82);
}

/// After a peak across all three slab size classes, empty slabs are returned to the
/// global allocator while surviving objects stay intact.
#[test]
fn empty_slabs_are_reclaimed_after_a_peak() {
    let (mut heap, _) = new_heap();
    let kept_32 = heap.alloc(Float { value: 3.5 });
    let kept_48 = heap.alloc_str("kept-48-bytes").unwrap();
    let kept_64 = heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1);
    let (shape, attrs) = heap.attributes_mut(kept_64).unwrap();
    attrs.push(kept_48).unwrap();
    *shape = ShapeId(401);

    // Exceed `MIN_THRESHOLD` in each of the 32-, 48- and 64-byte classes.
    let count_32 = (MIN_THRESHOLD / 32) + 64;
    let count_48 = (MIN_THRESHOLD / 48) + 64;
    let count_64 = (MIN_THRESHOLD / 64) + 64;
    for _ in 0..count_32 {
        heap.alloc(Float { value: 1.0 });
    }
    for _ in 0..count_48 {
        heap.alloc_str("peak-item-48").unwrap();
    }
    for _ in 0..count_64 {
        heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1);
    }
    let peak_slab_bytes = heap.slabs.slab_bytes();
    if slab::USE_SLABS {
        assert!(peak_slab_bytes > 3 * MIN_THRESHOLD);
    } else {
        assert_eq!(peak_slab_bytes, 0);
    }

    collect(&mut heap, [kept_32, kept_48, kept_64].into_iter());
    assert_eq!(heap.live_objects(), 3);
    assert_eq!(heap.get::<Float>(kept_32).unwrap().value, 3.5);
    assert_eq!(text(&heap, kept_48), "kept-48-bytes");
    assert_eq!(heap.attributes(kept_64).unwrap().slot(0), kept_48);
    if slab::USE_SLABS {
        let after_peak = heap.slabs.slab_bytes();
        assert!(
            after_peak < peak_slab_bytes / 4,
            "expected empty slabs reclaimed: peak={peak_slab_bytes}, after={after_peak}"
        );
    }

    // Reallocate into surviving/new slabs to verify free lists and bump cursors are sound.
    let fresh = heap.alloc_str("after-reclaim").unwrap();
    collect(&mut heap, [kept_48, fresh].into_iter());
    assert_eq!(text(&heap, kept_48), "kept-48-bytes");
    assert_eq!(text(&heap, fresh), "after-reclaim");

    // With zero live objects, every slab is freed.
    collect(&mut heap, iter::empty());
    assert_eq!(heap.live_objects(), 0);
    assert_eq!(heap.slabs.slab_bytes(), 0);
}

/// If host output panics inside `without_collection` after `collect_or_wait` cleared
/// the interrupt, `Vm::reset` must restore the collection request so later runs collect.
#[test]
fn output_panic_inside_without_collection_does_not_lose_collection_request() {
    use std::io::{self, Write};

    use kringel_bytecode::{Constant, Function, Instruction, LineEntry, Op, Program};

    use crate::vm::{Options, Vm};

    struct PanickingOutput;

    impl Write for PanickingOutput {
        #[allow(
            clippy::panic_in_result_fn,
            reason = "test simulates a host writer that panics"
        )]
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            panic!("expected output panic");
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut vm = Vm::new(Options {
        output: Box::new(PanickingOutput),
        recursion_limit: 1000,
        collect_always: false,
    });

    // Allocate past `MIN_THRESHOLD` inside `without_collection`, let `maybe_collect`
    // defer the request to `collection_is_due`, then panic in host output.
    let chunk = "a".repeat(4096);
    let alloc_count = (MIN_THRESHOLD / 4096) + 16;
    let panicked = panic::catch_unwind(AssertUnwindSafe(|| {
        vm.without_collection(|vm| {
            for _ in 0..alloc_count {
                vm.heap.alloc_str(&chunk).unwrap();
            }
            vm.maybe_collect();
            let _ = vm.output().write(b"boom");
        });
    }));
    assert!(panicked.is_err());

    // A loop that allocates > 3 * MIN_THRESHOLD bytes of short-lived strings must still
    // trigger collections on the next `Vm::run` instead of growing without bound.
    let iterations = i32::try_from((MIN_THRESHOLD * 3) / 4096).unwrap();
    let program = Program {
        file_name: "alloc_loop.py".to_owned(),
        globals: vec![],
        names: vec![],
        constants: vec![
            Constant::Str("a".repeat(4000)),
            Constant::Str("b".repeat(100)),
        ],
        functions: vec![Function {
            name: "<module>".to_owned(),
            qualified_name: "<module>".to_owned(),
            doc: None,
            kind: kringel_bytecode::FunctionKind::Plain,
            handlers: Vec::new(),
            positional_only: 0,
            positional: 0,
            keyword_only: 0,
            has_rest: false,
            has_keywords: false,
            registers: 6,
            locals: vec![],
            first_free: 0,
            free: vec![],
            sites: vec![],
            instructions: vec![
                Instruction::wide(Op::LoadInt, 0, 0),
                Instruction::wide(Op::LoadInt, 1, iterations),
                Instruction::wide(Op::LoadInt, 2, 1),
                Instruction::wide(Op::LoadConst, 3, 0),
                Instruction::wide(Op::LoadConst, 4, 1),
                // loop:
                Instruction::abc(Op::Lt, 5, 0, 1),
                Instruction::wide(Op::JumpIfFalse, 5, 3),
                Instruction::abc(Op::Add, 5, 3, 4),
                Instruction::abc(Op::Add, 0, 0, 2),
                Instruction::wide(Op::Jump, 0, -5),
                Instruction::abc(Op::Return, 0, 0, 0),
            ],
            lines: vec![LineEntry { start: 0, line: 1 }],
        }],
    }
    .verify()
    .unwrap();

    vm.run(&program).unwrap();
    assert!(
        vm.heap.bytes() <= MIN_THRESHOLD.saturating_mul(2),
        "collection request was lost: heap grew to {} bytes (threshold {})",
        vm.heap.bytes(),
        MIN_THRESHOLD
    );
}

/// If host output panics inside a `list.sort` key function, the list must recover its
/// original items instead of remaining empty for later runs.
#[test]
fn output_panic_inside_list_sort_key_restores_list_items() {
    use std::io::{self, Write};

    use crate::heap::{NativeFunction, NativeKind};
    use crate::native::{NativeSpec, Parameters};
    use crate::types::{dict, list};
    use crate::vm::{Options, Vm};

    struct PanickingOutput;

    impl Write for PanickingOutput {
        #[allow(
            clippy::panic_in_result_fn,
            reason = "test simulates a host writer that panics"
        )]
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            panic!("expected output panic");
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    static KEY: NativeSpec = NativeSpec::new("key", Parameters::positional(&["item"]), |vm, _| {
        let _ = vm.output().write(b"boom");
        Ok(Value::from_i32(0))
    });

    let mut vm = Vm::new(Options {
        output: Box::new(PanickingOutput),
        recursion_limit: 1000,
        collect_always: false,
    });
    let original = [Value::from_i32(3), Value::from_i32(1), Value::from_i32(2)];
    let target = list::new(&vm, original.to_vec());
    let key_fn = vm.heap.alloc(NativeFunction {
        function: &KEY,
        kind: NativeKind::Function,
    });
    let sort_name = vm.intern("sort").unwrap();
    let sort_fn = vm
        .lookup_type(TypeId::LIST, sort_name)
        .unwrap()
        .into_option()
        .unwrap();
    let kwargs = dict::new(&vm);
    let key_name = vm.heap.alloc_str("key").unwrap();
    dict::set_item(&mut vm, kwargs, key_name, key_fn).unwrap();

    let panicked = panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = vm.call_keywords(sort_fn, &[target], kwargs);
    }));
    assert!(panicked.is_err());

    vm.reset();
    assert_eq!(list::items(&vm, target), &original);
    assert!(!vm.heap.get::<List>(target).unwrap().is_sorting);
}

/// Draining surviving objects one slab at a time must amortize free-list walks instead
/// of rescanning the entire free list on every empty slab.
#[test]
fn slow_survivor_drain_bounds_free_list_walks() {
    let (mut heap, _) = new_heap();
    let count: usize = if cfg!(miri) { 2_500 } else { 60_000 };
    let stride: usize = if cfg!(miri) { 40 } else { 300 };
    let mut survivors = Vec::new();
    for index in 0..count {
        let value = heap.alloc_str_small_int(i64::try_from(index + 1_000_000).unwrap());
        let value = value.unwrap();
        if index % stride == 0 {
            survivors.push(value);
        }
    }
    collect(&mut heap, survivors.iter().copied());
    let peak_slab_bytes = heap.slabs.slab_bytes();
    let start_visited = heap.slabs.free_nodes_visited();

    // Pop one survivor per collection with brief churn in between. Without the 25% empty
    // threshold, each emptied slab rescans the whole free list (O(steps * count) visits).
    let steps = if cfg!(miri) {
        survivors.len()
    } else {
        survivors.len().min(120)
    };
    for step in 0..steps {
        survivors.pop();
        for n in 0..32_i64 {
            let _ = heap.alloc_str_small_int(n + i64::try_from(step).unwrap());
        }
        collect(&mut heap, survivors.iter().copied());
    }

    if slab::USE_SLABS {
        let visited = heap.slabs.free_nodes_visited() - start_visited;
        // Each walk reclaims at least 25% of remaining slab bytes, so total visited nodes
        // stay bounded by a small multiple of `count` (geometric sum <= ~4 * count).
        let limit = count.saturating_mul(6);
        assert!(
            visited <= limit,
            "free-list walks grew superlinearly: visited={visited}, limit={limit}, count={count}"
        );
        if peak_slab_bytes > MIN_THRESHOLD && !survivors.is_empty() {
            assert!(visited > 0, "expected partial slab reclamation to run");
            assert!(
                heap.slabs.slab_bytes() < peak_slab_bytes,
                "expected slabs to shrink as survivors drained: peak={peak_slab_bytes}, now={}",
                heap.slabs.slab_bytes()
            );
        }
        if survivors.is_empty() {
            assert_eq!(heap.slabs.slab_bytes(), 0);
        }
    }
    heap.slabs
        .check(heap.plain_first.get(), heap.tracked_first.get());
}

/// Random heap operations checked against a reference model.
///
/// Outside Miri, set `KRINGEL_SEEDS=from..to` and `KRINGEL_STEPS=N` to run longer fuzzing.
mod model {
    use std::collections::{HashMap, HashSet};

    use super::*;

    #[derive(Clone)]
    enum Want {
        Float(f64),
        Text(String, Vec<Value>),
        Tuple(Vec<Value>, Vec<Value>),
        List(Vec<Value>, Vec<Value>),
        Bytes(usize),
        Slice(Value),
        View(Value),
        Zip(Vec<Value>),
        Big(BigInt),
        Instance(Vec<Value>),
        Probe(Value),
        FloatClass(f64, Vec<Value>),
    }

    struct Rng(u64);

    impl Rng {
        const fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        #[allow(
            clippy::as_conversions,
            reason = "random u64 reduced modulo a small positive usize bound"
        )]
        const fn below(&mut self, end: usize) -> usize {
            ((self.next() >> 11) as usize) % end
        }
    }

    struct Model {
        heap: Heap,
        interrupt: Arc<Interrupt>,
        want: HashMap<usize, (Value, Want)>,
        order: Vec<Value>,
        drops: Arc<AtomicUsize>,
        probes: usize,
        faulty: usize,
    }

    // SAFETY: Every `Value` in `Model` belongs to `self.heap` and moves with it.
    unsafe impl Send for Model {}

    fn children(want: &Want) -> Vec<Value> {
        match want {
            Want::Float(_) | Want::Bytes(_) | Want::Big(_) => vec![],
            Want::Text(_, more) | Want::FloatClass(_, more) | Want::Instance(more) => more.clone(),
            Want::Tuple(a, b) | Want::List(a, b) => a.iter().chain(b).copied().collect(),
            Want::Slice(v) | Want::View(v) | Want::Probe(v) => vec![*v],
            Want::Zip(v) => v.clone(),
        }
    }

    impl Model {
        fn new() -> Self {
            let (heap, interrupt) = new_heap();
            Self {
                heap,
                interrupt,
                want: HashMap::new(),
                order: vec![],
                drops: Arc::default(),
                probes: 0,
                faulty: 0,
            }
        }

        fn put(&mut self, value: Value, want: Want) {
            assert!(
                self.want.insert(value.raw_addr(), (value, want)).is_none(),
                "two live objects at one place"
            );
            self.order.push(value);
        }

        fn any(&self, rng: &mut Rng) -> Value {
            if self.order.is_empty() || rng.below(5) == 0 {
                return Value::NONE;
            }
            self.order[rng.below(self.order.len())]
        }

        fn many(&self, rng: &mut Rng, max: usize) -> Vec<Value> {
            (0..rng.below(max + 1)).map(|_| self.any(rng)).collect()
        }

        fn attributes(&mut self, rng: &mut Rng, value: Value) -> Vec<Value> {
            let values = self.many(rng, 6);
            let mut growth = 0;
            let (shape, attributes) = self.heap.attributes_mut(value).unwrap();
            for &v in &values {
                growth += attributes.push(v).unwrap();
            }
            if !values.is_empty() {
                *shape = ShapeId(400 + u32::try_from(values.len()).unwrap());
            }
            self.heap.grew(growth);
            values
        }

        fn text(rng: &mut Rng) -> String {
            let max = [1, 9, 17, 33, 34, 50, 90][rng.below(7)];
            let len = rng.below(max);
            let mut out = String::new();
            while out.len() < len {
                let choices = ['a', 'b', '7', 'é', '漢'];
                let pick = if rng.below(4) == 0 {
                    rng.below(5)
                } else {
                    rng.below(3)
                };
                out.push(choices[pick]);
            }
            out
        }

        #[allow(
            clippy::too_many_lines,
            reason = "one match over all heap allocation entry points"
        )]
        fn create(&mut self, rng: &mut Rng) {
            let heap = &self.heap;
            match rng.below(19) {
                0 => {
                    let f = f64::from(u32::try_from(rng.below(1000)).unwrap());
                    let v = heap.alloc(Float { value: f });
                    self.put(v, Want::Float(f));
                }
                1 | 2 => {
                    let s = Self::text(rng);
                    let v = heap.alloc_str(&s).unwrap();
                    self.put(v, Want::Text(s, vec![]));
                }
                3 => {
                    let (a, b) = (self.any(rng), self.any(rng));
                    if let (Some(left), Some(right)) = (heap.str(a), heap.str(b)) {
                        if left.as_str().len() + right.as_str().len() > 200 {
                            return;
                        }
                        let s = format!("{}{}", left.as_str(), right.as_str());
                        let v = heap.alloc_str_concat(left, right).unwrap();
                        assert_eq!(heap.str(v).unwrap().char_len(), s.chars().count());
                        self.put(v, Want::Text(s, vec![]));
                    }
                }
                4 => {
                    let shift = u32::try_from(rng.below(64)).unwrap();
                    let n = rng.next().cast_signed() >> shift;
                    let v = heap.alloc_str_small_int(n).unwrap();
                    self.put(v, Want::Text(n.to_string(), vec![]));
                }
                5 => {
                    // Writer that writes short, returns an error, or panics.
                    let s = Self::text(rng);
                    let what = rng.below(4);
                    let before = heap.live_objects();
                    let extra = if what == 1 { rng.below(40) } else { 0 };
                    let result = panic::catch_unwind(AssertUnwindSafe(|| {
                        heap.alloc_str_with(s.len() + extra, s.chars().count(), |writer| {
                            let _ = heap.alloc_str("inner");
                            assert!(writer.push_str(&s));
                            if what == 2 {
                                return Err(memory_error());
                            }
                            if what == 3 {
                                panic::resume_unwind(Box::new(()));
                            }
                            Ok(())
                        })
                    }));
                    let added = heap.live_objects() - before;
                    match result {
                        Ok(Ok(v)) => {
                            assert_eq!(added, 2);
                            self.put(v, Want::Text(s, vec![]));
                        }
                        _ => assert_eq!(added, 1),
                    }
                }
                6 => {
                    let parts = [Self::text(rng), Self::text(rng)];
                    let v = heap.alloc_str_joined(&[&parts[0], &parts[1]]).unwrap();
                    self.put(v, Want::Text(parts.concat(), vec![]));
                }
                7 => {
                    let s = Self::text(rng);
                    let v = heap.alloc_str_subclass(&s, CLASS.0, CLASS.1).unwrap();
                    let attrs = self.attributes(rng, v);
                    self.put(v, Want::Text(s, attrs));
                }
                8 | 9 => {
                    let items = self.many(rng, 7);
                    let v = self.heap.alloc_tuple(&items).unwrap();
                    self.put(v, Want::Tuple(items, vec![]));
                }
                10 => {
                    let items = self.many(rng, 7);
                    let v = self
                        .heap
                        .alloc_tuple_subclass(&items, CLASS.0, CLASS.1)
                        .unwrap();
                    let attrs = self.attributes(rng, v);
                    self.put(v, Want::Tuple(items, attrs));
                }
                11 => {
                    let items = self.many(rng, 7);
                    let v = list(&self.heap, items.clone());
                    self.put(v, Want::List(items, vec![]));
                }
                12 => {
                    let items = self.many(rng, 7);
                    let v = self.heap.alloc_subclass(
                        List {
                            items: items.clone(),
                            is_sorting: false,
                        },
                        CLASS.0,
                        CLASS.1,
                    );
                    let attrs = self.attributes(rng, v);
                    self.put(v, Want::List(items, attrs));
                }
                13 => {
                    let len = rng.below(100);
                    let v = heap.alloc(buffer(len));
                    self.put(v, Want::Bytes(len));
                }
                14 => {
                    let x = self.any(rng);
                    let v = self.heap.alloc(Slice {
                        start: x,
                        stop: Value::NONE,
                        step: Value::NONE,
                    });
                    self.put(v, Want::Slice(x));
                }
                15 => {
                    let x = self.any(rng);
                    let v = self.heap.alloc_with_type(
                        DictView {
                            dict: x,
                            part: DictPart::Items,
                        },
                        TypeId::DICT_ITEMS,
                    );
                    self.put(v, Want::View(x));
                }
                16 => {
                    let items = self.many(rng, 4);
                    let v = self.heap.alloc_iterator(IteratorState::Zip {
                        iterators: items.clone().into(),
                        is_strict: false,
                    });
                    self.put(v, Want::Zip(items));
                }
                17 => match rng.below(3) {
                    0 => {
                        let shift = rng.below(300);
                        let n = BigInt::from(rng.next()) << shift;
                        let v = heap.alloc(n.clone());
                        self.put(v, Want::Big(n));
                    }
                    1 => {
                        let f = f64::from(u32::try_from(rng.below(99)).unwrap());
                        let v = heap.alloc_subclass(Float { value: f }, CLASS.0, CLASS.1);
                        let attrs = self.attributes(rng, v);
                        self.put(v, Want::FloatClass(f, attrs));
                    }
                    _ => {
                        let x = self.any(rng);
                        let fault = if rng.below(12) == 0 {
                            self.faulty += 1;
                            Fault::Drop
                        } else {
                            Fault::None
                        };
                        let v = self.heap.alloc(Probe::with_fault(x, &self.drops, fault));
                        self.probes += 1;
                        self.put(v, Want::Probe(x));
                    }
                },
                _ => {
                    let v = heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1);
                    let attrs = self.attributes(rng, v);
                    self.put(v, Want::Instance(attrs));
                }
            }
        }

        fn failing(&self, rng: &mut Rng) {
            self.heap.fails_to_allocate.set(true);
            let before = (
                self.heap.live_objects(),
                self.heap.bytes(),
                self.heap.slabs.live_slots(),
            );
            let s = Self::text(rng);
            assert!(self.heap.alloc_str(&s).is_err());
            assert!(self.heap.alloc_str_joined(&[&s, "x"]).is_err());
            assert!(self.heap.alloc_str_subclass(&s, CLASS.0, CLASS.1).is_err());
            assert!(self.heap.alloc_tuple(&[Value::NONE; 3]).is_err());
            assert_eq!(
                (
                    self.heap.live_objects(),
                    self.heap.bytes(),
                    self.heap.slabs.live_slots()
                ),
                before
            );
            self.heap.fails_to_allocate.set(false);
        }

        fn collect(&mut self, rng: &mut Rng) {
            let keep = [0, 1, 1, 5, 30, 90, 100][rng.below(7)];
            let block = 1 + rng.below(60);
            let mut roots = vec![];
            for part in self.order.chunks(block) {
                if rng.below(100) < keep {
                    roots.extend_from_slice(part);
                }
            }
            let mut alive = HashSet::new();
            let mut todo = roots.clone();
            while let Some(v) = todo.pop() {
                if let Some((_, want)) = self.want.get(&v.raw_addr())
                    && v.as_heap_pointer().is_some()
                    && alive.insert(v.raw_addr())
                {
                    todo.extend(children(want));
                }
            }
            self.want.retain(|at, _| alive.contains(at));
            self.order.retain(|v| alive.contains(&v.raw_addr()));
            if rng.below(6) == 0 {
                // Inject a panic while marking.
                let probe = self.heap.alloc(Probe::with_fault(
                    Value::NONE,
                    &self.drops,
                    Fault::FirstTrace(Cell::new(false)),
                ));
                self.probes += 1;
                let all: Vec<Value> = roots.iter().copied().chain([probe]).collect();
                assert!(
                    panic::catch_unwind(AssertUnwindSafe(|| collect(
                        &mut self.heap,
                        all.into_iter()
                    )))
                    .is_err()
                );
            }
            let mut times = 0_usize;
            loop {
                let result = panic::catch_unwind(AssertUnwindSafe(|| {
                    collect(&mut self.heap, roots.iter().copied());
                }));
                self.heap
                    .slabs
                    .check(self.heap.plain_first.get(), self.heap.tracked_first.get());
                self.contents();
                times += 1;
                assert!(times < 200);
                if result.is_ok() {
                    break;
                }
                if rng.below(3) == 0 {
                    // Allocate between a panicking collection and its retry.
                    for _ in 0..rng.below(9) {
                        self.create(rng);
                    }
                    roots.clone_from(&self.order);
                }
            }
            assert_eq!(self.heap.live_objects(), self.want.len());
            assert_eq!(self.heap.bytes(), measured_bytes(&self.heap));
            assert!(!self.interrupt.is_collection_requested());
            let alive_probes = self
                .want
                .values()
                .filter(|(_, want)| matches!(want, Want::Probe(_)))
                .count();
            assert_eq!(
                self.drops.load(Ordering::Relaxed),
                self.probes - alive_probes
            );
        }

        fn contents(&self) {
            let heap = &self.heap;
            for &(value, ref want) in self.want.values() {
                let check_attrs = |more: &[Value]| {
                    if more.is_empty() {
                        return;
                    }
                    let attrs = heap.attributes(value).unwrap();
                    for (index, &expected) in more.iter().enumerate() {
                        assert_eq!(attrs.slot(index), expected);
                    }
                };
                match want {
                    Want::Float(f) => {
                        assert_eq!(
                            heap.get::<Float>(value).unwrap().value.to_bits(),
                            f.to_bits()
                        );
                    }
                    Want::FloatClass(f, attrs) => {
                        assert_eq!(
                            heap.get::<Float>(value).unwrap().value.to_bits(),
                            f.to_bits()
                        );
                        check_attrs(attrs);
                    }
                    Want::Text(s, attrs) => {
                        assert_eq!(text(heap, value), s);
                        check_attrs(attrs);
                    }
                    Want::Tuple(items, attrs) => {
                        assert_eq!(heap.tuple(value).unwrap(), items.as_slice());
                        check_attrs(attrs);
                    }
                    Want::List(items, attrs) => {
                        assert_eq!(&heap.get::<List>(value).unwrap().items, items);
                        check_attrs(attrs);
                    }
                    Want::Bytes(len) => {
                        assert_eq!(heap.get::<Bytes>(value).unwrap().data.len(), *len);
                    }
                    Want::Slice(v) => assert_eq!(heap.get::<Slice>(value).unwrap().start, *v),
                    Want::View(v) => assert_eq!(heap.get::<DictView>(value).unwrap().dict, *v),
                    Want::Zip(items) => assert!(matches!(
                        &heap.get::<IteratorObject>(value).unwrap().state,
                        IteratorState::Zip { iterators, .. } if iterators.as_ref() == items.as_slice()
                    )),
                    Want::Big(n) => assert_eq!(heap.get::<BigInt>(value).unwrap(), n),
                    Want::Instance(attrs) => check_attrs(attrs),
                    Want::Probe(v) => assert_eq!(heap.get::<Probe>(value).unwrap().next, *v),
                }
            }
        }
    }

    fn seed_range_and_steps() -> (std::ops::Range<u64>, usize) {
        #[cfg(miri)]
        {
            (1..2, 8)
        }
        #[cfg(not(miri))]
        {
            let seeds = std::env::var("KRINGEL_SEEDS").unwrap_or_else(|_| "1..3".to_owned());
            let (from, to) = seeds.split_once("..").unwrap();
            let range = from.parse::<u64>().unwrap()..to.parse::<u64>().unwrap();
            let steps =
                std::env::var("KRINGEL_STEPS").map_or(16, |raw| raw.parse::<usize>().unwrap());
            (range, steps)
        }
    }

    #[test]
    fn random_calls_match_a_model() {
        let (seeds, steps) = seed_range_and_steps();
        for seed in seeds {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut model = Model::new();
            for _ in 0..steps {
                match rng.below(12) {
                    0..=5 => {
                        for _ in 0..rng.below(60) {
                            model.create(&mut rng);
                        }
                    }
                    6 | 7 => {
                        // Trigger a peak so classes pass `MIN_THRESHOLD` and reclaim slabs.
                        let count = if cfg!(miri) {
                            120
                        } else if model.heap.live_objects() > 15_000 {
                            0
                        } else {
                            MIN_THRESHOLD / 40
                        };
                        for _ in 0..count {
                            let s = "peak-peak-peak".get(..rng.below(15)).unwrap().to_owned();
                            let v = model.heap.alloc_str(&s).unwrap();
                            model.put(v, Want::Text(s, vec![]));
                        }
                    }
                    8 => model.failing(&mut rng),
                    9 => {
                        // Move the heap across threads and collect there.
                        model = thread::spawn(move || {
                            let mut moved = model;
                            let mut thread_rng = Rng(seed + 77);
                            for _ in 0..20 {
                                moved.create(&mut thread_rng);
                            }
                            moved.collect(&mut thread_rng);
                            moved
                        })
                        .join()
                        .unwrap();
                    }
                    _ => model.collect(&mut rng),
                }
                model
                    .heap
                    .slabs
                    .check(model.heap.plain_first.get(), model.heap.tracked_first.get());
            }
            // Drain panicking `Probe`s before `Heap::drop` so `Heap::drop` never aborts
            // mid-walk on an intentional test panic.
            while model.faulty > 0
                && panic::catch_unwind(AssertUnwindSafe(|| {
                    collect(&mut model.heap, iter::empty());
                }))
                .is_err()
            {}
            let (drops, probes, heap) = (Arc::clone(&model.drops), model.probes, model.heap);
            drop(heap);
            assert_eq!(drops.load(Ordering::Relaxed), probes);
        }
    }
}

#[test]
fn heap_budget_denies_a_new_object_before_linking_and_refunds_after_collection() {
    let text = "a".repeat(256);
    let account = Arc::new(Interrupt::with_memory_limit(usize::MAX - 1));
    let first = Heap::new(Arc::clone(&account));
    first.alloc_str(&text).unwrap();
    let size = account.retained();
    assert!(size > text.len());

    let account = Arc::new(Interrupt::with_memory_limit(size));
    let mut heap = Heap::new(Arc::clone(&account));
    let live = heap.alloc_str(&text).unwrap();
    assert_eq!(account.retained(), size);
    assert_eq!(heap.alloc_tuple(&[Value::NONE; 36]), Err(Raised::Stopped));
    assert!(account.take_memory_denial());
    assert_eq!(heap.live_objects(), 1);
    collect(&mut heap, iter::once(live));
    assert_eq!(account.retained(), size);
    collect(&mut heap, iter::empty());
    assert_eq!(account.retained(), 0);
    heap.alloc_str(&text).unwrap();
    assert_eq!(account.retained(), size);
}

#[test]
fn heap_budget_charges_each_slab_once_and_keeps_its_directory() {
    if !slab::USE_SLABS {
        return;
    }
    let account = Arc::new(Interrupt::with_memory_limit(usize::MAX - 1));
    let mut heap = Heap::new(Arc::clone(&account));
    let first = heap.alloc_str("first").unwrap();
    let charge = account.retained();
    let page = heap.slabs.slab_bytes();
    assert!(page > 0 && charge > page);
    heap.alloc_str("other").unwrap();
    assert_eq!(account.retained(), charge);
    collect(&mut heap, iter::once(first));
    assert_eq!(account.retained(), charge);
    collect(&mut heap, iter::empty());
    assert_eq!(account.retained(), charge.strict_sub(page));
    heap.alloc_str("again").unwrap();
    assert_eq!(account.retained(), charge);

    let account = Arc::new(Interrupt::with_memory_limit(charge.strict_sub(1)));
    let heap = Heap::new(Arc::clone(&account));
    assert_eq!(heap.alloc_str("small"), Err(Raised::Stopped));
    assert!(account.take_memory_denial());
    assert_eq!(heap.slabs.slab_bytes(), 0);
    assert_eq!(heap.live_objects(), 0);
    assert_eq!(account.retained(), charge.strict_sub(page));
}

#[test]
fn heap_budget_charges_spare_list_slots_and_large_digits_until_sweep() {
    let account = Arc::new(Interrupt::with_memory_limit(usize::MAX - 1));
    let mut heap = Heap::new(Arc::clone(&account));
    let allocate = |heap: &Heap, slots, number| {
        let list = heap
            .try_alloc(List {
                items: Vec::with_capacity(slots),
                is_sorting: false,
            })
            .unwrap();
        let int = heap.try_alloc(BigInt::from(number)).unwrap();
        [list, int]
    };
    allocate(&heap, 0, 1_u128);
    let bare = account.retained();
    collect(&mut heap, iter::empty());
    let idle = account.retained();
    let roots = allocate(&heap, 32, u128::MAX);
    let full = bare + 32 * size_of::<Value>() + 16;
    assert_eq!(account.retained(), full);
    collect(&mut heap, roots.into_iter());
    assert_eq!(account.retained(), full);
    collect(&mut heap, iter::empty());
    assert_eq!(account.retained(), idle);
}

#[test]
fn heap_budget_keeps_a_full_list_intact_until_its_replacement_fits() {
    use crate::types::list;
    let limit = usize::MAX - 1;
    let mut vm = crate::Vm::try_new(crate::Engine::builder().options, limit).unwrap();
    let account = Arc::clone(vm.interrupt());
    let value = list::try_new(&vm, vec![Value::TRUE; 4]).unwrap();
    let before = account.retained();
    let replacement = 8 * size_of::<Value>();
    let pressure = limit - before - replacement + 1;
    account.charge_memory(pressure).unwrap();
    assert_eq!(
        list::append(&mut vm, value, Value::FALSE),
        Err(Raised::Stopped)
    );
    assert!(account.take_memory_denial());
    assert_eq!(list::items(&vm, value), &[Value::TRUE; 4]);
    assert_eq!(account.retained(), before + pressure);
    account.release_memory(1);
    list::append(&mut vm, value, Value::FALSE).unwrap();
    assert_eq!(list::items(&vm, value).last(), Some(&Value::FALSE));
    account.release_memory(pressure - 1);
    assert_eq!(account.retained(), before + 4 * size_of::<Value>());
}
