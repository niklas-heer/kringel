//! `list`.

use std::mem;
use std::ops::{ControlFlow, Range};

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorObject, IteratorState, List, Str, TypeId};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::types::int::IntRef;
use crate::types::slice::Sequence;
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{
    Comparison, Operator, Special, TypeSpec, is_built_in, iterators, methods, slice,
};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::SET_ITEM,
        &methods::DEL_ITEM,
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::MUL,
        &methods::RMUL,
        &methods::IADD,
        &methods::IMUL,
        &NativeSpec::new(
            "__init__",
            Parameters::positional(&["self", "iterable"]).optional(1),
            init,
        ),
        &APPEND,
        &NativeSpec::new(
            "extend",
            Parameters::positional(&["self", "iterable"]),
            |vm, args| {
                extend(vm, args.receiver(vm), args.required(vm, 1))?;
                Ok(Value::NONE)
            },
        ),
        &NativeSpec::new(
            "insert",
            Parameters::positional(&["self", "index", "object"]),
            insert,
        ),
        &NativeSpec::new(
            "pop",
            Parameters::positional(&["self", "index"]).optional(1),
            pop,
        ),
        &NativeSpec::new("remove", Parameters::positional(&["self", "value"]), remove),
        &NativeSpec::new("index", INDEX, |vm, args| {
            let position = index_of(vm, args, items)?;
            position.ok_or_else(|| not_found(vm, args.required(vm, 1), "list"))
        }),
        &NativeSpec::new(
            "count",
            Parameters::positional(&["self", "value"]),
            |vm, args| count_item(vm, args, items),
        ),
        &NativeSpec::new("clear", Parameters::SELF, |vm, args| {
            clear(vm, args.receiver(vm))?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("copy", Parameters::SELF, |vm, args| {
            let list = args.receiver(vm);
            vm.charge_items(len(vm, list)?)?;
            let copy = joined(vm, items(vm, list), &[])?;
            try_new(vm, copy)
        }),
        &NativeSpec::new("reverse", Parameters::SELF, |vm, args| {
            let list = args.receiver(vm);
            if len(vm, list)? > 1 {
                vm.charge_items(len(vm, list)?)?;
                items_mut(vm, list)?.reverse();
            }
            Ok(Value::NONE)
        }),
        &NativeSpec::new(
            "sort",
            Parameters::positional(&["self"]).keyword_only(&["key", "reverse"]),
            sort,
        ),
        &NativeSpec::new("__reversed__", Parameters::SELF, |vm, args| {
            let list = args.receiver(vm);
            let index = len(vm, list)?;
            let state = IteratorState::ListReversed { list, index };
            vm.heap.try_alloc_iterator(state)
        }),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::LIST)?;
            let (items, is_sorting) = (Vec::new(), false);
            vm.try_alloc_as(List { items, is_sorting }, class)
        },
    )),
    can_be_base: true,
    hashable: false,
    class_methods: &[super::annotations::CLASS_GET_ITEM],
    ..TypeSpec::built_in(TypeId::LIST)
};

/// The parameters of `index` for lists and tuples.
pub const INDEX: Parameters =
    Parameters::positional(&["self", "value", "start", "stop"]).optional(2);

/// The main loop knows this one, because so many loops call it.
pub static APPEND: NativeSpec = NativeSpec::new(
    "append",
    Parameters::positional(&["self", "object"]),
    |vm, args| {
        append(vm, args.receiver(vm), args.required(vm, 1))?;
        Ok(Value::NONE)
    },
);

/// The message of the `OverflowError` for a position or a length with too many bits.
pub const TOO_LARGE: &str = "Python int too large to convert to C ssize_t";

/// Creates a list. Get large vectors with `Vm::reserve` and `try_reserve`.
pub fn try_new(vm: &Vm, items: Vec<Value>) -> Result<Value, Raised> {
    let is_sorting = false;
    vm.heap.try_alloc(List { items, is_sorting })
}

#[cfg(test)]
pub use crate::tests::new_list as new;

/// `list.append(item)`. It counts the new memory of the list.
///
/// That can ask for a collection, but the collection waits for `fold` or `maybe_collect`.
/// So values in Rust variables are still there after this function.
pub fn append(vm: &mut Vm, list: Value, item: Value) -> Result<(), Raised> {
    let object = vm.object_mut::<List>(list)?;
    if object.items.len() == object.items.capacity() {
        return append_to_full(vm, list, item);
    }
    object.is_sorting = false;
    object.items.push(item);
    Ok(())
}

#[cold]
#[inline(never)]
fn append_to_full(vm: &mut Vm, list: Value, item: Value) -> Result<(), Raised> {
    make_room(vm, list, 1)?;
    items_mut(vm, list)?.push(item);
    Ok(())
}

/// Gets memory for `more` items, and tells the heap about it.
fn make_room(vm: &mut Vm, list: Value, more: usize) -> Result<(), Raised> {
    let items = &vm.object::<List>(list)?.items;
    let capacity = items.capacity();
    let count = items.len().saturating_add(more);
    if count <= capacity {
        return Ok(());
    }
    vm.reserve(count.saturating_mul(size_of::<Value>()))?;
    let items = &mut vm
        .heap
        .get_mut::<List>(list)
        .ok_or_else(Raised::unset)?
        .items;
    vm.interrupt.reserve_storage(items, more)?;
    let growth = items.capacity().saturating_sub(capacity);
    vm.heap.grew(growth.saturating_mul(size_of::<Value>()));
    Ok(())
}

/// An empty vector with enough memory for the items of a new object.
pub fn vec_for(vm: &Vm, count: usize) -> Result<Vec<Value>, Raised> {
    vm.reserve(count.saturating_mul(size_of::<Value>()))?;
    vec_with(count)
}

