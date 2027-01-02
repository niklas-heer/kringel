//! `dict`, its views, `set` and `frozenset`, where a program cannot see enough. The rules of
//! Python are in `tests/cases/dicts.py` and `tests/cases/sets.py`.

use std::cell::RefCell;

use super::*;
use crate::heap::{Dict, IteratorState, Set};
use crate::types::dict::{Found, find_simple};
use crate::types::{Comparison, Operator, dict, set};

fn call_method(vm: &mut Vm, object: Value, name: &str, arguments: &[Value]) -> Value {
    let name = vm.intern(name).unwrap();
    let method = vm.get_attr(object, name).unwrap();
    vm.call(method, arguments).unwrap()
}

fn set_of(vm: &mut Vm, items: impl IntoIterator<Item = i64>) -> Value {
    let set = set::new(vm);
    for item in items {
        set::add(vm, set, int(item)).unwrap();
    }
    set
}

fn dict_of(vm: &mut Vm, keys: impl IntoIterator<Item = i64>) -> Value {
    let dict = dict::new(vm);
    for key in keys {
        dict::set_item(vm, dict, int(key), int(key)).unwrap();
    }
    dict
}

/// A lookup that is running trusts the version, so it must never go back.
#[test]
fn every_change_of_a_whole_table_changes_the_version() {
    let (mut vm, _) = new_vm(false);
    let members = set_of(&mut vm, 0..20);
    let other = set_of(&mut vm, 10..30);
    let version = |vm: &Vm| vm.object::<Set>(members).unwrap().table.version();
    let mut last = version(&vm);
    for op in [Operator::And, Operator::Or, Operator::Sub, Operator::Xor] {
        vm.in_place(op, members, other).unwrap();
        assert!(version(&vm) > last, "{}", op.symbol());
        last = version(&vm);
    }
    call_method(&mut vm, members, "clear", &[]);
    assert!(version(&vm) > last);
    last = version(&vm);
    call_method(&mut vm, members, "update", &[other]);
    assert!(version(&vm) > last);

    let table = dict::new(&vm);
    let other = dict_of(&mut vm, 0..20);
    dict::set_item(&mut vm, table, int(1), int(1)).unwrap();
    call_method(&mut vm, table, "clear", &[]);
    let last = vm.object::<Dict>(table).unwrap().table.version();
    call_method(&mut vm, table, "update", &[other]);
    assert!(vm.object::<Dict>(table).unwrap().table.version() > last);
    assert_eq!(vm.len(table), Ok(20));
}

/// Updating with keys that are there already must not make the table larger.
#[test]
fn known_keys_need_no_more_memory() {
    let (mut vm, _) = new_vm(false);
    let (table, more) = (dict_of(&mut vm, 0..40), dict_of(&mut vm, 0..40));
    let (members, others) = (set_of(&mut vm, 0..40), set_of(&mut vm, 0..40));
    let bytes = |vm: &Vm| {
        let table = &vm.object::<Dict>(table).unwrap().table;
        let members = &vm.object::<Set>(members).unwrap().table;
        (table.owned_bytes(), members.owned_bytes())
    };
    let before = bytes(&vm);
    for _ in 0..10 {
        vm.in_place(Operator::Or, table, more).unwrap();
        vm.in_place(Operator::Or, members, others).unwrap();
    }
    assert_eq!(bytes(&vm), before);
}

/// The memory of a table that comes from a copy counts too.
#[test]
fn a_copied_table_reports_its_memory() {
    let (mut vm, _) = new_vm(false);
    let count = if cfg!(miri) { 100 } else { 10_000 };
    let (table, members) = (dict_of(&mut vm, 0..count), set_of(&mut vm, 0..count));
    let (new_table, new_members) = (dict::new(&vm), set::new(&vm));
    let least = usize::try_from(count).unwrap().strict_mul(16);
    for (new, old) in [(new_table, table), (new_members, members)] {
        let before = vm.heap.bytes();
        call_method(&mut vm, new, "update", &[old]);
        assert!(vm.heap.bytes().strict_sub(before) >= least);
        let before = vm.heap.bytes();
        call_method(&mut vm, new, "copy", &[]);
        assert!(vm.heap.bytes().strict_sub(before) >= least);
    }
}

