use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hash};

use super::sealed::{Decode, Encode, Positional};
use super::{
    ConversionError, ConvertError, Converted, FromPython, HostError, IntoPython, Value, Vm, decode,
    encode,
};
use crate::error::Raised;
use crate::heap::{Dict, List};
use crate::types::{dict, list};

impl<T: IntoPython> Encode for Vec<T> {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        let list = list::try_new(vm, list::vec_for(vm, self.len())?)?;
        vm.with_registers(1, &[list], |vm, _| {
            for (index, item) in self.into_iter().enumerate() {
                vm.check_stop()?;
                vm.charge_step()?;
                let value = encode(vm, item).map_err(|e| e.at(&format!("[{index}]")))?;
                list::append(vm, list, value)?;
                vm.maybe_collect();
            }
            Ok(list)
        })
    }
}

impl<T: FromPython> Decode for Vec<T> {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        let list = vm
            .heap
            .get::<List>(value)
            .ok_or_else(|| ConvertError::mismatch(vm, value, "list"))?;
        let count = list.items.len();
        let mut result = Self::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| Raised::memory_error())?;
        for index in 0..count {
            vm.check_stop()?;
            vm.charge_step()?;
            let item = vm
                .object::<List>(value)?
                .items
                .get(index)
                .copied()
                .ok_or_else(Raised::unset)?;
            result.push(decode(vm, item).map_err(|e| e.at(&format!("[{index}]")))?);
        }
        Ok(result)
    }
}

impl Positional for () {
    fn positional(self, _: &mut Vm) -> Converted<Vec<Value>> {
        Ok(Vec::new())
    }
}

macro_rules! tuple {
    ($len:literal, $($ty:ident $field:tt $item:ident),+) => {
        impl<$($ty: IntoPython),+> Positional for ($($ty,)+) {
            fn positional(self, vm: &mut Vm) -> Converted<Vec<Value>> {
                vm.with_registers($len, &[], |vm, start| {
                    $(
                        let $item = encode(vm, self.$field)
                            .map_err(|e| e.at(concat!("[", stringify!($field), "]")))?;
                        vm.interpreter.set_register(start.saturating_add($field), $item);
                    )+
                    Ok(vec![$($item),+])
                })
            }
        }

        impl<$($ty: IntoPython),+> Encode for ($($ty,)+) {
            fn encode(self, vm: &mut Vm) -> Converted<Value> {
                let items = super::tuple_items(vm, self)?;
                Ok(vm.heap.alloc_tuple(&items)?)
            }
        }

        impl<$($ty: FromPython),+> Decode for ($($ty,)+) {
            fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
                let Some(&[$($item),+]) = vm.tuple(value) else {
                    return Err(ConvertError::mismatch(vm, value, concat!("tuple of length ", stringify!($len))));
                };
                Ok(($(decode::<$ty>(vm, $item)
                    .map_err(|e| e.at(concat!("[", stringify!($field), "]")))?,)+))
            }
        }
    };
}

tuple!(1, A 0 a);
tuple!(2, A 0 a, B 1 b);
tuple!(3, A 0 a, B 1 b, C 2 c);
tuple!(4, A 0 a, B 1 b, C 2 c, D 3 d);

#[cold]
fn duplicate(index: usize) -> ConvertError {
    ConvertError::Host(HostError::Conversion(ConversionError::new(
        "duplicate dictionary key",
    )))
    .at(&format!("[{index}].key"))
}

fn encode_dict<K: IntoPython, V: IntoPython>(
    vm: &mut Vm,
    entries: impl IntoIterator<Item = (K, V)>,
) -> Converted<Value> {
    let dict = dict::try_new(vm)?;
    // Keep the key while building its value. Hashing and comparing keys can run Python.
    vm.with_registers(3, &[dict], |vm, start| {
        for (index, (key, value)) in entries.into_iter().enumerate() {
            vm.check_stop()?;
            vm.charge_step()?;
            let key = encode(vm, key).map_err(|e| e.at(&format!("[{index}].key")))?;
            vm.interpreter.set_register(start.saturating_add(1), key);
            let value = encode(vm, value).map_err(|e| e.at(&format!("[{index}].value")))?;
            vm.interpreter.set_register(start.saturating_add(2), value);
            if dict::insert(vm, dict, key, value)?.is_some() {
                return Err(duplicate(index));
            }
            vm.maybe_collect();
        }
        Ok(dict)
    })
}

fn decode_dict<K: FromPython, V: FromPython>(
    vm: &mut Vm,
    value: Value,
    mut insert: impl FnMut(K, V) -> Option<V>,
) -> Converted<()> {
    let dict = vm
        .heap
        .get::<Dict>(value)
        .ok_or_else(|| ConvertError::mismatch(vm, value, "dict"))?;
    let mut next = 0;
    for index in 0..dict.table.len() {
        vm.check_stop()?;
        vm.charge_step()?;
        let (slot, _, key, item) = vm
            .object::<Dict>(value)?
            .table
            .next_entry(next)
            .ok_or_else(Raised::unset)?;
        next = slot.saturating_add(1);
        let key = decode(vm, key).map_err(|e| e.at(&format!("[{index}].key")))?;
        let item = decode(vm, item).map_err(|e| e.at(&format!("[{index}].value")))?;
        if insert(key, item).is_some() {
            return Err(duplicate(index));
        }
    }
    Ok(())
}

impl<K: IntoPython, V: IntoPython, const N: usize> Encode for [(K, V); N] {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        encode_dict(vm, self)
    }
}

impl<K: IntoPython, V: IntoPython> Encode for BTreeMap<K, V> {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        encode_dict(vm, self)
    }
}

impl<K: FromPython + Ord, V: FromPython> Decode for BTreeMap<K, V> {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        let mut map = Self::new();
        decode_dict(vm, value, |k, v| map.insert(k, v))?;
        Ok(map)
    }
}

impl<K: IntoPython, V: IntoPython, S: BuildHasher> Encode for HashMap<K, V, S> {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        encode_dict(vm, self)
    }
}

impl<K: FromPython + Eq + Hash, V: FromPython, S: BuildHasher + Default> Decode
    for HashMap<K, V, S>
{
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        let mut map = Self::default();
        decode_dict(vm, value, |k, v| map.insert(k, v))?;
        Ok(map)
    }
}