/// Like [`vec_for`], for memory that is needed only for a while.
fn vec_with<T>(count: usize) -> Result<Vec<T>, Raised> {
    let mut items = Vec::new();
    let result = items.try_reserve_exact(count);
    result.map_err(|_| Raised::memory_error())?;
    Ok(items)
}

/// The items, to change them. Always use this, because a running `sort` must notice every
/// change. The list is empty then, and `CPython` does not count a call such as `clear()`
/// that leaves an empty list as it is. So do not call this for nothing.
pub fn items_mut(vm: &mut Vm, list: Value) -> Result<&mut Vec<Value>, Raised> {
    let list = vm.object_mut::<List>(list)?;
    list.is_sorting = false;
    Ok(&mut list.items)
}

/// `list.extend(iterable)`
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this. Both arguments must be roots.
pub fn extend(vm: &mut Vm, list: Value, iterable: Value) -> Result<(), Raised> {
    vm.can_collect(&[list, iterable]);
    fill(vm, list, iterable).map(drop)
}

/// Adds the items for `[*iterable]`. Like [`extend`], but with the error of a display.
pub fn extend_display(vm: &mut Vm, list: Value, iterable: Value) -> Result<(), Raised> {
    extend(vm, list, iterable).map_err(|raised| {
        let has = |method| vm.has_special(iterable, method);
        if !vm.is_error(&raised, ErrorKind::TypeError)
            || has(Special::Iter)
            || has(Special::GetItem)
        {
            return raised;
        }
        let name = vm.type_name(iterable);
        Raised::type_error(format!("Value after * must be an iterable, not {name}"))
    })
}

/// Adds all items and returns the list, which does not have to be a root here.
fn fill(vm: &mut Vm, list: Value, iterable: Value) -> Result<Value, Raised> {
    let mut iterable = iterable;
    let self_copy = iterable == list && vm.heap.get_exact::<List>(list).is_none();
    if self_copy {
        // Without a copy, a subclass that extends itself would never end. Like `CPython`, this
        // asks only the iterator for its length.
        let iterator = vm.iter_in_registers(iterable).map_err(|raised| {
            if vm.is_error(&raised, ErrorKind::TypeError) {
                return Raised::type_error("argument must be iterable");
            }
            raised
        })?;
        iterable = vm.with_roots(&[iterator], |vm| vm.list_from(iterator))?;
    }
    if let Some(count) = exact_items(vm, iterable).map(<[Value]>::len) {
        if count > 0 {
            if !self_copy {
                vm.charge_items(count)?;
            }
            make_room(vm, list, count)?;
            // Without its items, the list is not borrowed while this reads the others.
            let mut all = mem::take(items_mut(vm, list)?);
            if iterable == list {
                all.extend_from_within(..);
            } else {
                all.extend_from_slice(exact_items(vm, iterable).unwrap_or_default());
            }
            *items_mut(vm, list)? = all;
        }
        return Ok(list);
    }
    let step = |vm: &mut Vm, list, item| {
        append(vm, list, item)?;
        Ok(ControlFlow::Continue(list))
    };
    if is_built_in(vm.type_of(iterable)) && object_behind(vm, iterable).is_none() {
        return vm.fold(iterable, list, step);
    }
    vm.with_registers(2, &[list], |vm, base| {
        let iterator = vm.iter_in_registers(iterable)?;
        vm.interpreter
            .set_register(base.saturating_add(1), iterator);
        ask_for_length(vm, iterable, size_of::<Value>())?;
        add_items(vm, iterator, list)
    })
}

/// Adds the items of an iterator. Both values must be roots.
///
/// This is [`Vm::fold`] without the call of `__iter__`.
fn add_items(vm: &mut Vm, iterator: Value, list: Value) -> Result<Value, Raised> {
    vm.check_stop()?;
    vm.maybe_collect();
    while let Some(item) = vm.next_in_registers(iterator)?.into_option() {
        append(vm, list, item)?;
        vm.check_stop()?;
        vm.maybe_collect();
    }
    Ok(list)
}

/// The object that an iterator asks for its items by number, if there is one.
fn object_behind(vm: &Vm, iterator: Value) -> Option<Value> {
    match vm.heap.get::<IteratorObject>(iterator)?.state {
        IteratorState::Sequence { object, .. } | IteratorState::SequenceReversed { object, .. } => {
            Some(object)
        }
        _ => None,
    }
}

/// Calls `__len__` of an instance of a Python class, as `CPython` does before it reads all
/// items. An iterator over `__getitem__` asks its object. The result only matters if it is an
/// error. `size` is the memory for one item.
///
/// **A collection can happen inside.** The value must be a root.
pub fn ask_for_length(vm: &mut Vm, iterable: Value, size: usize) -> Result<(), Raised> {
    vm.can_collect(&[iterable]);
    let iterable = object_behind(vm, iterable).unwrap_or(iterable);
    if is_built_in(vm.type_of(iterable)) || !vm.has_special(iterable, Special::Len) {
        return Ok(());
    }
    match vm.len_in_registers(iterable) {
        Ok(length) => vm.reserve(length.saturating_mul(size)),
        Err(raised) if vm.is_error(&raised, ErrorKind::TypeError) => Ok(()),
        Err(raised) => Err(raised),
    }
}

/// The items of an exact `list` or `tuple`. No program can change how it is iterated.
pub fn exact_items(vm: &Vm, value: Value) -> Option<&[Value]> {
    let list = vm.heap.get_exact::<List>(value);
    list.map(|list| list.items.as_slice())
        .or_else(|| vm.heap.tuple_exact(value))
}

impl Vm {
    /// `list(iterable)`
    ///
    /// **A collection can happen inside.** Values that only a Rust variable holds are lost
    /// after this, except for the result. The iterable must be a root.
    pub fn list_from(&mut self, iterable: Value) -> Result<Value, Raised> {
        self.can_collect(&[iterable]);
        let list = try_new(self, Vec::new())?;
        fill(self, list, iterable)
    }
}