/// A long loop in Rust must end when the host wants it, also without Python code in it.
#[test]
fn long_operations_can_be_stopped() {
    type Run = fn(&mut Vm, Value, Value) -> Result<Value, Raised>;

    let (mut vm, _) = new_vm(false);
    let (left, right) = (set_of(&mut vm, 0..20), set_of(&mut vm, 0..30));
    let (first, second) = (dict_of(&mut vm, 0..20), dict_of(&mut vm, 0..20));
    let keys = call_method(&mut vm, first, "keys", &[]);
    let other_keys = call_method(&mut vm, second, "keys", &[]);
    let runs: [(Run, Value, Value); 7] = [
        (|vm, a, b| vm.binary(Operator::And, a, b), left, right),
        (|vm, a, b| vm.binary(Operator::Sub, a, b), left, right),
        (|vm, a, b| vm.binary(Operator::Xor, a, b), left, right),
        (|vm, a, b| vm.compare(Comparison::Lt, a, b), left, right),
        (|vm, a, b| vm.binary(Operator::Or, a, b), first, second),
        (|vm, a, b| vm.binary(Operator::And, a, b), keys, other_keys),
        (
            |vm, a, b| vm.compare(Comparison::Eq, a, b),
            keys,
            other_keys,
        ),
    ];
    for (run, left, right) in runs {
        assert!(run(&mut vm, left, right).is_ok());
        vm.interrupt().request_stop();
        assert_eq!(run(&mut vm, left, right), Err(Raised::Stopped));
        assert!(vm.take_stop_request());
        assert_at_rest(&vm);
    }
}

/// An empty `mappingproxy` would be wrong, so this must be an error.
#[test]
fn mapping_of_a_view_is_not_supported() {
    let (mut vm, _) = new_vm(false);
    let table = dict_of(&mut vm, 0..2);
    let name = vm.intern("mapping").unwrap();
    for view in ["keys", "values", "items"] {
        let view = call_method(&mut vm, table, view, &[]);
        let raised = vm.get_attr(view, name).unwrap_err();
        let crate::error::RunError::Python(error) = vm.run_error(raised) else {
            panic!("no error");
        };
        assert!(
            error.message.ends_with("is not supported yet"),
            "{}",
            error.message
        );
    }
}

/// Miri is about a thousand times slower.
const fn size(normal: i64, miri: i64) -> i64 {
    if cfg!(miri) { miri } else { normal }
}

/// A `dict` or a `set` that is changed during a loop, and what it must contain.
struct Changing {
    object: Value,
    is_set: bool,
    /// The keys at the places where they were added. `None` is a removed one.
    ///
    /// A loop goes from place to place. It sees every new key, because that comes last.
    model: Vec<Option<i64>>,
    new_key: i64,
}

impl Changing {
    fn new(vm: &mut Vm, is_set: bool, count: i64) -> Self {
        let object = if is_set {
            set_of(vm, 0..count)
        } else {
            dict_of(vm, 0..count)
        };
        Self {
            object,
            is_set,
            model: (0..count).map(Some).collect(),
            new_key: 1000,
        }
    }

    fn len(&self) -> usize {
        self.model.iter().flatten().count()
    }

    fn add(&mut self, vm: &mut Vm, key: i64) {
        if self.is_set {
            set::add(vm, self.object, int(key)).unwrap();
        } else {
            dict::set_item(vm, self.object, int(key), int(key)).unwrap();
        }
        self.model.push(Some(key));
    }

    fn add_new(&mut self, vm: &mut Vm) -> i64 {
        self.new_key = self.new_key.strict_add(1);
        self.add(vm, self.new_key);
        self.new_key
    }

    fn remove(&mut self, vm: &mut Vm, key: i64) {
        let name = if self.is_set { "remove" } else { "pop" };
        call_method(vm, self.object, name, &[int(key)]);
        let place = self.model.iter().position(|&other| other == Some(key));
        self.model[place.unwrap()] = None;
    }

    /// `set.pop` or `dict.popitem`.
    fn take_last(&mut self, vm: &mut Vm) {
        let name = if self.is_set { "pop" } else { "popitem" };
        call_method(vm, self.object, name, &[]);
        let last = self.model.iter().rposition(Option::is_some).unwrap();
        self.model[last] = None;
    }

    fn clear(&mut self, vm: &mut Vm) {
        call_method(vm, self.object, "clear", &[]);
        self.model.fill(None);
    }

