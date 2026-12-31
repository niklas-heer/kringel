//! What Task 13 adds to `str`, and what is still missing until then.

use super::*;
use crate::types::{Operator, slice};

/// Remove a line here when the engine supports it.
#[test]
fn missing_features_say_so() {
    let (mut vm, _) = new_vm(false);
    let word = text(&vm, "ab");
    let part = slice::new(&vm, int(0), int(1), Value::NONE);
    let index = method(&vm, native!("__index__", ANY, |_, _| Ok(int(2))));
    let index = object(&mut vm, &[("__index__", index)]);
    let class = vm.type_object(TypeId::STR).value;
    let cases = [
        (vm.get_item(word, part), "a slice of a sequence"),
        (
            vm.binary(Operator::Add, word, word),
            "calculating with a 'str'",
        ),
        (
            vm.binary(Operator::Mul, index, word),
            "calculating with a 'str'",
        ),
        (
            vm.binary(Operator::Mod, word, int(1)),
            "calculating with a 'str'",
        ),
        (vm.format(word, word), "formatting a 'str'"),
        (vm.call(class, &[word, word]), "decoding 'bytes'"),
    ];
    for (result, feature) in cases {
        assert_eq!(result, Err(Raised::not_supported(feature)));
    }
}