/// `list.__init__`, which drops the old items.
fn init(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let list = args.receiver(vm);
    clear(vm, list)?;
    if let Some(iterable) = args.get(vm, 1) {
        extend(vm, list, iterable)?;
    }
    Ok(Value::NONE)
}

/// `list.clear`, which gives the memory back.
fn clear(vm: &mut Vm, list: Value) -> Result<(), Raised> {
    if len(vm, list)? > 0 {
        *items_mut(vm, list)? = Vec::new();
    }
    Ok(())
}

/// Reads the position for `insert` and `pop`. This can run code that changes the list.
fn position_argument(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    let number = vm.index(value)?;
    let small = match vm.as_int(number) {
        Some(IntRef::Small(number)) => Some(number),
        _ => None,
    };
    small.ok_or_else(|| Raised::new(ErrorKind::OverflowError, TOO_LARGE))
}

/// `list.insert`. A position outside of the list stands for one of its ends.
fn insert(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let list = args.receiver(vm);
    let position = position_argument(vm, args.required(vm, 1))?;
    make_room(vm, list, 1)?;
    let item = args.required(vm, 2);
    let items = items_mut(vm, list)?;
    let position = slice::from_front(position, items.len()).min(items.len());
    items.insert(position, item);
    Ok(Value::NONE)
}

/// `list.pop`
fn pop(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let list = args.receiver(vm);
    let position = match args.get(vm, 1) {
        Some(position) => position_argument(vm, position)?,
        None => -1,
    };
    if len(vm, list)? == 0 {
        return Err(index_error("pop from empty list"));
    }
    let items = items_mut(vm, list)?;
    if position == -1
        && let Some(item) = items.pop()
    {
        return Ok(item);
    }
    let distance = usize::try_from(position.unsigned_abs()).unwrap_or(usize::MAX);
    let index = if position < 0 {
        items.len().checked_sub(distance)
    } else {
        Some(distance)
    };
    match index {
        Some(index) if index < items.len() => Ok(items.remove(index)),
        _ => Err(index_error("pop index out of range")),
    }
}

#[cold]
fn index_error(message: &str) -> Raised {
    Raised::new(ErrorKind::IndexError, message)
}

/// `list.remove`
fn remove(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let list = args.receiver(vm);
    let position = find(vm, list, args.required(vm, 1), 0..usize::MAX, items)?;
    let position = position.ok_or_else(|| Raised::value_error("list.remove(x): x not in list"))?;
    // The last comparison can have made the list shorter.
    if position < len(vm, list)? {
        items_mut(vm, list)?.remove(position);
    }
    Ok(Value::NONE)
}

/// An item and its key. The key comes first.
type Pair = (Value, Value);

/// Sorting.
impl Vm {
    /// Sorts items like `sorted`. Equal items keep their order, also with `reverse`.
    ///
    /// `<` can give any answers. If they make no sense, the order makes none either, but no
    /// item gets lost.
    ///
    /// **A collection can happen inside.** Values that only a Rust variable holds are lost
    /// after this, except for the result.
    pub fn sort(
        &mut self,
        mut items: Vec<Value>,
        key: Option<Value>,
        reverse: bool,
    ) -> Result<Vec<Value>, Raised> {
        if cfg!(debug_assertions) {
            self.can_collect_with(key.as_slice(), &items);
        }
        if key.is_none() {
            self.charge_items(items.len())?;
        }
        if key.is_none() && sort_items(self, &mut items, reverse) {
            return Ok(items);
        }
        let items = try_new(self, items)?;
        sort_hidden(self, items, key, reverse)
    }
}

/// Restores `list`'s items from `hidden` if `sort_hidden` unwinds on a host output panic.
struct SortRestore<'a> {
    vm: &'a mut Vm,
    list: Value,
    hidden: Value,
    done: bool,
}

impl Drop for SortRestore<'_> {
    fn drop(&mut self) {
        if !self.done
            && let Ok(hidden) = items_mut(self.vm, self.hidden)
        {
            let all = mem::take(hidden);
            if let Ok(object) = self.vm.object_mut::<List>(self.list) {
                object.is_sorting = false;
                let discarded = object.items.capacity();
                object.items = all;
                self.vm
                    .interrupt()
                    .release_memory(discarded.saturating_mul(size_of::<Value>()));
            }
        }
    }
}

/// `list.sort`. The list is empty while other code can see it.
fn sort(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let list = args.receiver(vm);
    let key = args.get(vm, 1).filter(|&key| key != Value::NONE);
    let reverse = match args.get(vm, 2) {
        Some(reverse) => vm.truth(reverse)?,
        None => false,
    };
    if key.is_none() {
        vm.charge_items(len(vm, list)?)?;
    }
    let object = vm.object_mut::<List>(list)?;
    if object.items.is_empty() {
        return Ok(Value::NONE);
    }
    let mut all = mem::take(&mut object.items);
    if key.is_none() && sort_items(vm, &mut all, reverse) {
        vm.object_mut::<List>(list)?.items = all;
        return Ok(Value::NONE);
    }
    let hidden = match try_new(vm, Vec::new()) {
        Ok(hidden) => hidden,
        Err(error) => {
            vm.object_mut::<List>(list)?.items = all;
            return Err(error);
        }
    };
    // Transfer the already charged buffer. Keep it until the sort succeeds,
    // including across callbacks and collections.
    vm.object_mut::<List>(hidden)?.items = all;
    vm.object_mut::<List>(list)?.is_sorting = true;
    let mut restore = SortRestore {
        vm,
        list,
        hidden,
        done: false,
    };
    let result = sort_hidden(restore.vm, hidden, key, reverse);
    restore.done = true;
    drop(restore);
    // No collection has happened since the end of the sort, so `hidden` is still there.
    let mut all = mem::take(items_mut(vm, hidden)?);
    let result = result.map(|sorted| {
        all.copy_from_slice(&sorted);
        Value::NONE
    });
    let object = vm.object_mut::<List>(list)?;
    let was_changed = !mem::take(&mut object.is_sorting);
    let discarded = object.items.capacity();
    object.items = all;
    vm.interrupt()
        .release_memory(discarded.saturating_mul(size_of::<Value>()));
    if was_changed && result.is_ok() {
        return Err(Raised::value_error("list modified during sort"));
    }
    result
}