    /// Runs a loop and compares it with the model. `change` gets each key and keeps the size.
    ///
    /// The loop may fail instead, but it never ends silently at a wrong place. Returns
    /// whether it came to its end.
    fn check_loop(self, vm: &mut Vm, change: impl FnMut(&mut Vm, &mut Self, i64)) -> bool {
        let iterator = vm.iter(self.object).unwrap();
        // Only Rust variables hold these objects.
        vm.without_collection(|vm| self.check_steps(vm, iterator, change))
    }

    fn check_steps(
        mut self,
        vm: &mut Vm,
        iterator: Value,
        mut change: impl FnMut(&mut Vm, &mut Self, i64),
    ) -> bool {
        let size = self.len();
        let mut index = 0;
        let mut visited = 0_usize;
        loop {
            let mut rest = self.model.iter().enumerate().skip(index);
            let next = rest.find_map(|(place, key)| Some((place, (*key)?)));
            match vm.next(iterator) {
                Ok(Some(item)) => {
                    let (place, key) = next.expect("the loop must have ended");
                    assert!(visited < size, "too many steps");
                    assert_eq!(item, int(key), "step {visited} of {size}");
                    index = place.strict_add(1);
                    visited = visited.strict_add(1);
                    change(vm, &mut self, key);
                    assert_eq!(self.len(), size);
                }
                Ok(None) => {
                    let is_right = next.is_none() || (self.is_set && visited == size);
                    assert!(is_right, "the loop ends at {visited} of {size}");
                    assert_eq!(vm.next(iterator).unwrap(), None);
                    return true;
                }
                raised => {
                    let expected = if self.is_set {
                        "RuntimeError: Set changed during iteration"
                    } else {
                        "RuntimeError: dictionary keys changed during iteration"
                    };
                    let raised = raised.map(|_| Value::NONE);
                    assert_eq!(show(vm, raised), expected);
                    // After that, it has ended. Another change makes no difference.
                    assert_eq!(vm.next(iterator).unwrap(), None);
                    self.add_new(vm);
                    assert_eq!(vm.next(iterator).unwrap(), None);
                    return false;
                }
            }
        }
    }
}

#[test]
fn a_loop_notices_that_items_have_moved() {
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    let replace = |vm: &mut Vm, changing: &mut Changing, key: i64| {
        changing.remove(vm, key);
        changing.add_new(vm);
    };
    // The new item needs a rebuild, and so do some of the keys that come back.
    let is_complete = Changing::new(vm, true, 8).check_loop(vm, |vm, changing, key| {
        if key == 1 {
            replace(vm, changing, key);
        }
    });
    assert!(!is_complete);
    for is_set in [false, true] {
        let is_complete = Changing::new(vm, is_set, 6).check_loop(vm, |vm, changing, key| {
            changing.remove(vm, key);
            changing.add(vm, key);
        });
        assert!(!is_complete);
    }

    for is_set in [false, true] {
        for count in 1..=size(100, 10) {
            // All places in a small table, and some in a larger one.
            let some = usize::try_from(1 + count / 24).unwrap();
            for only in (0..count).rev().step_by(some).map(Some).chain([None]) {
                Changing::new(vm, is_set, count).check_loop(vm, |vm, changing, key| {
                    if only.is_none_or(|only| only == key) {
                        replace(vm, changing, key);
                    }
                });
                // The key that comes back can also be one that the loop has seen.
                Changing::new(vm, is_set, count).check_loop(vm, |vm, changing, key| {
                    if only.is_none_or(|only| only == key) {
                        changing.remove(vm, key);
                        changing.add(vm, key);
                    }
                });
                // Another key goes, before or after the present one.
                Changing::new(vm, is_set, count).check_loop(vm, |vm, changing, key| {
                    let other = only.unwrap_or_else(|| (key * 7 + 3) % count);
                    if changing.model.contains(&Some(other)) {
                        replace(vm, changing, other);
                    }
                });
            }
        }
    }
}

