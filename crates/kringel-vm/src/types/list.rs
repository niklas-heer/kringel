//! `list`.

use std::mem;
use std::ops::{ControlFlow, Range};

use crate::error::{ErrorKind, Raised};
use crate::heap::{IteratorState, List, Str, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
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
            let copy = joined(vm, items(vm, args.receiver(vm)), &[])?;
            Ok(new(vm, copy))
        }),
        &NativeSpec::new("reverse", Parameters::SELF, |vm, args| {
            let list = args.receiver(vm);
            if len(vm, list)? > 1 {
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
            Ok(vm.heap.alloc_iterator(state))
        }),
    ],
    // `__init__` reads the arguments.
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, args| {
            let class = args.class(vm, TypeId::LIST)?;
            let (items, is_sorting) = (Vec::new(), false);
            Ok(vm.alloc_as(List { items, is_sorting }, class))
        },
    )),
    can_be_base: true,
    hashable: false,
    missing: "__class_getitem__",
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
pub fn new(vm: &Vm, items: Vec<Value>) -> Value {
    let is_sorting = false;
    vm.heap.alloc(List { items, is_sorting })
}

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
    let count = len(vm, list)?.saturating_add(more);
    vm.reserve(count.saturating_mul(size_of::<Value>()))?;
    let result = vm.change(list, |list: &mut List| list.items.try_reserve(more))?;
    result.map_err(|_| Raised::memory_error())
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
    fill(vm, list, iterable).map(drop)
}

/// Adds the items for `[*iterable]`. Like [`extend`], but with the error of a display.
pub fn extend_display(vm: &mut Vm, list: Value, iterable: Value) -> Result<(), Raised> {
    extend(vm, list, iterable).map_err(|raised| {
        let has = |method| vm.has_special(iterable, method);
        if !raised.is(ErrorKind::TypeError) || has(Special::Iter) || has(Special::GetItem) {
            return raised;
        }
        let name = vm.type_name(iterable);
        Raised::type_error(format!("Value after * must be an iterable, not {name}"))
    })
}

