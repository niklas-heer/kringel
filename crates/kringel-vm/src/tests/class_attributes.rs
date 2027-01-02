//! Compares the attributes of the built-in types with `CPython`.

use std::process::Command;

use super::new_vm;
use crate::heap::TypeId;
use crate::types::{is_missing, missing_names};

/// How Python gets each type that has no name there.
const TYPES: &str = r#"
import types
class C:
    def __getitem__(self, index): pass
named = "bool int str object type float bytes list tuple range slice dict set frozenset " \
    "reversed enumerate zip map filter property classmethod staticmethod super"
found = {name: getattr(__builtins__, name) for name in named.split()}
found.update((name, cls) for name, cls in vars(__builtins__).items()
             if isinstance(cls, type) and issubclass(cls, BaseException))
found["traceback"] = types.TracebackType
found["code"] = types.CodeType
found["generator"] = types.GeneratorType
found["module"] = types.ModuleType
# Rust callbacks expose the same attributes as native functions in CPython.
found["rust_function"] = type(len)
found["coroutine"] = types.CoroutineType
async def task(): pass
coroutine = task()
found["coroutine_wrapper"] = type(coroutine.__await__())
coroutine.close()
values = [
    None, C.__getitem__, len, ..., NotImplemented, {}.keys(), {}.values(), {}.items(),
    iter([]), reversed([]), iter(()), iter(range(1)), iter(range(1 << 70)), iter(b""),
    iter({}), iter({}.values()), iter({}.items()), reversed({}), reversed({}.values()),
    reversed({}.items()), iter(set()), iter(C()), iter(len, 0), types.CellType(),
    C().__getitem__, str.join, C.__dict__, range.start, type.__dict__["__name__"],
    [].__len__, int | str, list[int],
]
for value in values:
    found[type(value).__name__] = type(value)
found["str_iterator"] = type(iter("é"))
for name, type_ in found.items():
    # This one is in the list, but reading it raises AttributeError.
    print(name, *(attribute for attribute in dir(type_) if attribute != "__abstractmethods__"))
"#;

/// Each attribute of `CPython` either works or is in the list of the missing ones. So a
/// program never gets an `AttributeError` for something that Python has.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn every_attribute_of_a_built_in_type_is_known() {
    let python = Command::new("python3.12").args(["-c", TYPES]).output();
    let output = String::from_utf8(python.unwrap().stdout).unwrap();
    let (mut vm, _) = new_vm(false);
    let mut mistakes = Vec::new();
    for (&name, index) in TypeId::BUILT_IN_NAMES.iter().zip(0..).skip(1) {
        let id = TypeId::from_index(index).unwrap();
        vm.ensure_mro_filled(id).unwrap();
        let mut lines = output.lines().map(|line| line.split(' '));
        let line = lines.find_map(|mut words| (words.next() == Some(name)).then_some(words));
        let expected: Vec<_> = line.unwrap_or_else(|| panic!("no type {name}")).collect();
        let bases = vm.type_object(id).mro.to_vec();
        for &attribute in &expected {
            let symbol = vm.intern(attribute).unwrap();
            let is_there = vm.types.lookup(id, symbol).is_some();
            let waits = bases.iter().any(|&id| is_missing(id, attribute));
            if !is_there && !waits {
                mistakes.push(format!("add {name}.{attribute} to the list"));
            }
        }
        for attribute in missing_names(id) {
            let symbol = vm.intern(attribute).unwrap();
            if !expected.contains(&attribute) || vm.types.lookup(id, symbol).is_some() {
                mistakes.push(format!("remove {name}.{attribute} from the list"));
            }
        }
        for (symbol, _) in vm.type_object(id).attributes.iter() {
            let attribute = vm.symbol_name(symbol);
            if !expected.contains(&attribute) {
                mistakes.push(format!("CPython has no {name}.{attribute}"));
            }
        }
    }
    assert!(mistakes.is_empty(), "{}", mistakes.join("\n"));
}