#[test]
fn a_loop_survives_random_changes_or_fails() {
    let (mut vm, _) = new_vm(false);
    let mut random = 1_u64;
    let mut random = |limit: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        usize::try_from(random >> 8).unwrap() % limit
    };
    let mut complete = 0;
    for round in 0..size(6_000, 40) {
        let is_set = round % 2 == 0;
        let count = 1 + random(24);
        let calm = 1 + random(12);
        let changing = Changing::new(&mut vm, is_set, i64::try_from(count).unwrap());
        complete += i64::from(changing.check_loop(&mut vm, |vm, changing, _| {
            if random(calm) > 0 {
                return;
            }
            for _ in 0..=random(4) {
                match random(8) {
                    0 => changing.clear(vm),
                    1 | 2 => (0..=random(count)).for_each(|_| {
                        if changing.len() > 0 {
                            changing.take_last(vm);
                        }
                    }),
                    3 | 4 => (0..random(12)).for_each(|_| {
                        changing.add_new(vm);
                    }),
                    _ => (0..=random(3)).for_each(|_| {
                        let keys: Vec<i64> = changing.model.iter().flatten().copied().collect();
                        if !keys.is_empty() {
                            changing.remove(vm, keys[random(keys.len())]);
                        }
                    }),
                }
            }
            while changing.len() < count {
                changing.add_new(vm);
            }
            while changing.len() > count {
                let keys: Vec<i64> = changing.model.iter().flatten().copied().collect();
                changing.remove(vm, keys[random(keys.len())]);
            }
        }));
    }
    // Both ways to end are common.
    assert!(
        (size(1_000, 5)..size(5_000, 39)).contains(&complete),
        "{complete}"
    );
}

/// The new key makes the table grow or be rebuilt again and again, but nothing moves.
#[test]
fn a_loop_can_add_a_key_and_remove_it_again() {
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    for is_set in [false, true] {
        for count in 1..=size(100, 10) {
            for times in [1, size(12, 3)] {
                let mut changing = Changing::new(vm, is_set, count);
                // These leave gaps at the end before the loop starts.
                for _ in 0..count % 3 {
                    let key = changing.add_new(vm);
                    changing.remove(vm, key);
                }
                let is_complete = changing.check_loop(vm, |vm, changing, _| {
                    for _ in 0..times {
                        let key = changing.add_new(vm);
                        changing.remove(vm, key);
                    }
                    // The same with other new keys around it.
                    let outer = [changing.add_new(vm), changing.add_new(vm)];
                    for _ in 0..times {
                        let key = changing.add_new(vm);
                        changing.remove(vm, key);
                    }
                    for key in outer {
                        changing.remove(vm, key);
                    }
                    // An inner loop does not disturb the outer one.
                    let items = vm.list_from(changing.object).unwrap();
                    assert_eq!(vm.len(items), Ok(changing.len()));
                });
                assert!(is_complete, "{count} items, {times} times");
            }
        }
    }
}

/// Runs a loop from the last key to the first. Returns whether it came to its end.
fn check_reversed(
    vm: &mut Vm,
    mut changing: Changing,
    view: &str,
    mut change: impl FnMut(&mut Vm, &mut Changing, i64),
) -> bool {
    let view = call_method(vm, changing.object, view, &[]);
    let iterator = call_method(vm, view, "__reversed__", &[]);
    vm.without_collection(|vm| {
        let mut index = changing.model.len();
        loop {
            // A key that has got the place of another one can be after the loop.
            let mut rest = changing.model.iter().enumerate().take(index).rev();
            let next = rest.find_map(|(place, key)| Some((place, (*key)?)));
            match vm.next(iterator) {
                Ok(Some(item)) => {
                    let (place, key) = next.expect("the loop must have ended");
                    assert_eq!(item, int(key));
                    index = place;
                    change(vm, &mut changing, key);
                }
                Ok(None) => {
                    assert_eq!(next, None);
                    assert_eq!(vm.next(iterator).unwrap(), None);
                    return true;
                }
                raised => {
                    let raised = raised.map(|_| Value::NONE);
                    let expected = "RuntimeError: dictionary keys changed during iteration";
                    assert_eq!(show(vm, raised), expected);
                    assert_eq!(vm.next(iterator).unwrap(), None);
                    return false;
                }
            }
        }
    })
}

