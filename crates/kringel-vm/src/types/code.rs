//! Python's code object describes the module body of a compiled program.

use kringel_bytecode::{Function, VerifiedProgram};

use super::{PropertySpec, TypeSpec, class::address, methods};
use crate::error::Raised;
use crate::heap::{CodeObject, Trace, TypeId};
use crate::value::Value;
use crate::vm::Vm;

// For module code Python counts from line 1, even after leading blank lines.
const FIRST_LINE: i32 = 1;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[&methods::REPR],
    properties: &[
        PropertySpec::member("co_filename", |vm, args| {
            let code = vm.object::<CodeObject>(args.receiver(vm))?;
            vm.heap.alloc_str(&code.program.program().file_name)
        }),
        PropertySpec::member("co_name", |vm, args| {
            vm.heap.alloc_str(&body(vm, args.receiver(vm))?.name)
        }),
        PropertySpec::member("co_qualname", |vm, args| {
            vm.heap
                .alloc_str(&body(vm, args.receiver(vm))?.qualified_name)
        }),
        PropertySpec::member("co_firstlineno", |_, _| Ok(Value::from_i32(FIRST_LINE))),
        PropertySpec::member("co_nlocals", |vm, args| {
            vm.try_int(body(vm, args.receiver(vm))?.locals.len())
        }),
        PropertySpec::new(
            "co_varnames",
            |vm, args| {
                let names = &body(vm, args.receiver(vm))?.locals;
                let values = names
                    .iter()
                    .map(|name| vm.heap.alloc_str(kringel_bytecode::local_name(name)));
                vm.heap.alloc_tuple(&values.collect::<Result<Vec<_>, _>>()?)
            },
            None,
        ),
        // Verification rejects parameters and free variables in the module body.
        PropertySpec::member("co_argcount", |_, _| Ok(Value::from_i32(0))),
        PropertySpec::member("co_posonlyargcount", |_, _| Ok(Value::from_i32(0))),
        PropertySpec::member("co_kwonlyargcount", |_, _| Ok(Value::from_i32(0))),
        PropertySpec::new("co_freevars", |vm, _| vm.heap.alloc_tuple(&[]), None),
    ],
    missing: "_co_code_adaptive _varname_from_oparg co_cellvars co_code co_consts \
              co_exceptiontable co_flags co_lines co_linetable co_lnotab co_names \
              co_positions co_stacksize replace",
    ..TypeSpec::built_in(TypeId::CODE)
};

impl Vm {
    pub(crate) fn new_code(&mut self, program: VerifiedProgram) -> Result<Value, Raised> {
        let code = CodeObject::new(program);
        self.reserve(code.owned_bytes())?;
        self.heap.try_alloc(code)
    }
}

fn body(vm: &Vm, value: Value) -> Result<&Function, Raised> {
    let code = vm.object::<CodeObject>(value)?;
    code.program
        .program()
        .functions
        .first()
        .ok_or_else(Raised::unset)
}

pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    let code = vm.object::<CodeObject>(value)?;
    let file = &code.program.program().file_name;
    let name = &body(vm, value)?.name;
    let address = address(value);
    vm.heap.alloc_str_joined(&[
        "<code object ",
        name,
        &format!(" at {address:#x}, file \""),
        file,
        &format!("\", line {FIRST_LINE}>"),
    ])
}