/// Sorts the items of a list that no program can see, and leaves them there. The list is a
/// root during this, so the pairs in Rust variables stay alive.
fn sort_hidden(
    vm: &mut Vm,
    hidden: Value,
    key: Option<Value>,
    reverse: bool,
) -> Result<Vec<Value>, Raised> {
    let Some(key) = key else {
        return vm.with_roots(&[hidden], |vm| sort_pairs(vm, hidden, hidden, reverse));
    };
    let count = len(vm, hidden)?;
    let keys = try_new(vm, vec_for(vm, count)?)?;
    vm.with_roots(&[hidden, keys, key], |vm| {
        for index in 0..count {
            vm.check_stop()?;
            vm.charge_step()?;
            vm.maybe_collect();
            let item = items(vm, hidden).get(index).copied();
            let result =
                vm.call_values(key, None, &[item.unwrap_or(Value::NONE)], Keywords::None)?;
            items_mut(vm, keys)?.push(result);
        }
        sort_pairs(vm, keys, hidden, reverse)
    })
}

/// Returns the items in the order of their keys. Both lists must be roots.
fn sort_pairs(
    vm: &mut Vm,
    keys: Value,
    hidden: Value,
    reverse: bool,
) -> Result<Vec<Value>, Raised> {
    let (keys, all) = (items(vm, keys), items(vm, hidden));
    let mut pairs: Vec<Pair> = vec_with(all.len())?;
    pairs.extend(keys.iter().copied().zip(all.iter().copied()));
    if !sort_known_pairs(vm, &mut pairs, reverse) {
        // Equal items must keep their order after the second change of direction.
        if reverse {
            pairs.reverse();
        }
        merge_sort(vm, &mut pairs)?;
        if reverse {
            pairs.reverse();
        }
    }
    let mut sorted = vec_for(vm, pairs.len())?;
    sorted.extend(pairs.iter().map(|&(_, item)| item));
    Ok(sorted)
}

/// Sorts items that are all small integers, or all exact strings, in place with Rust's
/// standard sort. Returns `false` for other items.
///
/// Small integers keep their own copy of the standard sort so random integer lists do not
/// pay a per-comparison kind branch. A stop request waits for the end of this sort.
fn sort_items(vm: &Vm, items: &mut [Value], reverse: bool) -> bool {
    if items.len() < 2 {
        return true;
    }
    let are_numbers = items.iter().all(|item| item.as_small_int().is_some());
    if !are_numbers && !items.iter().all(|&item| vm.heap.str_exact(item).is_some()) {
        return false;
    }
    if reverse {
        items.reverse();
    }
    if are_numbers {
        items.sort_by_key(|item| item.as_small_int().unwrap_or_default());
    } else {
        let heap = &vm.heap;
        items.sort_by(|&left, &right| {
            let left = heap.str_exact(left).map_or("", Str::as_str);
            let right = heap.str_exact(right).map_or("", Str::as_str);
            left.cmp(right)
        });
    }
    if reverse {
        items.reverse();
    }
    true
}

/// Sorts `(key, item)` pairs whose keys are all small integers, or all exact strings,
/// with one copy of Rust's standard sort over `[Pair]`. Returns `false` for other keys.
///
/// A stop request waits for the end of this sort.
fn sort_known_pairs(vm: &Vm, pairs: &mut [Pair], reverse: bool) -> bool {
    if pairs.len() < 2 {
        return true;
    }
    let are_numbers = pairs.iter().all(|&(key, _)| key.as_small_int().is_some());
    if !are_numbers
        && !pairs
            .iter()
            .all(|&(key, _)| vm.heap.str_exact(key).is_some())
    {
        return false;
    }
    if reverse {
        pairs.reverse();
    }
    let heap = &vm.heap;
    pairs.sort_by(|&(left, _), &(right, _)| {
        if are_numbers {
            left.as_small_int()
                .unwrap_or_default()
                .cmp(&right.as_small_int().unwrap_or_default())
        } else {
            let left = heap.str_exact(left).map_or("", Str::as_str);
            let right = heap.str_exact(right).map_or("", Str::as_str);
            left.cmp(right)
        }
    });
    if reverse {
        pairs.reverse();
    }
    true
}

/// Whether the key of `left` is smaller. A collection can happen before the comparison.
fn is_less(vm: &mut Vm, left: Pair, right: Pair) -> Result<bool, Raised> {
    vm.check_stop()?;
    vm.maybe_collect();
    vm.less(left.0, right.0)
}

/// Returns the pair at a position inside of the list.
fn pair_at(pairs: &[Pair], index: usize) -> Pair {
    let pair = pairs.get(index).copied();
    pair.unwrap_or((Value::NONE, Value::NONE))
}

