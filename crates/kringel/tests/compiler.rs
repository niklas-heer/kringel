//! Exercise the compiler installed by the public builder in each feature configuration.

use kringel::{Engine, EngineBuilder};

#[test]
fn builder_selects_the_compiler() {
    let builder: EngineBuilder = Engine::builder().program_limit(2).recursion_limit(10);
    let mut engine: Engine = builder.build();
    assert_eq!(engine.compiler().is_some(), cfg!(feature = "compiler"));
    assert!(kringel_vm::Engine::builder().build().compiler().is_none());
    assert_eq!(engine.call::<usize>("len", ("rust",)).unwrap(), 4);
    engine.close().unwrap();
}

#[cfg(feature = "compiler")]
mod enabled {
    use super::Engine;
    use kringel::CompileErrorKind;
    use kringel_bytecode::CompileMode::{Expression, Statements};

    #[test]
    fn expressions_return_values_and_statements_define_names() {
        let mut engine = Engine::builder().build();
        let compile = engine.compiler().unwrap();
        let expression = compile("6 * 7", "answer.py", Expression).unwrap();
        assert_eq!(expression.program().file_name, "answer.py");

        // Engine::run discards the module result. Call the expression body as a
        // zero-argument function so we can observe the value it returned.
        let module = compile("def answer(): pass", "module.py", Statements).unwrap();
        let mut program = module.program().clone();
        program.functions[1] = expression.program().functions[0].clone();
        program
            .constants
            .clone_from(&expression.program().constants);
        engine.run(&program.verify().unwrap()).unwrap();
        assert_eq!(engine.call::<i64>("answer", ()).unwrap(), 42);
        engine.close().unwrap();
    }

    #[test]
    fn both_grammars_check_nesting_before_parsing() {
        let engine = Engine::builder().build();
        let compile = engine.compiler().unwrap();
        let deep = format!("{}1", "-".repeat(2000));
        for mode in [Expression, Statements] {
            let error = compile(&deep, "deep.py", mode).unwrap_err();
            assert_eq!(error.kind, CompileErrorKind::Unsupported);
            assert_eq!(error.message, "expression is too deeply nested");
        }
    }

    #[test]
    fn expressions_reject_statements_and_report_source_locations() {
        let engine = Engine::builder().build();
        let compile = engine.compiler().unwrap();
        let error = compile("\nanswer = 42", "input.py", Expression).unwrap_err();
        assert_eq!(error.kind, CompileErrorKind::Syntax);
        assert_eq!(error.file, "input.py");
        assert_eq!(error.line, 2);
        assert_ne!(error.message, "");
        assert!(compile("42;", "input.py", Expression).is_err());
        assert!(compile("42;", "input.py", Statements).is_ok());
    }
}
