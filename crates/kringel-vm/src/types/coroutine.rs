//! Native coroutines expose iteration only through their await wrapper.

use super::{PropertySpec, TypeSpec, generator, methods};
use crate::heap::{CoroutineWrapper, Generator, GeneratorState, TypeId};
use crate::native::{NativeSpec, Parameters};
use crate::value::Value;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &NativeSpec::new("__await__", Parameters::SELF, |vm, args| {
            vm.heap.try_alloc(CoroutineWrapper {
                owner: args.receiver(vm),
            })
        }),
        &generator::SEND,
        &generator::THROW,
        &generator::CLOSE,
    ],
    properties: &[
        PropertySpec::member("cr_running", |vm, args| {
            Ok(Value::bool(
                vm.object::<Generator>(args.receiver(vm))?.state == GeneratorState::Running,
            ))
        }),
        PropertySpec::member("cr_suspended", |vm, args| {
            Ok(Value::bool(
                vm.object::<Generator>(args.receiver(vm))?.state == GeneratorState::Suspended,
            ))
        }),
        PropertySpec::member("cr_await", |vm, args| {
            Ok(vm
                .object::<Generator>(args.receiver(vm))?
                .suspended_delegate())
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
    missing: "cr_frame cr_code cr_origin __del__",
    ..TypeSpec::built_in(TypeId::COROUTINE)
};

pub static WRAPPER: TypeSpec = TypeSpec {
    methods: &[
        &methods::ITER,
        &generator::NEXT,
        &generator::SEND,
        &generator::THROW,
        &generator::CLOSE,
    ],
    ..TypeSpec::built_in(TypeId::COROUTINE_WRAPPER)
};