/// It starts at the last key, so it never sees a key that comes later.
#[test]
fn a_reversed_loop_notices_that_items_have_moved() {
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    let mut complete = 0;
    for count in 1..=size(100, 10) {
        for (view, times) in [("keys", 0), ("values", 1), ("keys", size(40, 3))] {
            let mut changing = Changing::new(vm, false, count);
            let key = changing.add_new(vm);
            changing.remove(vm, key);
            let is_complete = check_reversed(vm, changing, view, |vm, changing, _| {
                for _ in 0..times {
                    let key = changing.add_new(vm);
                    changing.remove(vm, key);
                }
            });
            assert!(is_complete, "{count} items, {times} times");
        }
        // Each key comes back after the loop, so nothing before the loop moves.
        let changing = Changing::new(vm, false, count);
        assert!(check_reversed(vm, changing, "keys", |vm, changing, key| {
            changing.remove(vm, key);
            changing.add(vm, key);
        }));
        // Here the first key goes, so all others move when the table drops the gap.
        let changing = Changing::new(vm, false, count);
        complete += i64::from(check_reversed(vm, changing, "keys", |vm, changing, _| {
            let first = changing.model.iter().flatten().next().copied();
            changing.remove(vm, first.unwrap());
            changing.add_new(vm);
        }));
    }
    assert!((1..size(100, 10)).contains(&complete), "{complete}");
}

/// The error about the size comes first, and it stays.
#[test]
fn a_new_size_is_still_the_first_error() {
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    for (is_set, message) in [
        (true, "RuntimeError: Set changed size during iteration"),
        (
            false,
            "RuntimeError: dictionary changed size during iteration",
        ),
    ] {
        let mut changing = Changing::new(vm, is_set, 8);
        let iterator = vm.iter(changing.object).unwrap();
        vm.next(iterator).unwrap();
        changing.remove(vm, 0);
        changing.add_new(vm);
        let key = changing.add_new(vm);
        for _ in 0..2 {
            let raised = vm.next(iterator).map(|_| Value::NONE);
            assert_eq!(show(vm, raised), message);
        }
        changing.remove(vm, key);
        let raised = vm.next(iterator).map(|_| Value::NONE);
        assert_eq!(show(vm, raised), message);
    }
}

/// Every loop creates one of them.
#[test]
fn the_state_of_an_iterator_stays_small() {
    assert_eq!(size_of::<IteratorState>(), 32);
}

/// How [`backtrack`] adds and removes a key.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Set,
    Dict,
    Items,
    PopItem,
}

/// Adds a key, calls itself and removes the key again, for some of the keys. This is how a
/// program looks for a path.
fn backtrack(vm: &mut Vm, kind: Kind, object: Value, depth: i64) -> i64 {
    if depth == 0 {
        return 1;
    }
    let iterable = match kind {
        Kind::Set | Kind::Dict => object,
        Kind::Items | Kind::PopItem => call_method(vm, object, "items", &[]),
    };
    let iterator = vm.iter(iterable).unwrap();
    let size = i64::try_from(vm.len(object).unwrap()).unwrap();
    let key = int(depth.strict_add(1000));
    let mut paths = 0_i64;
    for step in 0..size {
        assert!(vm.next(iterator).unwrap().is_some());
        if ![0, size / 2, size.strict_sub(1)].contains(&step) {
            continue;
        }
        match kind {
            Kind::Set => set::add(vm, object, key).unwrap(),
            _ => dict::set_item(vm, object, key, key).unwrap(),
        }
        paths = paths.strict_add(backtrack(vm, kind, object, depth.strict_sub(1)));
        match kind {
            Kind::Set => drop(call_method(vm, object, "remove", &[key])),
            Kind::PopItem => drop(call_method(vm, object, "popitem", &[])),
            Kind::Dict | Kind::Items => dict::delete_item(vm, object, key).unwrap(),
        }
    }
    assert_eq!(vm.next(iterator).unwrap(), None);
    paths
}

#[test]
fn loops_inside_each_other_do_not_disturb_each_other() {
    let (mut vm, _) = new_vm(false);
    for kind in [Kind::Set, Kind::Dict, Kind::Items, Kind::PopItem] {
        for size in 1..=size(20, 7) {
            for depth in [2, 3, if cfg!(miri) { 3 } else { 6 }] {
                let paths = vm.without_collection(|vm| {
                    let object = match kind {
                        Kind::Set => set_of(vm, 0..size),
                        _ => dict_of(vm, 0..size),
                    };
                    backtrack(vm, kind, object, depth)
                });
                assert!(paths > 0, "{kind:?} with {size} keys");
            }
        }
    }
}

type Change = Box<dyn FnOnce(&mut Vm)>;

thread_local! {
    /// The code that the `__eq__` or `__repr__` of an [`items`] object runs once, after some
    /// other calls.
    static CHANGE: RefCell<Option<(usize, Change)>> = const { RefCell::new(None) };
}

