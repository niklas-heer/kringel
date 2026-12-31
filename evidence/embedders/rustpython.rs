use rustpython_vm as vm;
fn main() {
    let src = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let ok = vm::Interpreter::without_stdlib(Default::default()).enter(|vm| {
        let scope = vm.new_scope_with_builtins();
        let r = vm.compile(&src, vm::compiler::Mode::Exec, "<embedded>")
            .map_err(|e| e.into_pyexception(vm, Some(&src)))
            .and_then(|c| vm.run_code_obj(c, scope));
        match r { Ok(_) => true, Err(e) => { vm.print_exception(&e); false } }
    });
    std::process::exit(if ok { 0 } else { 1 });
}
