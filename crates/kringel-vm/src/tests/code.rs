//! Code objects before execution and when the linker takes over the weak key.

use super::*;
use crate::heap::{CodeObject, Trace};
use crate::{Engine, ErrorKind};
use kringel_bytecode::{
    Constant, ExceptionHandler, Instruction, LineEntry, Program, VerifiedProgram,
};

#[test]
fn code_exposes_read_only_module_metadata_after_collection() {
    let (mut vm, _) = new_vm(true);
    let mut body = module(1, vec![abc(Op::Return, 0, 0, 0)]);
    body.lines[0].line = 4;
    body.locals.push("item".into());
    let verified = program(&[], vec![], vec![body]);
    let key = verified.identity();
    let value = vm.new_code(verified).unwrap();

    vm.with_reserved_registers(1, &[value], |vm, _| {
        vm.collect();
        assert_eq!(vm.type_name(value), "code");
        assert_eq!(
            vm.object::<CodeObject>(value).unwrap().program.identity(),
            key
        );
        let repr = vm.repr(value).unwrap();
        let text = vm.heap.str(repr).unwrap();
        assert!(text.as_str().starts_with("<code object <module> at 0x"));
        assert!(text.as_str().ends_with(", file \"app.py\", line 1>"));
        for (attr, expected) in [
            ("co_filename", "'app.py'"),
            ("co_name", "'<module>'"),
            ("co_qualname", "'<module>'"),
            ("co_firstlineno", "1"),
            ("co_argcount", "0"),
            ("co_kwonlyargcount", "0"),
            ("co_posonlyargcount", "0"),
            ("co_freevars", "()"),
            ("co_nlocals", "1"),
            ("co_varnames", "('item',)"),
        ] {
            let name = vm.intern(attr).unwrap();
            let result = vm.get_attr(value, name);
            assert_eq!(show(vm, result), expected, "{attr}");
            let err = vm.set_attr(value, name, Value::NONE).unwrap_err();
            assert!(vm.is_error(&err, ErrorKind::AttributeError), "{attr}");
        }
    })
    .unwrap();
    assert_at_rest(&vm);
}

// Give every table four slots and every string 16 bytes, regardless of length.
fn slots<T, const N: usize>(items: [T; N]) -> Vec<T> {
    let mut table = Vec::with_capacity(4);
    table.extend(items);
    table
}

fn padded(name: &str) -> String {
    let mut text = String::with_capacity(16);
    text.push_str(name);
    text
}

fn compiled() -> VerifiedProgram {
    let mut body = module(2, slots([abc(Op::Return, 0, 0, 0)]));
    body.name = padded("<module>");
    body.qualified_name = padded("<module>");
    body.lines = slots([LineEntry { start: 0, line: 1 }]);
    let mut inner = module(2, slots([abc(Op::Return, 0, 0, 0)]));
    inner.name = padded("f");
    inner.qualified_name = padded("C.f");
    inner.doc = Some(padded("doc"));
    inner.locals = slots([padded("x")]);
    inner.first_free = 1;
    inner.free = slots([padded("y")]);
    inner.handlers = slots([]);
    inner.sites = slots([]);
    inner.lines = slots([LineEntry { start: 0, line: 2 }]);
    Program {
        file_name: padded("é.py"),
        globals: slots([padded("g")]),
        names: slots([padded("attr")]),
        constants: slots([
            Constant::Str(padded("abc")),
            Constant::Int(padded("ff")),
            Constant::Bytes(slots([1])),
            Constant::Tuple(slots([0, 0, 1])),
        ]),
        functions: slots([body, inner]),
    }
    .verify()
    .unwrap()
}

// Twelve strings, four name tables, two instruction and line tables, one
// table each of handlers, sites, bytes, tuple indexes, constants and functions.
const BUFFERS: usize = 12 * 16
    + 4 * (4 * size_of::<String>()
        + 2 * size_of::<Instruction>()
        + 2 * size_of::<LineEntry>()
        + size_of::<ExceptionHandler>()
        + 2 * size_of::<u32>()
        + 1
        + size_of::<Constant>()
        + size_of::<Function>());
const IDENTITY: usize = size_of::<Program>() + 2 * size_of::<usize>();

#[test]
fn code_charges_spare_capacity_and_refuses_one_byte_too_little() {
    let limit = usize::MAX - 1;
    let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
    let before = vm.interrupt().retained();
    let held = limit.strict_sub(before).strict_sub(BUFFERS + IDENTITY - 1);
    vm.interrupt().charge_memory(held).unwrap();
    let live = vm.heap.live_objects();
    assert_eq!(vm.new_code(compiled()), Err(Raised::Stopped));
    assert!(vm.interrupt().take_memory_denial());
    vm.interrupt().release_memory(held);
    assert_eq!(vm.interrupt().retained(), before);
    assert_eq!(vm.heap.live_objects(), live);

    let code = vm.new_code(compiled()).unwrap();
    assert_eq!(
        vm.object::<CodeObject>(code).unwrap().owned_bytes(),
        BUFFERS + IDENTITY
    );
    assert!(vm.interrupt().retained() >= before.strict_add(BUFFERS + IDENTITY));
    vm.collect();
    assert_eq!(vm.heap.live_objects(), live);
    assert_eq!(vm.interrupt().retained(), before);
}

#[test]
fn only_the_first_link_takes_the_identity_charge() {
    let limit = usize::MAX - 1;
    let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
    let before = vm.interrupt().retained();
    let links = vm.interpreter.memory.used();
    let value = vm.new_code(compiled()).unwrap();
    let key = vm.object::<CodeObject>(value).unwrap().program.identity();
    // Even a temporary second charge for the key would exceed the limit.
    let held = limit.strict_sub(vm.interrupt().retained());
    vm.interrupt().charge_memory(held).unwrap();
    for _ in 0..2 {
        let code = vm.heap.get_mut::<CodeObject>(value).unwrap();
        code.transfer_identity_charge(&mut vm.interpreter.memory);
        assert_eq!(code.owned_bytes(), BUFFERS);
        assert_eq!(vm.interpreter.memory.used(), links.strict_add(IDENTITY));
        assert_eq!(vm.interrupt().retained(), limit);
        assert!(!vm.interrupt().memory_denied());
    }
    vm.interrupt().release_memory(held);
    vm.collect();
    assert_eq!(vm.interrupt().retained(), before.strict_add(IDENTITY));
    drop(key);
}