/// A stable merge sort that accepts any answers of `<`.
///
/// It finds and extends sorted runs like `CPython`. So up to 63 items, it asks for the same
/// comparisons in the same order. Longer lists differ, because `CPython` can skip
/// comparisons when it merges two runs.
///
/// After an error, `pairs` can have some pairs twice and miss others.
fn merge_sort(vm: &mut Vm, pairs: &mut [Pair]) -> Result<(), Raised> {
    let min_run = min_run(pairs.len());
    let mut spare = Vec::new();
    let mut runs: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    while start < pairs.len() {
        vm.check_stop()?;
        let mut end = find_run(vm, pairs, start)?;
        let goal = start.saturating_add(min_run).min(pairs.len());
        if end < goal {
            extend_run(vm, pairs, start, end..goal)?;
            end = goal;
        }
        runs.push(start..end);
        start = end;
        // Each run stays at least twice as long as the next one. So there are few runs, and
        // each item takes part in few merges.
        let is_last = start == pairs.len();
        while let [.., left, right] = runs.as_slice()
            && (is_last || left.len() / 2 < right.len())
        {
            vm.check_stop()?;
            let (left, right) = (left.clone(), right.clone());
            merge(vm, pairs, left.start..right.end, left.end, &mut spare)?;
            runs.truncate(runs.len().saturating_sub(2));
            runs.push(left.start..right.end);
        }
    }
    Ok(())
}

/// Shorter runs are extended to this length. It is between 32 and 64, and makes the number
/// of runs a power of two or a bit less.
const fn min_run(mut count: usize) -> usize {
    let mut has_rest = false;
    while count >= 64 {
        has_rest = has_rest || count % 2 == 1;
        count /= 2;
    }
    if has_rest {
        count.saturating_add(1)
    } else {
        count
    }
}

/// Returns the end of the sorted run that starts at `start`. Turns a run around if each
/// item is smaller than the one before it.
fn find_run(vm: &mut Vm, pairs: &mut [Pair], start: usize) -> Result<usize, Raised> {
    let mut last = start;
    let mut is_descending = None;
    loop {
        let next = last.saturating_add(1);
        if next >= pairs.len() {
            break;
        }
        let is_smaller = is_less(vm, pair_at(pairs, next), pair_at(pairs, last))?;
        if *is_descending.get_or_insert(is_smaller) != is_smaller {
            break;
        }
        last = next;
    }
    let end = last.saturating_add(1);
    if is_descending == Some(true)
        && let Some(run) = pairs.get_mut(start..end)
    {
        run.reverse();
    }
    Ok(end)
}

/// Inserts the pairs in `more` into the run before them, which starts at `start`.
fn extend_run(
    vm: &mut Vm,
    pairs: &mut [Pair],
    start: usize,
    more: Range<usize>,
) -> Result<(), Raised> {
    for next in more {
        let pair = pair_at(pairs, next);
        let (mut low, mut high) = (start, next);
        while low < high {
            let middle = low.midpoint(high);
            if is_less(vm, pair, pair_at(pairs, middle))? {
                high = middle;
            } else {
                low = middle.saturating_add(1);
            }
        }
        if let Some(part) = pairs.get_mut(low..=next) {
            part.rotate_right(1);
        }
    }
    Ok(())
}

/// Merges two sorted runs. Together they are `range`, and the second one starts at `middle`.
fn merge(
    vm: &mut Vm,
    pairs: &mut [Pair],
    range: Range<usize>,
    middle: usize,
    spare: &mut Vec<Pair>,
) -> Result<(), Raised> {
    let last = middle.saturating_sub(1);
    if !is_less(vm, pair_at(pairs, middle), pair_at(pairs, last))? {
        // They are in order already.
        return Ok(());
    }
    let first_run = pairs.get(range.start..middle).unwrap_or_default();
    spare.clear();
    let result = spare.try_reserve(first_run.len());
    result.map_err(|_| Raised::memory_error())?;
    spare.extend_from_slice(first_run);
    let (mut left, mut right) = (0, middle);
    for target in range.clone() {
        let Some(&left_pair) = spare.get(left) else {
            // The rest of the second run is in its place.
            break;
        };
        let takes_right = right < range.end && is_less(vm, pair_at(pairs, right), left_pair)?;
        let pair = if takes_right {
            let pair = pair_at(pairs, right);
            right = right.saturating_add(1);
            pair
        } else {
            left = left.saturating_add(1);
            left_pair
        };
        if let Some(place) = pairs.get_mut(target) {
            *place = pair;
        }
    }
    Ok(())
}

/// Reads the items of a value whose type the caller has checked.
pub type ReadItems = fn(&Vm, Value) -> &[Value];

pub fn items(vm: &Vm, list: Value) -> &[Value] {
    vm.heap
        .get::<List>(list)
        .map_or(&[], |list| list.items.as_slice())
}

/// Whether two items are equal, if no program can change the answer. `None` means that only
/// [`Vm::equal`] knows it.
#[inline]
fn are_equal(vm: &Vm, left: Value, right: Value) -> Option<bool> {
    if left == right {
        return Some(true);
    }
    if left.as_small_int().is_some() && right.as_small_int().is_some() {
        return Some(false);
    }
    let (left, right) = (vm.heap.str_exact(left)?, vm.heap.str_exact(right)?);
    Some(left.as_str() == right.as_str())
}

/// Compares two lists or two tuples: the first items that differ decide.
///
/// The comparison of two items can change a list, so this reads each item again.
///
/// **A collection can happen inside.** `left` and `right` must be roots.
pub fn compare_items(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
    items: ReadItems,
) -> Result<bool, Raised> {
    vm.can_collect(&[left, right]);
    let pair = |vm: &Vm, index: usize| {
        let left = items(vm, left).get(index)?;
        Some((*left, *items(vm, right).get(index)?))
    };
    let mut index = 0_usize;
    while let Some((left_item, right_item)) = pair(vm, index) {
        vm.check_stop()?;
        vm.charge_step()?;
        let is_equal = match are_equal(vm, left_item, right_item) {
            Some(is_equal) => is_equal,
            None => vm.equal(left_item, right_item)?,
        };
        if !is_equal {
            // The comparison can have removed or replaced the items.
            let Some((left_item, right_item)) = pair(vm, index) else {
                break;
            };
            return match op {
                Comparison::Eq => Ok(false),
                Comparison::Ne => Ok(true),
                _ => {
                    let answer = vm.compare(op, left_item, right_item)?;
                    vm.truth(answer)
                }
            };
        }
        // The next items are read after this, so they need no roots.
        vm.maybe_collect();
        index = index.saturating_add(1);
    }
    let order = items(vm, left).len().cmp(&items(vm, right).len());
    Ok(op.accepts(order))
}

