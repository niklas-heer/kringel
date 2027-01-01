//! Exercise each hierarchy before another call can populate its base classes.

use super::*;
use crate::error::ErrorKind;
use crate::heap::Bytes;

#[test]
fn each_exception_can_be_the_first_type_used() {
    for &kind in ErrorKind::ALL {
        let (mut vm, _) = new_vm(false);
        let id = kind.type_id();
        let main = module(
            1,
            vec![wide(Op::LoadGlobal, 0, 0), abc(Op::Return, 0, 0, 0)],
        );
        vm.run(&program(&[kind.class_name()], vec![], vec![main]))
            .unwrap();
        let symbol = vm.intern(kind.class_name());
        let class = vm.interpreter.global(symbol);
        let x = text(&vm, "x");
        let args = match kind {
            ErrorKind::UnicodeEncodeError | ErrorKind::UnicodeDecodeError => {
                let input = if kind == ErrorKind::UnicodeEncodeError {
                    x
                } else {
                    vm.heap.alloc(Bytes {
                        data: Box::new([0xff]),
                    })
                };
                vec![x, input, int(0), int(1), x]
            }
            _ => vec![x],
        };
        let value = vm.call(class, &args).unwrap();
        let actual = vm.get_attr_str(value, "args").unwrap();
        assert_eq!(vm.tuple(actual).unwrap(), args, "{kind:?}");
        assert_eq!(vm.get_attr_str(value, "__traceback__"), Ok(Value::NONE));
        assert_eq!(vm.type_of(value), id);
        assert!(vm.is_subclass(id, TypeId::BASE_EXCEPTION));
        assert!(
            vm.type_object(id)
                .mro
                .iter()
                .all(|&base| vm.type_object(base).filled)
        );
    }
}