fn run_change(vm: &mut Vm) {
    let change = CHANGE.with_borrow_mut(|waiting| match waiting {
        Some((0, _)) => waiting.take(),
        Some((left, _)) => {
            *left = left.strict_sub(1);
            None
        }
        None => None,
    });
    if let Some((_, change)) = change {
        change(vm);
    }
}

/// Creates different objects with the same hash.
fn items(vm: &mut Vm, count: usize) -> Vec<Value> {
    let equal = native!("__eq__", ANY, |vm, _| {
        run_change(vm);
        Ok(Value::FALSE)
    });
    let hash = native!("__hash__", ANY, |_, _| Ok(int(1)));
    let repr = native!("__repr__", ANY, |vm, args| {
        run_change(vm);
        // Every object has another text.
        vm.heap.alloc_str(&format!("{:?}", args.receiver(vm)))
    });
    let methods = [
        ("__eq__", method(vm, equal)),
        ("__hash__", method(vm, hash)),
        ("__repr__", method(vm, repr)),
    ];
    let class = class(vm, "Item", TypeId::OBJECT, &methods);
    (0..count).map(|_| instance(vm, class)).collect()
}

/// Changes a `dict` or a `set` in one of several ways, so that it has the same items in the
/// end, perhaps in another order.
fn shuffle(vm: &mut Vm, owner: Value, way: usize, new: &[Value]) {
    let is_set = vm.type_of(owner) == TypeId::SET;
    let present = vm.list_from(owner).unwrap();
    let present: Vec<Value> = vm.object::<List>(present).unwrap().items.clone();
    let add = |vm: &mut Vm, key: Value| {
        if is_set {
            set::add(vm, owner, key).unwrap();
        } else {
            dict::set_item(vm, owner, key, int(1)).unwrap();
        }
    };
    let remove = |vm: &mut Vm, key: Value| {
        call_method(vm, owner, if is_set { "remove" } else { "pop" }, &[key]);
    };
    let (Some(&first), Some(&last)) = (present.first(), present.last()) else {
        return;
    };
    match way {
        0 | 1 => {
            let key = [first, last][way];
            remove(vm, key);
            add(vm, key);
        }
        2 => present.iter().for_each(|&key| {
            remove(vm, key);
            add(vm, key);
        }),
        3 => (0..12).for_each(|_| {
            add(vm, new[0]);
            remove(vm, new[0]);
        }),
        4 => {
            call_method(vm, owner, "clear", &[]);
            for key in present {
                add(vm, key);
            }
        }
        5 => {
            let name = if is_set { "pop" } else { "popitem" };
            call_method(vm, owner, name, &[]);
            add(vm, last);
        }
        _ => {
            for &key in new {
                add(vm, key);
            }
            for &key in new {
                remove(vm, key);
            }
        }
    }
}

/// The result of an operation as text. The items of a table come in a fixed order.
fn describe(vm: &mut Vm, result: Value, all: &[Value]) -> String {
    let place = |key: Value| all.iter().position(|&item| item == key);
    let mut places = Vec::new();
    if let Some(set) = vm.heap.get::<Set>(result) {
        set.table.for_each_live(|key, ()| places.push(place(key)));
    } else if let Some(dict) = vm.heap.get::<Dict>(result) {
        dict.table.for_each_live(|key, _| places.push(place(key)));
    } else {
        return show(vm, Ok(result));
    }
    places.sort_unstable();
    format!("{places:?}")
}

/// An operation with two sets or two dictionaries.
type Operation = fn(&mut Vm, Value, Value) -> Result<Value, Raised>;

/// Runs an operation. The left operand has `count` items, and the right one shares one of
/// them. `change` says after how many calls of `__eq__` which operand changes, and how.
fn run_operation(
    vm: &mut Vm,
    operation: Operation,
    is_set: bool,
    count: usize,
    change: Option<(usize, bool, usize)>,
) -> Result<String, String> {
    vm.without_collection(|vm| {
        let all = items(vm, count.strict_add(6));
        let new = all[count.strict_add(1)..].to_vec();
        let make = |vm: &mut Vm, items: &[Value]| {
            let owner = if is_set { set::new(vm) } else { dict::new(vm) };
            for &item in items {
                if is_set {
                    set::add(vm, owner, item).unwrap();
                } else {
                    dict::set_item(vm, owner, item, int(1)).unwrap();
                }
            }
            owner
        };
        let (left, right) = (
            make(vm, &all[..count]),
            make(vm, &[all[count / 2], all[count]]),
        );
        if let Some((calls, is_left, way)) = change {
            let owner = if is_left { left } else { right };
            let change: Change = Box::new(move |vm| shuffle(vm, owner, way, &new));
            CHANGE.set(Some((calls, change)));
        }
        let result = operation(vm, left, right);
        CHANGE.set(None);
        match result {
            Ok(result) => Ok(describe(vm, result, &all)),
            raised => Err(show(vm, raised)),
        }
    })
}