/// Looks for a small integer or a string in a few items of the same type, which is the most
/// common search. Returns `None` if this needs [`contains_item`]. `Vm::contains` calls it first.
#[inline]
pub fn contains_simple(vm: &Vm, items: &[Value], item: Value) -> Option<bool> {
    if items.len() > 64 {
        return None;
    }
    if item.as_small_int().is_some() {
        for &candidate in items {
            if candidate == item {
                return Some(true);
            }
            candidate.as_small_int()?;
        }
        return Some(false);
    }
    contains_text(vm, items, item)
}

fn contains_text(vm: &Vm, items: &[Value], item: Value) -> Option<bool> {
    let text = vm.heap.str_exact(item)?.as_str();
    for &candidate in items {
        if candidate == item || vm.heap.str_exact(candidate)?.as_str() == text {
            return Some(true);
        }
    }
    Some(false)
}

/// `item in container` for a list or a tuple.
///
/// **A collection can happen inside.** `container` and `item` must be roots.
#[inline(never)]
pub fn contains_item(
    vm: &mut Vm,
    container: Value,
    item: Value,
    items: ReadItems,
) -> Result<bool, Raised> {
    find(vm, container, item, 0..usize::MAX, items).map(|position| position.is_some())
}

/// Returns the position of the first item in `range` that is equal to `item`. The range can
/// end after the last item.
///
/// **A collection can happen inside.** `container` and `item` must be roots.
fn find(
    vm: &mut Vm,
    container: Value,
    item: Value,
    range: Range<usize>,
    items: ReadItems,
) -> Result<Option<usize>, Raised> {
    /// After so many items, this looks for a request to stop.
    const PART: usize = 4096;

    vm.can_collect(&[container, item]);
    let mut index = range.start;
    loop {
        vm.check_stop()?;
        vm.maybe_collect();
        // The last comparison can have changed a list, so this gets its items again.
        let all = items(vm, container);
        let part = all.get(index..range.end.min(all.len())).unwrap_or_default();
        if vm.step_limit.is_some() {
            let Some(&candidate) = part.first() else {
                return Ok(None);
            };
            vm.charge_step()?;
            if vm.equal(candidate, item)? {
                return Ok(Some(index));
            }
            index = index.saturating_add(1);
            continue;
        }
        let mut unknown = None;
        for &candidate in part.iter().take(PART) {
            match are_equal(vm, candidate, item) {
                Some(true) => return Ok(Some(index)),
                Some(false) => index = index.saturating_add(1),
                None => {
                    unknown = Some(candidate);
                    break;
                }
            }
        }
        if let Some(candidate) = unknown {
            if vm.equal(candidate, item)? {
                return Ok(Some(index));
            }
            index = index.saturating_add(1);
        } else if part.len() <= PART {
            return Ok(None);
        }
    }
}

/// `count` of a list or a tuple.
pub fn count_item(vm: &mut Vm, args: Args, items: ReadItems) -> Result<Value, Raised> {
    let (container, item) = (args.receiver(vm), args.required(vm, 1));
    let mut count = 0_usize;
    let mut start = 0_usize;
    while let Some(position) = find(vm, container, item, start..usize::MAX, items)? {
        count = count.saturating_add(1);
        start = position.saturating_add(1);
    }
    vm.try_int(count)
}

/// `index` of a list or a tuple, with the parameters [`INDEX`]. Returns `None` if the item
/// is not there, because each type has its own message.
pub fn index_of(vm: &mut Vm, args: Args, items: ReadItems) -> Result<Option<Value>, Raised> {
    let (container, item) = (args.receiver(vm), args.required(vm, 1));
    let start = index_bound(vm, args.get(vm, 2), 0)?;
    let stop = index_bound(vm, args.get(vm, 3), i64::MAX)?;
    let length = items(vm, container).len();
    let range = slice::from_front(start, length)..slice::from_front(stop, length);
    let position = find(vm, container, item, range, items)?;
    position.map(|position| vm.try_int(position)).transpose()
}

/// Reads a bound for `index`. Unlike in a slice, it cannot be `None`.
fn index_bound(vm: &mut Vm, value: Option<Value>, missing: i64) -> Result<i64, Raised> {
    match value {
        None => Ok(missing),
        Some(value) if slice::is_index(vm, value) => vm.index_clamped(value),
        Some(_) => Err(Raised::type_error(
            "slice indices must be integers or have an __index__ method",
        )),
    }
}

/// The error of `index` in a list or a range.
#[cold]
pub fn not_found(vm: &mut Vm, item: Value, kind: &str) -> Raised {
    match vm.repr(item) {
        Ok(text) => {
            let text = vm.heap.str(text).map_or("", |text| text.as_str());
            Raised::value_error(format!("{text} is not in {kind}"))
        }
        Err(raised) => raised,
    }
}

/// `left + right`, for lists and tuples.
pub fn joined(vm: &Vm, left: &[Value], right: &[Value]) -> Result<Vec<Value>, Raised> {
    let mut all = vec_for(vm, left.len().saturating_add(right.len()))?;
    all.extend_from_slice(left);
    all.extend_from_slice(right);
    Ok(all)
}

