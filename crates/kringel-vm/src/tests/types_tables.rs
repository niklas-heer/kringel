//! `dict`, its views, `set` and `frozenset`, where a program cannot see enough. The rules of
//! Python are in `tests/cases/dicts.py` and `tests/cases/sets.py`.

use super::*;
use crate::heap::{Dict, IteratorState, Set};
use crate::types::{Comparison, Operator, dict, set};

fn call_method(vm: &mut Vm, object: Value, name: &str, arguments: &[Value]) -> Value {
    let name = vm.intern(name);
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

/// A view gives its dictionary to `mappingproxy`, which Task 15 completes.
#[test]
fn a_view_knows_its_dictionary() {
    let (mut vm, _) = new_vm(false);
    let table = dict_of(&mut vm, 0..2);
    let name = vm.intern("mapping");
    for view in ["keys", "values", "items"] {
        let view = call_method(&mut vm, table, view, &[]);
        let proxy = vm.get_attr(view, name).unwrap();
        assert_eq!(vm.type_of(proxy), TypeId::MAPPING_PROXY);
        let proxy = vm.object::<crate::heap::MappingProxy>(proxy).unwrap();
        assert_eq!(proxy.object, table);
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
