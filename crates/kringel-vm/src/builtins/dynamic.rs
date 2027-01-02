//! Python entry points for the optional compiler installed by the host.

use kringel_bytecode::CompileMode;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Bytes, CodeObject, Str};
use crate::native::{Args, Parameters};
use crate::value::Value;
use crate::vm::Vm;

pub(super) const COMPILE: Parameters = Parameters::positional(&[
    "source",
    "filename",
    "mode",
    "flags",
    "dont_inherit",
    "optimize",
])
.optional(3)
.positional_only(0);
pub(super) const RUN: Parameters =
    Parameters::positional(&["source", "globals", "locals"]).optional(2);

fn compiler(vm: &Vm) -> Result<crate::Compiler, Raised> {
    vm.compiler.ok_or_else(|| {
        Raised::new(
            ErrorKind::RuntimeError,
            "enable the 'compiler' feature of kringel to use compile, eval or exec",
        )
    })
}

fn text(vm: &Vm, value: Value) -> Option<&str> {
    if let Some(text) = vm.heap.str(value) {
        return Some(text.as_str());
    }
    std::str::from_utf8(&vm.heap.get::<Bytes>(value)?.data).ok()
}

fn translate(
    vm: &mut Vm,
    input: Value,
    filename: Option<Value>,
    mode: CompileMode,
) -> Result<Value, Raised> {
    let compile = compiler(vm)?;
    let source = text(vm, input)
        .ok_or_else(|| Raised::type_error("source must be a string or UTF-8 bytes"))?;
    let source = if filename.is_none() && mode == CompileMode::Expression {
        source.trim_start_matches([' ', '\t'])
    } else {
        source
    };
    let file = match filename {
        Some(file) => text(vm, file)
            .ok_or_else(|| Raised::type_error("filename must be a string or bytes"))?,
        None => "<string>",
    };
    // Source and filename are borrowed from rooted arguments. The compiler
    // returns only verified bytecode and never accesses the VM.
    vm.check_stop()?;
    let result = compile(source, file, mode);
    vm.check_stop()?;
    match result {
        Ok(program) => vm.new_code(program),
        Err(error) => Err(vm.compilation_error(error, source)),
    }
}

pub(super) fn compile(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    compiler(vm)?;
    let mode = match vm.heap.str(args.required(vm, 2)).map(Str::as_str) {
        Some("eval") => CompileMode::Expression,
        Some("exec") => CompileMode::Statements,
        Some("single") => return Err(Raised::not_supported("interactive compilation")),
        Some(_) => {
            return Err(Raised::value_error(
                "compile() mode must be 'exec', 'eval' or 'single'",
            ));
        }
        None => return Err(Raised::type_error("compile() mode must be str")),
    };
    if let Some(flags) = args.get(vm, 3)
        && flags.as_small_int() != Some(0)
    {
        return Err(Raised::not_supported("compiler flags"));
    }
    if let Some(optimize) = args.get(vm, 5)
        && !matches!(optimize.as_small_int(), Some(-1 | 0))
    {
        return Err(Raised::not_supported("compiler optimization levels"));
    }
    translate(vm, args.required(vm, 0), Some(args.required(vm, 1)), mode)
}

pub(super) fn eval(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    run(vm, args, CompileMode::Expression)
}

pub(super) fn exec(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    compiler(vm)?;
    if args
        .get(vm, 3)
        .is_some_and(|closure| closure != Value::NONE)
    {
        return Err(Raised::type_error(
            "cannot use a closure with this code object",
        ));
    }
    run(vm, args, CompileMode::Statements).map(|_| Value::NONE)
}

fn run(vm: &mut Vm, args: Args, mode: CompileMode) -> Result<Value, Raised> {
    compiler(vm)?;
    let input = args.required(vm, 0);
    let (globals, locals) = vm.dynamic_scope(args.get(vm, 1), args.get(vm, 2))?;
    let owner = if vm.heap.get::<CodeObject>(input).is_some() {
        input
    } else {
        translate(vm, input, None, mode)?
    };
    vm.with_roots(&[owner, globals, locals], |vm| {
        vm.execute_dynamic(owner, globals, locals)
    })
}