fn operator<const OP: usize, const IN_PLACE: bool>(
    vm: &mut Vm,
    left: Value,
    right: Value,
) -> Result<Value, Raised> {
    let op = [Operator::And, Operator::Or, Operator::Sub, Operator::Xor][OP];
    if IN_PLACE {
        vm.in_place(op, left, right)
    } else {
        vm.binary(op, left, right)
    }
}

/// An operator of two views, for example of `left.keys()` and `right.keys()`.
fn view_operator<const OP: usize, const ITEMS: bool>(
    vm: &mut Vm,
    left: Value,
    right: Value,
) -> Result<Value, Raised> {
    let name = if ITEMS { "items" } else { "keys" };
    let (left, right) = (
        call_method(vm, left, name, &[]),
        call_method(vm, right, name, &[]),
    );
    let result = operator::<OP, false>(vm, left, right)?;
    // The pairs are new, so only their number can be compared.
    vm.len(result)
        .map(|count| int(i64::try_from(count).unwrap()))
}

fn method_of<const NAME: usize>(vm: &mut Vm, left: Value, right: Value) -> Result<Value, Raised> {
    let names = [
        "issubset",
        "issuperset",
        "isdisjoint",
        "update",
        "symmetric_difference_update",
    ];
    let name = vm.intern(names[NAME]).unwrap();
    let method = vm.get_attr(left, name)?;
    let result = vm.call(method, &[right])?;
    Ok(if result == Value::NONE { left } else { result })
}

fn swapped<const OP: usize>(vm: &mut Vm, left: Value, right: Value) -> Result<Value, Raised> {
    operator::<OP, true>(vm, right, left)
}

fn equals_copy(vm: &mut Vm, left: Value, _: Value) -> Result<Value, Raised> {
    // The keys come in another order, so the search compares some of them.
    let items = vm.list_from(left)?;
    let copy = dict::new(vm);
    for &key in vm.object::<List>(items)?.items.clone().iter().rev() {
        dict::set_item(vm, copy, key, int(1))?;
    }
    vm.equal(left, copy).map(Value::bool)
}

