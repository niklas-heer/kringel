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

#[test]
fn identity_does_not_keep_program_contents_alive() {
    let verified = program(vec![RETURN]).verify().unwrap();
    let identity = verified.identity();
    assert!(identity.0.upgrade().is_some());
    drop(verified);
    assert!(identity.0.upgrade().is_none());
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
    crate::load(&p.to_bytes()).unwrap();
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

const PUSH: Instruction = Instruction::abc(Op::PushNoExc, 0, 0, 0);
const POP: Instruction = Instruction::abc(Op::PopExc, 0, 0, 0);
const RERAISE: Instruction = Instruction::abc(Op::Reraise, 0, 0, 0);

#[test]
fn slots_have_one_bounded_depth_at_every_join() {
    // A normal path pushes an empty slot. On failure the handler fills that slot.
    let mut p = program(vec![
        Instruction::wide(Op::LoadInt, 0, 1),
        PUSH,
        POP,
        RETURN,
    ]);
    p.functions[1].handlers = vec![HANDLER];
    check_program(&p).unwrap();
    p.functions[1].instructions[2] = RERAISE;
    // The branch deciding whether to reraise depends on the runtime slot.
    check_program(&p).unwrap();
    p.functions[1].handlers[0].keep = 1;
    assert!(check_program(&p).is_err());
    // An inner handler can retain the outer cleanup's empty slot.
    let mut nested = program(vec![
        PUSH,
        Instruction::abc(Op::Raise, 0, 1, 0),
        POP,
        POP,
        RETURN,
    ]);
    nested.functions[1].handlers = vec![ExceptionHandler {
        start: 1,
        end: 2,
        keep: 1,
        ..HANDLER
    }];
    check_program(&nested).unwrap();
    for invalid in [
        vec![POP, RETURN],
        vec![RERAISE, RETURN],
        vec![PUSH, RERAISE, RETURN],
        vec![PUSH, Instruction::wide(Op::Jump, 0, -2)],
        vec![PUSH, POP, Instruction::wide(Op::JumpIfTrue, 0, -2), RETURN],
        vec![Instruction::wide(Op::JumpIfFalse, 0, 1), PUSH, POP, RETURN],
        vec![Instruction::abc(Op::Raise, 0, 0, 0)],
    ] {
        assert!(check_program(&program(invalid)).is_err());
    }
    check_program(&program(vec![
        PUSH,
        POP,
        Instruction::wide(Op::Jump, 0, -3),
    ]))
    .unwrap();
}

#[test]
fn handler_cycles_do_not_escape_depth_checks() {
    let raise = Instruction::abc(Op::Raise, 0, 0, 0);
    let mut p = program(vec![raise, RERAISE, RERAISE, RETURN]);
    p.functions[1].handlers = vec![
        ExceptionHandler {
            target: 1,
            ..HANDLER
        },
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
    ];
    check_program(&p).unwrap();
    p.functions[1].handlers[1].keep = 1;
    assert!(check_program(&p).is_err());
}

#[test]
fn new_operands_have_exact_limits() {
    // All the instructions here can overlap their inputs with their outputs.
    for (op, a, b, c) in [
        (Op::Raise, 1, 2, 0),
        (Op::CheckExc, 2, 2, 2),
        (Op::BindSpecial, 2, 2, 3),
        (Op::ExcInfo, 0, 2, 0),
        (Op::GetLen, 2, 2, 0),
        (Op::MatchSequence, 2, 2, 0),
        (Op::MatchMapping, 2, 2, 0),
        (Op::MatchKeys, 2, 2, 2),
        (Op::MatchClass, 2, 0, u16::MAX),
        (Op::Import, 2, 0, 0),
        (Op::ImportFrom, 2, 2, 2),
        (Op::Yield, 2, 2, 0),
        (Op::Delegate, 2, 2, 3),
    ] {
        let mut p = program(vec![Instruction::abc(op, a, b, c), RETURN]);
        p.functions[1].kind = match op {
            Op::Yield => FunctionKind::Generator,
            Op::Delegate => FunctionKind::Coroutine,
            _ => FunctionKind::Plain,
        };
        check_program(&p).unwrap();
        for field in 0..3 {
            let mut values = [a, b, c];
            if let Some(next) = values[field].checked_add(1) {
                values[field] = next;
                let [a, b, c] = values;
                p.functions[1].instructions[0] = Instruction::abc(op, a, b, c);
                assert!(check_program(&p).is_err(), "{op:?} field {field}");
            }
        }
    }
    for op in [Op::PopExc, Op::Reraise, Op::PushNoExc, Op::Raise] {
        let invalid_mode = if op == Op::Raise { 3 } else { 1 };
        for (a, b, c) in [(1, 0, 0), (0, invalid_mode, 0), (0, 0, 1)] {
            let p = program(vec![RETURN, Instruction::abc(op, a, b, c), RETURN]);
            assert!(check_program(&p).is_err(), "{op:?}");
        }
    }
    for (op, a, b, c) in [
        (Op::Raise, u16::MAX, 2, 0),
        (Op::Raise, 3, 1, 0),
        (Op::ExcInfo, u16::MAX, 0, 0),
        (Op::MatchClass, 0, u16::MAX, 0),
        (Op::Import, 0, 0, 1),
    ] {
        assert!(check_program(&program(vec![Instruction::abc(op, a, b, c), RETURN])).is_err());
    }
    check_program(&program(vec![Instruction::abc(Op::Raise, 2, 1, 0), RETURN])).unwrap();
}

fn delegation(kind: FunctionKind, mode: u16) -> Program {
    let mut p = program(vec![
        Instruction::abc(Op::Delegate, 1, 0, mode),
        Instruction::abc(Op::Send, 0, 1, 2),
        Instruction::wide(Op::Jump, 0, 2),
        Instruction::abc(Op::Yield, 0, 2, 0),
        Instruction::wide(Op::Jump, 0, -4),
        RETURN,
    ]);
    if let Some(body) = p.functions.last_mut() {
        body.kind = kind;
    }
    p
}

#[test]
fn delegation_has_two_successors_and_an_exact_resume_loop() {
    for (kind, mode) in [(FunctionKind::Generator, 0), (FunctionKind::Coroutine, 1)] {
        let p = delegation(kind, mode);
        let decoded = Program::from_bytes(&p.to_bytes()).unwrap();
        assert_eq!(decoded, p);
        check_program(&decoded).unwrap();
        assert!(check_program(&delegation(kind, 1 ^ mode)).is_err());
        for [a, b, c] in [[2, 0, 1], [1, 2, 0], [0, 1, 2]] {
            let mut loop_body = p.clone();
            loop_body.functions[1].instructions[1] = Instruction::abc(Op::Send, a, b, c);
            loop_body.functions[1].instructions[3] = Instruction::abc(Op::Yield, a, c, 0);
            check_program(&loop_body).unwrap();
            let [a, b, c] = [a, b, c].map(|r| if r == 2 { 3 } else { r });
            loop_body.functions[1].instructions[1] = Instruction::abc(Op::Send, a, b, c);
            loop_body.functions[1].instructions[3] = Instruction::abc(Op::Yield, a, c, 0);
            assert!(
                check_program(&loop_body)
                    .unwrap_err()
                    .contains("Send: register 3")
            );
        }
        for (index, bad) in [
            (1, Instruction::abc(Op::Send, 1, 1, 2)),
            (1, Instruction::abc(Op::Send, 0, 2, 2)),
            (1, Instruction::abc(Op::Send, 0, 1, 0)),
            (1, Instruction::abc(Op::Send, 0, 3, 2)),
            (2, RETURN),
            (2, Instruction::wide(Op::Jump, 0, 3)),
            (3, RETURN),
            (3, Instruction::abc(Op::Yield, 1, 2, 0)),
            (3, Instruction::abc(Op::Yield, 0, 1, 0)),
            (4, RETURN),
            (4, Instruction::wide(Op::Jump, 0, -5)),
        ] {
            let mut broken = p.clone();
            broken.functions[1].instructions[index] = bad;
            assert!(check_program(&broken).is_err(), "{index} {bad:?}");
        }
        for target in 2..=4 {
            let mut broken = p.clone();
            broken.functions[1].handlers = vec![ExceptionHandler { target, ..HANDLER }];
            assert!(check_program(&broken).is_err());
            let mut broken = p.clone();
            broken.functions[1].instructions[0] = Instruction::wide(
                Op::Jump,
                0,
                i32::try_from(target).unwrap().saturating_sub(1),
            );
            assert!(check_program(&broken).is_err());
        }
    }
    for mode in [2, 3] {
        check_program(&delegation(FunctionKind::Coroutine, mode)).unwrap();
        assert!(check_program(&delegation(FunctionKind::Generator, mode)).is_err());
    }
    assert!(check_program(&delegation(FunctionKind::Coroutine, 4)).is_err());
    let mut p = delegation(FunctionKind::Plain, 0);
    assert!(check_program(&p).is_err());
    p.functions[1].instructions[0] = RETURN;
    assert!(check_program(&p).is_err());
    let mut p = program(vec![Instruction::abc(Op::Yield, 0, 1, 0), RETURN]);
    assert!(check_program(&p).is_err());
    p.functions[1].kind = FunctionKind::Coroutine;
    assert!(check_program(&p).is_err());
    p.functions[1].kind = FunctionKind::Generator;
    p.functions[1]
        .instructions
        .insert(1, Instruction::wide(Op::KeywordNames, 0, 0));
    assert!(check_program(&p).is_err());
}

#[test]
fn loads_well_formed_unreachable_control_flow_and_imports() {
    for mode in 2..=3 {
        let p = program(vec![
            RETURN,
            Instruction::abc(Op::BindSpecial, 0, 0, mode),
            RETURN,
        ]);
        check_program(&p).unwrap();
        crate::load(&p.to_bytes()).unwrap();
    }
    for op in [
        Op::Yield,
        Op::Delegate,
        Op::Send,
        Op::Import,
        Op::ImportFrom,
    ] {
        let mut p = program(vec![RETURN, Instruction::abc(op, 0, 0, 0), RETURN]);
        match op {
            Op::Yield | Op::Delegate => p.functions[1].kind = FunctionKind::Generator,
            Op::Send => {
                p = delegation(FunctionKind::Generator, 0);
                p.functions[1].instructions[0] = RETURN;
            }
            _ => {}
        }
        check_program(&p).unwrap();
        crate::load(&p.to_bytes()).unwrap();
    }
}

#[test]
fn handler_entry_and_normal_push_obey_the_same_depth_limit() {
    let mut p = program(vec![RETURN, RETURN, PUSH, RETURN]);
    // Even an unused handler must not overflow on its first normal push.
    p.functions[1].handlers = vec![ExceptionHandler {
        start: 1,
        end: 2,
        keep: 2,
        ..HANDLER
    }];
    check_program(&p).unwrap();
    p.functions[1].handlers[0].keep = 3;
    assert!(
        check_program(&p)
            .unwrap_err()
            .contains("exceeds instruction count")
    );
}