/// `items * count`, for lists and tuples.
pub fn repeated(
    vm: &mut Vm,
    value: Value,
    count: isize,
    read: ReadItems,
) -> Result<Vec<Value>, Raised> {
    let items = read(vm, value);
    let count = slice::repetitions(vm, (items.len(), size_of_val(items)), count, None)?;
    vm.charge_items(items.len().saturating_mul(count))?;
    let items = read(vm, value);
    let mut all = vec_for(vm, items.len().saturating_mul(count))?;
    if let &[item] = items {
        all.resize(count, item);
    } else {
        for _ in 0..count {
            all.extend_from_slice(items);
        }
    }
    Ok(all)
}

/// Writes the items of a list or a tuple with commas in between.
pub fn write_items(
    vm: &mut Vm,
    text: &mut TextBuilder,
    container: Value,
    items: ReadItems,
) -> Result<(), Raised> {
    let mut index = 0_usize;
    while let Some(&item) = items(vm, container).get(index) {
        vm.check_stop()?;
        vm.charge_step()?;
        if index > 0 {
            text.push(vm, ", ")?;
        }
        text.push_repr(vm, item)?;
        index = index.saturating_add(1);
    }
    Ok(())
}

pub fn len(vm: &Vm, value: Value) -> Result<usize, Raised> {
    Ok(vm.object::<List>(value)?.items.len())
}

pub fn iter(vm: &Vm, list: Value) -> Result<Value, Raised> {
    let state = IteratorState::List { list, index: 0 };
    vm.heap.try_alloc_iterator(state)
}

/// **A collection can happen inside.** Both operands must be roots.
pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    vm.can_collect(&[left, right]);
    if !(vm.heap.get::<List>(left).is_some() && vm.heap.get::<List>(right).is_some()) {
        return Ok(MaybeBool::NONE);
    }
    let has_other_length = len(vm, left)? != len(vm, right)?;
    match op {
        Comparison::Eq if has_other_length => Ok(MaybeBool::FALSE),
        Comparison::Ne if has_other_length => Ok(MaybeBool::TRUE),
        _ => compare_items(vm, op, left, right, items).map(MaybeBool::some),
    }
}

/// Returns [`MaybeValue::NONE`] where `CPython` does not support the operands either.
pub fn binary(vm: &mut Vm, op: Operator, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let is_own = |vm: &Vm, value| vm.heap.get::<List>(value).is_some();
    let all = match op {
        Operator::Add if is_own(vm, left) && is_own(vm, right) => {
            vm.charge_items(len(vm, left)?.saturating_add(len(vm, right)?))?;
            joined(vm, items(vm, left), items(vm, right))?
        }
        Operator::Mul => {
            let (list, number) = if is_own(vm, left) {
                (left, right)
            } else {
                (right, left)
            };
            if !is_own(vm, list) {
                return Ok(MaybeValue::NONE);
            }
            let Some(count) = vm.repeat_count(number)? else {
                return Ok(MaybeValue::NONE);
            };
            repeated(vm, list, count, items)?
        }
        _ => return Ok(MaybeValue::NONE),
    };
    Ok(MaybeValue::some(try_new(vm, all)?))
}

/// `list * count`, returning a plain `list`.
pub fn repeat_value(vm: &mut Vm, list: Value, count: isize) -> Result<Value, Raised> {
    repeated(vm, list, count, items).and_then(|all| try_new(vm, all))
}

/// Changes the list itself, for `+=` and `*=`.
///
/// **A collection can happen inside `+=`.** Both operands must be roots.
pub fn in_place(
    vm: &mut Vm,
    op: Operator,
    list: Value,
    other: Value,
) -> Result<MaybeValue, Raised> {
    vm.can_collect(&[list, other]);
    match op {
        Operator::Add => extend(vm, list, other)?,
        Operator::Mul => {
            let Some(count) = vm.repeat_count(other)? else {
                return Ok(MaybeValue::NONE);
            };
            repeat(vm, list, count)?;
        }
        _ => return Ok(MaybeValue::NONE),
    }
    Ok(MaybeValue::some(list))
}

