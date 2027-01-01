//! Python's synchronous generator protocol.

use super::{PropertySpec, TypeSpec, methods};
use crate::error::Raised;
use crate::heap::{ExceptionObject, Generator, GeneratorState, Traceback, Type, TypeId};
use crate::interpreter::{ResumeInput, ResumeResult};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[&methods::ITER, &NEXT, &SEND, &THROW, &CLOSE],
    properties: &[
        PropertySpec::member("gi_running", |vm, args| {
            Ok(Value::bool(
                vm.object::<Generator>(args.receiver(vm))?.state == GeneratorState::Running,
            ))
        }),
        PropertySpec::member("gi_suspended", |vm, args| {
            Ok(Value::bool(
                vm.object::<Generator>(args.receiver(vm))?.state == GeneratorState::Suspended,
            ))
        }),
        PropertySpec::member("gi_yieldfrom", |vm, args| {
            let g = vm.object::<Generator>(args.receiver(vm))?;
            Ok(g.suspended_delegate())
        }),
        PropertySpec::member("__name__", |vm, args| {
            let code = vm.object::<Generator>(args.receiver(vm))?.code;
            vm.heap.alloc_str(vm.interpreter.name(code))
        }),
        PropertySpec::member("__qualname__", |vm, args| {
            let code = vm.object::<Generator>(args.receiver(vm))?.code;
            vm.heap.alloc_str(vm.interpreter.qualified_name(code))
        }),
    ],
    missing: "gi_frame gi_code __del__",
    ..TypeSpec::built_in(TypeId::GENERATOR)
};

pub(super) static NEXT: NativeSpec = NativeSpec::new("__next__", Parameters::SELF, |vm, args| {
    advance(vm, receiver(vm, args), ResumeInput::Send(Value::NONE))
});
pub(super) static SEND: NativeSpec = NativeSpec::new(
    "send",
    Parameters::positional(&["self", "value"]),
    |vm, args| {
        advance(
            vm,
            receiver(vm, args),
            ResumeInput::Send(args.required(vm, 1)),
        )
    },
);
pub(super) static THROW: NativeSpec = NativeSpec::new(
    "throw",
    Parameters::positional(&["self", "type", "value", "traceback"]).optional(2),
    throw,
);
pub(super) static CLOSE: NativeSpec = NativeSpec::new("close", Parameters::SELF, |vm, args| {
    vm.resume(receiver(vm, args), ResumeInput::Close)?;
    Ok(Value::NONE)
});

fn receiver(vm: &Vm, args: Args) -> Value {
    let value = args.receiver(vm);
    vm.heap
        .get::<crate::heap::CoroutineWrapper>(value)
        .map_or(value, |wrapper| wrapper.owner)
}

fn advance(vm: &mut Vm, owner: Value, input: ResumeInput) -> Result<Value, Raised> {
    match vm.resume(owner, input)? {
        ResumeResult::Yielded(value) => Ok(value),
        ResumeResult::Returned(value) => Err(vm.exhausted(value)),
    }
}

fn throw(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let owner = receiver(vm, args);
    let kind = args.required(vm, 1);
    let value = args.get(vm, 2).unwrap_or(Value::NONE);
    let traceback = args.get(vm, 3).unwrap_or(Value::NONE);
    if traceback != Value::NONE && vm.heap.get::<Traceback>(traceback).is_none() {
        return Err(Raised::type_error(
            "throw() third argument must be a traceback object",
        ));
    }
    let exc = if vm.heap.get::<ExceptionObject>(kind).is_some() {
        if value != Value::NONE {
            return Err(Raised::type_error(
                "instance exception may not have a separate value",
            ));
        }
        kind
    } else if let Some(id) = vm.heap.get::<Type>(kind).map(|t| t.id)
        && vm.is_subclass(id, TypeId::BASE_EXCEPTION)
    {
        if vm.is_instance(value, id) {
            value
        } else {
            let arguments = if value == Value::NONE {
                Vec::new()
            } else {
                vm.tuple(value)
                    .unwrap_or_else(|| std::slice::from_ref(&value))
                    .to_vec()
            };
            let exc = vm.call_values(kind, None, &arguments, Keywords::None)?;
            if vm.heap.get::<ExceptionObject>(exc).is_none() {
                return Err(Raised::type_error(
                    "exception constructor did not return a BaseException",
                ));
            }
            exc
        }
    } else {
        return Err(Raised::type_error(format!(
            "exceptions must be classes or instances deriving from BaseException, not {}",
            vm.type_name(kind)
        )));
    };
    if traceback != Value::NONE {
        vm.object_mut::<ExceptionObject>(exc)?.traceback = traceback;
    }
    let original = [
        kind,
        args.get(vm, 2).unwrap_or(Value::UNSET),
        args.get(vm, 3).unwrap_or(Value::UNSET),
    ];
    advance(vm, owner, ResumeInput::Throw(exc, original))
}