/// Adds all items and returns the list, which does not have to be a root here.
fn fill(vm: &mut Vm, list: Value, iterable: Value) -> Result<Value, Raised> {
    let mut iterable = iterable;
    if iterable == list && vm.heap.get_exact::<List>(list).is_none() {
        // Without a copy, a subclass that extends itself would never end.
        iterable = vm.list_from(iterable)?;
    }
    if let Some(count) = exact_items(vm, iterable).map(<[Value]>::len) {
        if count > 0 {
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
<<<<<<< crates/kringel-vm/src/types/list.rs
    if is_built_in(vm.type_of(iterable)) {
=======
    if is_built_in(vm.type_of(iterable)) || !vm.has_special(iterable, Special::Len) {
>>>>>>> /private/tmp/kringel-task-17/new.tmp
        return vm.fold(iterable, list, step);
    }
    let iterator = vm.iter(iterable)?;
    vm.with_roots(&[iterator, list], |vm| {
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

/// Calls `__len__` of an instance of a Python class, as `CPython` does before it reads all
/// items. The result only matters if it is an error. `size` is the memory for one item.
///
/// **A collection can happen inside.** The value must be a root.
pub fn ask_for_length(vm: &mut Vm, iterable: Value, size: usize) -> Result<(), Raised> {
    if is_built_in(vm.type_of(iterable)) || !vm.has_special(iterable, Special::Len) {
        return Ok(());
    }
    match vm.len_in_registers(iterable) {
        Ok(length) => vm.reserve(length.saturating_mul(size)),
        Err(raised) if raised.is(ErrorKind::TypeError) => Ok(()),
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
        let list = new(self, Vec::new());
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
        if key.is_none() && sort_items(self, &mut items, reverse)? {
            return Ok(items);
        }
        let items = new(self, items);
        sort_hidden(self, items, key, reverse)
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
    let object = vm.object_mut::<List>(list)?;
    if object.items.is_empty() {
        return Ok(Value::NONE);
    }
    let mut all = mem::take(&mut object.items);
    if key.is_none() {
        match sort_items(vm, &mut all, reverse) {
            Ok(true) => {
                vm.object_mut::<List>(list)?.items = all;
                return Ok(Value::NONE);
            }
            Ok(false) => {}
            Err(raised) => {
                vm.object_mut::<List>(list)?.items = all;
                return Err(raised);
            }
        }
    }
    vm.object_mut::<List>(list)?.is_sorting = true;
    let hidden = new(vm, all);
    let result = sort_hidden(vm, hidden, key, reverse);
    // No collection has happened since the end of the sort, so `hidden` is still there.
    let (all, result) = match result {
        Ok(sorted) => (sorted, Ok(Value::NONE)),
        Err(raised) => (mem::take(items_mut(vm, hidden)?), Err(raised)),
    };
    let object = vm.object_mut::<List>(list)?;
    let was_changed = !mem::take(&mut object.is_sorting);
    object.items = all;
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
    let keys = new(vm, vec_for(vm, count)?);
    vm.with_roots(&[hidden, keys, key], |vm| {
        for index in 0..count {
            vm.check_stop()?;
            vm.maybe_collect();
            let item = items(vm, hidden).get(index).copied();
            let result = vm.call(key, &[item.unwrap_or(Value::NONE)])?;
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
    if pairs.len() >= 2 {
        if pairs.iter().all(|&(key, _)| key.as_small_int().is_some()) {
            sort_pure(vm, &mut pairs, reverse, |pair| {
                pair.0.as_small_int().unwrap_or_default()
            })?;
        } else if pairs
            .iter()
            .all(|&(key, _)| vm.heap.str_exact(key).is_some())
        {
            let heap = &vm.heap;
            sort_pure(vm, &mut pairs, reverse, |pair| {
                heap.str_exact(pair.0).map_or("", Str::as_str)
            })?;
        } else {
            // Equal items must keep their order after the second change of direction.
            if reverse {
                pairs.reverse();
            }
            merge_sort(vm, &mut pairs)?;
            if reverse {
                pairs.reverse();
            }
        }
    }
    let mut sorted = vec_for(vm, pairs.len())?;
    sorted.extend(pairs.iter().map(|&(_, item)| item));
    Ok(sorted)
}

/// Sorts items that are all small integers (with the single standard sort copy) or all
/// exact strings (in place with [`sort_pure`]). Returns `Ok(false)` for other items.
fn sort_items(vm: &Vm, items: &mut [Value], reverse: bool) -> Result<bool, Raised> {
    if items.len() < 2 {
        return Ok(true);
    }
    if items.iter().all(|item| item.as_small_int().is_some()) {
        if reverse {
            items.reverse();
        }
        items.sort_by_key(|item| item.as_small_int().unwrap_or_default());
        if reverse {
            items.reverse();
        }
        return Ok(true);
    }
    if items.iter().all(|&item| vm.heap.str_exact(item).is_some()) {
        let heap = &vm.heap;
        sort_pure(vm, items, reverse, |value| {
            heap.str_exact(value).map_or("", Str::as_str)
        })?;
        return Ok(true);
    }
    Ok(false)
}

/// Stable bottom-up ping-pong merge sort for comparisons that cannot fail or run Python code.
///
/// Extracts keys once per element advance so heap lookups (such as `Str::as_str`) stay in
/// registers across consecutive comparisons in the merge loop.
fn sort_pure<T: Copy, K: Copy + Ord>(
    vm: &Vm,
    entries: &mut [T],
    reverse: bool,
    key_of: impl Fn(T) -> K,
) -> Result<(), Raised> {
    const RUN: usize = 16;

    let mut scratch: Vec<T> = if entries.len() > RUN {
        vec_with(entries.len())?
    } else {
        Vec::new()
    };
    // Equal items must keep their order after the second change of direction.
    if reverse {
        entries.reverse();
    }
    for chunk in entries.chunks_mut(RUN) {
        for index in 1..chunk.len() {
            let Some(&item) = chunk.get(index) else {
                break;
            };
            let item_key = key_of(item);
            let mut pos = index;
            while let Some(prev_pos) = pos.checked_sub(1) {
                let Some(&prev) = chunk.get(prev_pos) else {
                    break;
                };
                if item_key >= key_of(prev) {
                    break;
                }
                if let Some(slot) = chunk.get_mut(pos) {
                    *slot = prev;
                }
                pos = prev_pos;
            }
            if pos != index
                && let Some(slot) = chunk.get_mut(pos)
            {
                *slot = item;
            }
        }
    }
    if entries.len() > RUN {
        scratch.extend_from_slice(entries);
        let mut width = RUN;
        let mut to_scratch = true;
        while width < entries.len() {
            vm.check_stop()?;
            let (src, dst): (&[T], &mut [T]) = if to_scratch {
                (entries, &mut scratch)
            } else {
                (&scratch, entries)
            };
            let span = width.saturating_mul(2);
            for (in_pair, out_pair) in src.chunks(span).zip(dst.chunks_mut(span)) {
                if let Some((left, right)) = in_pair.split_at_checked(width) {
                    merge_pure(left, right, out_pair, &key_of);
                } else {
                    out_pair.copy_from_slice(in_pair);
                }
            }
            to_scratch = !to_scratch;
            width = span;
        }
        if !to_scratch {
            entries.copy_from_slice(&scratch);
        }
    }
    if reverse {
        entries.reverse();
    }
    Ok(())
}

/// Stable merge of two sorted slices `left` and `right` into `out` (`out.len() == left.len() + right.len()`).
#[inline]
fn merge_pure<T: Copy, K: Copy + Ord>(
    left: &[T],
    right: &[T],
    mut out: &mut [T],
    key_of: &impl Fn(T) -> K,
) {
    if let (Some(&l_last), Some(&r_first)) = (left.last(), right.first())
        && key_of(r_first) >= key_of(l_last)
    {
        if let Some((out_left, out_right)) = out.split_at_mut_checked(left.len()) {
            out_left.copy_from_slice(left);
            out_right.copy_from_slice(right);
        }
        return;
    }
    let (Some((&l_head, mut l_tail)), Some((&r_head, mut r_tail))) =
        (left.split_first(), right.split_first())
    else {
        let tail = if left.is_empty() { right } else { left };
        if let Some(dest) = out.get_mut(..tail.len()) {
            dest.copy_from_slice(tail);
        }
        return;
    };
    let (mut l, mut l_key) = (l_head, key_of(l_head));
    let (mut r, mut r_key) = (r_head, key_of(r_head));
    loop {
        let Some((slot, out_rest)) = out.split_first_mut() else {
            return;
        };
        out = out_rest;
        if r_key < l_key {
            *slot = r;
            let Some((&next, rest)) = r_tail.split_first() else {
                if let Some((first, rest)) = out.split_first_mut() {
                    *first = l;
                    if let Some(dest) = rest.get_mut(..l_tail.len()) {
                        dest.copy_from_slice(l_tail);
                    }
                }
                return;
            };
            r = next;
            r_key = key_of(next);
            r_tail = rest;
        } else {
            *slot = l;
            let Some((&next, rest)) = l_tail.split_first() else {
                if let Some((first, rest)) = out.split_first_mut() {
                    *first = r;
                    if let Some(dest) = rest.get_mut(..r_tail.len()) {
                        dest.copy_from_slice(r_tail);
                    }
                }
                return;
            };
            l = next;
            l_key = key_of(next);
            l_tail = rest;
        }
    }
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
    let pair = |vm: &Vm, index: usize| {
        let left = items(vm, left).get(index)?;
        Some((*left, *items(vm, right).get(index)?))
    };
    let mut index = 0_usize;
    while let Some((left_item, right_item)) = pair(vm, index) {
        vm.check_stop()?;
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

    let mut index = range.start;
    loop {
        vm.check_stop()?;
        vm.maybe_collect();
        // The last comparison can have changed a list, so this gets its items again.
        let all = items(vm, container);
        let part = all.get(index..range.end.min(all.len())).unwrap_or_default();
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
    Ok(vm.int(count))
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
    Ok(position.map(|position| vm.int(position)))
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
pub fn repeated(vm: &Vm, items: &[Value], count: isize) -> Result<Vec<Value>, Raised> {
    let count = slice::repetitions(vm, (items.len(), size_of_val(items)), count, None)?;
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
    Ok(vm.heap.alloc_iterator(state))
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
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
            repeated(vm, items(vm, list), count)?
        }
        _ => return Ok(MaybeValue::NONE),
    };
    Ok(MaybeValue::some(new(vm, all)))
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
    if !vm.enter_repr(list) {
        return text.push(vm, "[...]");
    }
    let result = text
        .push(vm, "[")
        .and_then(|()| write_items(vm, text, list, items))
        .and_then(|()| text.push(vm, "]"));
    vm.leave_repr(list);
    result
}

pub fn contains(vm: &mut Vm, list: Value, item: Value) -> Result<bool, Raised> {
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
        let items = items(vm, list);
        let part = bounds.indices(items.len()).copy(vm, items)?;
        return Ok(new(vm, part));
    }
    let position = slice::item_position(vm, list, key, &READ)?;
    let item = items(vm, list).get(position).copied();
    Ok(item.unwrap_or(Value::NONE))
}

pub fn set_item(vm: &mut Vm, list: Value, key: Value, item: Value) -> Result<(), Raised> {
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
    if let Some(items) = exact_items(vm, iterable) {
        return joined(vm, items, &[]);
    }
    let iterator = vm.iter(iterable).map_err(|raised| {
        if raised.is(ErrorKind::TypeError) {
            return Raised::type_error("must assign iterable to extended slice");
        }
        raised
    })?;
    // This has its own message, so it is not `extend`.
    let list = vm.with_roots(&[iterator], |vm| vm.list_from(iterator))?;
    Ok(mem::take(items_mut(vm, list)?))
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
    iterators::set_state(vm, iterator, next)?;
    Ok(Some(item))
}
