//! Check the format independently of which instructions the VM can run.

use super::check_program;
use crate::{
    Constant, ExceptionHandler, Function, FunctionKind, Instruction, LineEntry, Op, Program,
};

const RETURN: Instruction = Instruction::abc(Op::Return, 0, 0, 0);

fn program(instructions: Vec<Instruction>) -> Program {
    let module = Function {
        name: String::new(),
        kind: FunctionKind::Plain,
        handlers: Vec::new(),
        qualified_name: String::new(),
        doc: None,
        positional_only: 0,
        positional: 0,
        keyword_only: 0,
        has_rest: false,
        has_keywords: false,
        registers: 3,
        locals: Vec::new(),
        first_free: 0,
        free: Vec::new(),
        sites: Vec::new(),
        instructions: vec![RETURN],
        lines: vec![LineEntry { start: 0, line: 1 }],
    };
    let body = Function {
        instructions,
        ..module.clone()
    };
    Program {
        file_name: String::new(),
        globals: Vec::new(),
        names: vec!["module".into()],
        constants: vec![Constant::Tuple(vec![])],
        functions: vec![module, body],
    }
}

const HANDLER: ExceptionHandler = ExceptionHandler {
    start: 0,
    end: 1,
    target: 2,
    exc: 2,
    keep: 0,
};

#[test]
fn handler_ranges_are_sorted_disjoint_and_half_open() {
    let mut p = program(vec![RETURN; 4]);
    let last = ExceptionHandler {
        start: 3,
        end: 4,
        ..HANDLER
    };
    let adjacent = ExceptionHandler {
        start: 1,
        end: 2,
        ..HANDLER
    };
    p.functions[1].handlers = vec![HANDLER, adjacent, last];
    let decoded = Program::from_bytes(&p.to_bytes()).unwrap();
    assert_eq!(decoded, p);
    check_program(&decoded).unwrap();
    for invalid in [
        vec![ExceptionHandler { end: 0, ..HANDLER }],
        vec![ExceptionHandler {
            start: 3,
            ..HANDLER
        }],
        vec![ExceptionHandler { end: 5, ..last }],
        vec![ExceptionHandler {
            target: 0,
            ..HANDLER
        }],
        vec![ExceptionHandler {
            target: 4,
            ..HANDLER
        }],
        vec![ExceptionHandler { exc: 3, ..HANDLER }],
        vec![ExceptionHandler { keep: 4, ..HANDLER }],
        vec![last, HANDLER],
        vec![HANDLER, HANDLER],
        vec![ExceptionHandler { end: 2, ..HANDLER }, adjacent],
    ] {
        p.functions[1].handlers = invalid;
        assert!(check_program(&p).is_err(), "{p:?}");
    }
}

#[test]
fn keyword_metadata_cannot_be_a_boundary_or_a_target() {
    let mut p = program(vec![
        Instruction::abc(Op::CallKeywords, 0, 1, 0),
        Instruction::wide(Op::KeywordNames, 0, 0),
        RETURN,
        RETURN,
    ]);
    p.functions[1].handlers = vec![ExceptionHandler {
        end: 2,
        target: 3,
        ..HANDLER
    }];
    check_program(&p).unwrap();
    for invalid in [
        HANDLER,
        ExceptionHandler {
            start: 1,
            end: 2,
            ..HANDLER
        },
        ExceptionHandler {
            start: 2,
            end: 3,
            target: 1,
            ..HANDLER
        },
    ] {
        p.functions[1].handlers = vec![invalid];
        assert!(check_program(&p).is_err());
    }
}