/// `list *= count`
fn repeat(vm: &mut Vm, list: Value, count: isize) -> Result<(), Raised> {
    let old = items(vm, list);
    let length = old.len();
    let count = slice::repetitions(vm, (length, size_of_val(old)), count, None)?;
    if count == 0 {
        return clear(vm, list);
    }
    let more = count.saturating_sub(1);
    vm.charge_items(length.saturating_mul(more))?;
    make_room(vm, list, length.saturating_mul(more))?;
    let items = items_mut(vm, list)?;
    if let &[item] = items.as_slice() {
        items.resize(count, item);
    } else {
        for _ in 0..more {
            items.extend_from_within(..length);
        }
    }
    Ok(())
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

pub fn write_repr(vm: &mut Vm, text: &mut TextBuilder, list: Value) -> Result<(), Raised> {
    // An item can empty the list while it is shown. This is not so for other collections.
    if items(vm, list).is_empty() {
        return text.push(vm, "[]");
    }
    if !vm.enter_repr(list)? {
        return text.push(vm, "[...]");
    }
    let result = text
        .push(vm, "[")
        .and_then(|()| write_items(vm, text, list, items))
        .and_then(|()| text.push(vm, "]"));
    vm.leave_repr(list);
    result
}

/// **A collection can happen inside.** Both values must be roots.
pub fn contains(vm: &mut Vm, list: Value, item: Value) -> Result<bool, Raised> {
    vm.can_collect(&[list, item]);
    contains_item(vm, list, item, items)
}

const READ: Sequence = Sequence {
    kind: "list",
    out_of_range: "list index out of range",
    len,
};

/// `CPython` has another message for changes, also for `del`.
const CHANGE: Sequence = Sequence {
    out_of_range: "list assignment index out of range",
    ..READ
};

pub fn get_item(vm: &mut Vm, list: Value, key: Value) -> Result<Value, Raised> {
    if slice::is_slice(vm, key) {
        // Reading the slice can change the list, so its length comes after that.
        let bounds = slice::bounds(vm, key)?;
        let indices = bounds.indices(len(vm, list)?);
        vm.charge_items(indices.count)?;
        let part = indices.copy(vm, items(vm, list))?;
        return try_new(vm, part);
    }
    let position = slice::item_position(vm, list, key, &READ)?;
    let item = items(vm, list).get(position).copied();
    Ok(item.unwrap_or(Value::NONE))
}

/// **A collection can happen inside.** All values must be roots.
pub fn set_item(vm: &mut Vm, list: Value, key: Value, item: Value) -> Result<(), Raised> {
    vm.can_collect(&[list, key, item]);
    if slice::is_slice(vm, key) {
        return set_slice(vm, list, key, item);
    }
    let position = slice::item_position(vm, list, key, &CHANGE)?;
    if let Some(place) = items_mut(vm, list)?.get_mut(position) {
        *place = item;
    }
    Ok(())
}

pub fn delete_item(vm: &mut Vm, list: Value, key: Value) -> Result<(), Raised> {
    if slice::is_slice(vm, key) {
        return delete_slice(vm, list, key);
    }
    // The position is inside the list, so this does not panic.
    let position = slice::item_position(vm, list, key, &CHANGE)?;
    items_mut(vm, list)?.remove(position);
    Ok(())
}

/// `list[start:stop:step] = iterable`
fn set_slice(vm: &mut Vm, list: Value, key: Value, iterable: Value) -> Result<(), Raised> {
    let bounds = slice::bounds(vm, key)?;
    let new = read_new_items(vm, iterable)?;
    // Both steps before this can have changed the list.
    let indices = bounds.indices(len(vm, list)?);
    if indices.step == 1 {
        let old = indices.range().unwrap_or_default();
        return replace(vm, list, old, &new);
    }
    let (given, count) = (new.len(), indices.count);
    if given != count {
        return Err(Raised::value_error(format!(
            "attempt to assign sequence of size {given} to extended slice of size {count}"
        )));
    }
    if count == 0 {
        return Ok(());
    }
    let items = items_mut(vm, list)?;
    for (position, &item) in indices.positions().zip(&new) {
        if let Some(place) = items.get_mut(position) {
            *place = item;
        }
    }
    Ok(())
}

/// The items to put into a slice. This is a copy, so `x[::-1] = x` works.
///
/// **A collection can happen inside.** Values that only a Rust variable holds are lost after
/// this, also those that the caller still needs. `iterable` must be a root. Only Rust holds
/// the items of the result, so put them into a list before the next collection.
fn read_new_items(vm: &mut Vm, iterable: Value) -> Result<Vec<Value>, Raised> {
    vm.can_collect(&[iterable]);
    if let Some(items) = exact_items(vm, iterable) {
        vm.charge_items(items.len())?;
        return joined(vm, exact_items(vm, iterable).unwrap_or_default(), &[]);
    }
    let iterator = vm.iter_in_registers(iterable).map_err(|raised| {
        if vm.is_error(&raised, ErrorKind::TypeError) {
            return Raised::type_error("must assign iterable to extended slice");
        }
        raised
    })?;
    // This has its own message, so it is not `extend`.
    let list = vm.with_roots(&[iterator], |vm| vm.list_from(iterator))?;
    let items = mem::take(items_mut(vm, list)?);
    vm.interrupt()
        .release_memory(items.capacity().saturating_mul(size_of::<Value>()));
    Ok(items)
}

/// Puts new items in the place of the old ones in `range`, which is inside of the list.
fn replace(vm: &mut Vm, list: Value, range: Range<usize>, new: &[Value]) -> Result<(), Raised> {
    if range.is_empty() && new.is_empty() {
        return Ok(());
    }
    let more = new.len().saturating_sub(range.len());
    make_room(vm, list, more)?;
    let items = items_mut(vm, list)?;
    items.splice(range, new.iter().copied());
    Ok(())
}

/// `del list[start:stop:step]`
fn delete_slice(vm: &mut Vm, list: Value, key: Value) -> Result<(), Raised> {
    let bounds = slice::bounds(vm, key)?;
    let indices = bounds.indices(len(vm, list)?);
    vm.charge_items(indices.count)?;
    if indices.step == 1 {
        let old = indices.range().unwrap_or_default();
        return replace(vm, list, old, &[]);
    }
    // The direction does not matter for deleting.
    let Some(first) = indices.positions().min() else {
        return Ok(());
    };
    let (mut index, mut next, mut left) = (0_usize, first, indices.count);
    items_mut(vm, list)?.retain(|_| {
        let is_chosen = index == next && left > 0;
        index = index.saturating_add(1);
        if is_chosen {
            next = next.saturating_add(indices.step.unsigned_abs());
            left = left.saturating_sub(1);
        }
        !is_chosen
    });
    Ok(())
}

/// The next item of an iterator over a list, or `None` at the end.
pub fn step(vm: &mut Vm, iterator: Value) -> Result<Option<Value>, Raised> {
    let (list, index, next) = match *iterators::state(vm, iterator)? {
        IteratorState::List { list, index } => {
            let next = index.saturating_add(1);
            (list, index, IteratorState::List { list, index: next })
        }
        // The index is one more than the position.
        IteratorState::ListReversed { list, index } => {
            let Some(index) = index.checked_sub(1) else {
                return iterators::end(vm, iterator);
            };
            (list, index, IteratorState::ListReversed { list, index })
        }
        _ => return Ok(None),
    };
    let Some(&item) = items(vm, list).get(index) else {
        return iterators::end(vm, iterator);
    };
    iterators::advance(vm, iterator, next)?;
    Ok(Some(item))
}