/// Code that changes an operand must not make an operation lose or repeat an item. The
/// operation gives the same result as without the change, or it raises an error.
#[test]
fn operands_that_change_never_give_a_wrong_result() {
    let set_operations: [Operation; 16] = [
        operator::<0, false>,
        operator::<1, false>,
        operator::<2, false>,
        operator::<3, false>,
        operator::<0, true>,
        operator::<1, true>,
        operator::<2, true>,
        operator::<3, true>,
        swapped::<1>,
        swapped::<2>,
        swapped::<3>,
        method_of::<0>,
        method_of::<1>,
        method_of::<2>,
        method_of::<3>,
        method_of::<4>,
    ];
    let dict_operations: [Operation; 10] = [
        operator::<1, false>,
        operator::<1, true>,
        swapped::<1>,
        equals_copy,
        view_operator::<0, false>,
        view_operator::<1, false>,
        view_operator::<2, false>,
        view_operator::<3, false>,
        view_operator::<3, true>,
        method_of::<3>,
    ];
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    let (mut errors, mut right) = (0, 0);
    let counts: &[usize] = if cfg!(miri) {
        &[8]
    } else {
        &[1, 2, 5, 7, 8, 9, 12]
    };
    let calls: &[usize] = if cfg!(miri) {
        &[0, 9]
    } else {
        &[0, 1, 2, 3, 5, 8, 13, 21, 30, 50]
    };
    let set_operations = set_operations.iter().map(|&operation| (operation, true));
    let dict_operations = dict_operations.iter().map(|&operation| (operation, false));
    for (number, (operation, is_set)) in set_operations.chain(dict_operations).enumerate() {
        for &count in counts {
            let expected = run_operation(vm, operation, is_set, count, None).unwrap();
            for &calls in calls {
                for way in 0..7 {
                    for is_left in [true, false] {
                        let case = number + way + calls + usize::from(is_left) * 3;
                        if cfg!(miri) && case % 7 != 0 {
                            continue;
                        }
                        let change = Some((calls, is_left, way));
                        match run_operation(vm, operation, is_set, count, change) {
                            Ok(result) => {
                                right += 1;
                                assert_eq!(result, expected, "{number}, {count} items, {change:?}");
                            }
                            Err(error) => {
                                errors += 1;
                                let place = error.find("RuntimeError: ").zip(error.find("dur"));
                                assert!(place.is_some(), "{error}");
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        errors > 0 && right > errors,
        "{errors} errors, {right} right"
    );
}

/// A key that `__repr__` adds again comes a second time, as in `CPython`, but none is lost.
#[test]
fn the_text_of_a_changing_dictionary_loses_nothing() {
    let (mut vm, _) = new_vm(false);
    let mut errors = 0;
    for count in if cfg!(miri) { 9..=9 } else { 1..=12 } {
        for (calls, way) in (0..count).flat_map(|calls| (0..7).map(move |way| (calls, way))) {
            let text = |vm: &mut Vm, dict: Value, _: Value| vm.repr(dict);
            let change = Some((calls, true, way));
            match run_operation(&mut vm, text, false, count, change) {
                Ok(text) => {
                    let mut entries: Vec<&str> = text.split(", ").collect();
                    entries.sort_unstable();
                    entries.dedup();
                    assert!(entries.len() >= count, "{text}, {change:?}");
                }
                Err(error) => {
                    errors += 1;
                    let expected = "RuntimeError: dictionary keys changed during iteration";
                    assert_eq!(error, expected);
                }
            }
        }
    }
    assert!(errors > 0);
}

/// A string and an integer can have the same hash, and so do -1 and -2. They are never equal.
#[test]
fn the_simple_search_knows_all_strings_and_small_integers() {
    const TEXT: &str = "k75273";
    const HASH: i64 = -22_642_489_471_783;
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    let text = vm.heap.alloc_str(TEXT).unwrap();
    assert_eq!(
        vm.hash(text).unwrap(),
        HASH,
        "the test needs another string"
    );
    let same_text = vm.heap.alloc_str(TEXT).unwrap();
    for (first, second, hash) in [
        (int(-1), int(-2), -2),
        (int(-2), int(-1), -2),
        (int(HASH), text, HASH),
        (text, int(HASH), HASH),
    ] {
        // More than 8 entries make another kind of table.
        for others in [0, 20] {
            let owner = dict_of(vm, 0..others);
            let start = usize::try_from(others).unwrap();
            let search = |vm: &Vm, key: Value| {
                let table = &vm.object::<Dict>(owner).unwrap().table;
                find_simple(&vm.heap, table, key)
            };
            dict::set_item(vm, owner, first, int(1)).unwrap();
            assert_eq!(search(vm, first), Found::Entry(start));
            assert_eq!(search(vm, second), Found::Missing(hash));
            dict::set_item(vm, owner, second, int(2)).unwrap();
            assert_eq!(search(vm, second), Found::Entry(start.strict_add(1)));
        }
    }
    let owner = dict_of(vm, []);
    dict::set_item(vm, owner, int(HASH), int(1)).unwrap();
    dict::set_item(vm, owner, text, int(2)).unwrap();
    let table = &vm.object::<Dict>(owner).unwrap().table;
    assert_eq!(find_simple(&vm.heap, table, same_text), Found::Entry(1));
}

/// These can equal an integer or a string, and only the full comparison knows it.
#[test]
fn the_simple_search_leaves_other_keys_to_the_full_one() {
    let (mut vm, _) = new_vm(false);
    let vm = &mut vm;
    let one = Value::float(1.0);
    for (present, key) in [
        (Value::TRUE, int(1)),
        (one, int(1)),
        (int(1), Value::TRUE),
        (int(1), one),
    ] {
        let owner = dict_of(vm, []);
        dict::set_item(vm, owner, present, int(5)).unwrap();
        let table = &vm.object::<Dict>(owner).unwrap().table;
        assert_eq!(find_simple(&vm.heap, table, key), Found::Unknown);
        assert_eq!(dict::get(vm, owner, key).unwrap(), Some(int(5)));
    }
}
