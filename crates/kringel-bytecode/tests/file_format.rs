//! Writes programs to bytes, reads them back and rejects damaged files.

use kringel_bytecode::{
    Constant, ExceptionHandler, Function, FunctionKind, Instruction, LineEntry, LoadError, Op,
    Program,
};

fn sample() -> Program {
    Program {
        file_name: "größe.py".to_owned(),
        globals: vec!["print".to_owned(), "add".to_owned()],
        names: vec!["append".to_owned(), "größe".to_owned()],
        constants: vec![
            Constant::None,
            Constant::False,
            Constant::True,
            Constant::Ellipsis,
            Constant::Str("hello\n".to_owned()),
            Constant::Bytes(vec![0, 0xff, b'a']),
            Constant::Int("-ffffffffffffffffffffffffff".to_owned()),
            Constant::Float((-0.0_f64).to_bits()),
            Constant::Tuple(Vec::new()),
            Constant::Tuple(vec![8, 0, 4]),
        ],
        functions: vec![
            Function {
                kind: FunctionKind::Plain,
                handlers: Vec::new(),
                name: "<module>".to_owned(),
                qualified_name: "<module>".to_owned(),
                doc: Some(String::new()),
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
                instructions: vec![
                    Instruction::wide(Op::MakeFunction, 0, 1),
                    Instruction::wide(Op::StoreGlobal, 0, 1),
                    Instruction::wide(Op::Jump, 0, -70_000),
                    Instruction::abc(Op::Return, 0, 0, 0),
                ],
                lines: vec![
                    LineEntry { start: 0, line: 1 },
                    LineEntry { start: 2, line: 4 },
                ],
            },
            Function {
                kind: FunctionKind::Generator,
                handlers: vec![ExceptionHandler {
                    start: 0,
                    end: 1,
                    target: 1,
                    exc: 2,
                    keep: 0,
                }],
                name: "add".to_owned(),
                qualified_name: "Größe.add".to_owned(),
                doc: None,
                positional_only: 1,
                positional: 2,
                keyword_only: 3,
                has_rest: false,
                has_keywords: true,
                registers: 9,
                locals: vec!["left".to_owned(), "right".to_owned()],
                first_free: 7,
                free: vec!["outer".to_owned(), "other".to_owned()],
                sites: vec![1, 0, 1],
                instructions: vec![
                    Instruction::abc(Op::Add, 2, 0, 1),
                    Instruction::abc(Op::Return, 2, 0, 0),
                ],
                lines: vec![LineEntry { start: 0, line: 2 }],
            },
        ],
    }
}

/// A program with one instruction, small enough to write its bytes by hand.
fn one_instruction() -> Program {
    Program {
        file_name: "a".to_owned(),
        globals: vec!["g".to_owned()],
        names: vec!["n".to_owned()],
        constants: vec![
            Constant::None,
            Constant::False,
            Constant::True,
            Constant::Ellipsis,
            Constant::Str("s".to_owned()),
            Constant::Bytes(vec![0xff]),
            Constant::Int("7".to_owned()),
            Constant::Float(0x0102_0304_0506_0708),
            Constant::Tuple(vec![4]),
        ],
        functions: vec![Function {
            kind: FunctionKind::Coroutine,
            handlers: vec![ExceptionHandler {
                start: 0x0102_0304,
                end: 0x0506_0708,
                target: 0x090a_0b0c,
                exc: 0x0d0e,
                keep: 0x0f10,
            }],
            name: "f".to_owned(),
            qualified_name: "q".to_owned(),
            doc: Some("d".to_owned()),
            positional_only: 1,
            positional: 2,
            keyword_only: 3,
            has_rest: true,
            has_keywords: false,
            registers: 0x0203,
            locals: vec!["x".to_owned()],
            first_free: 0x0405,
            free: vec!["y".to_owned()],
            sites: vec![0x0102_0304],
            instructions: vec![Instruction::abc(Op::Return, 0x0405, 0x0607, 0x0809)],
            lines: vec![LineEntry {
                start: 0,
                line: 0x0a0b_0c0d,
            }],
        }],
    }
}

#[rustfmt::skip]
const ONE_INSTRUCTION: &[u8] = &[
    b'K', b'R', b'N', 0, 3, 0,              // magic and version
    1, 0, 0, 0, b'a',                       // file name
    1, 0, 0, 0, 1, 0, 0, 0, b'g',           // globals
    1, 0, 0, 0, 1, 0, 0, 0, b'n',           // names
    9, 0, 0, 0,                             // constants
    0, 1, 2, 3,                             // None, False, True, Ellipsis
    4, 1, 0, 0, 0, b's',                    // text
    5, 1, 0, 0, 0, 0xff,                    // bytes
    6, 1, 0, 0, 0, b'7',                    // integer
    7, 8, 7, 6, 5, 4, 3, 2, 1,              // float
    8, 1, 0, 0, 0, 4, 0, 0, 0,              // tuple
    1, 0, 0, 0,                             // functions
    2,                                      // coroutine
    1, 0, 0, 0, b'f',                       // name
    1, 0, 0, 0, b'q',                       // qualified name
    1, 1, 0, 0, 0, b'd',                    // doc string
    1, 0, 2, 0, 3, 0,                       // positional-only, positional, keyword-only
    1, 0,                                   // *args and **kwargs
    3, 2,                                   // registers
    1, 0, 0, 0, 1, 0, 0, 0, b'x',           // locals
    5, 4,                                   // first free
    1, 0, 0, 0, 1, 0, 0, 0, b'y',           // free
    1, 0, 0, 0, 4, 3, 2, 1,                 // sites
    1, 0, 0, 0, 26, 5, 4, 7, 6, 9, 8,       // instructions
    1, 0, 0, 0, 0, 0, 0, 0, 13, 12, 11, 10, // lines
    1, 0, 0, 0,                             // handlers
    4, 3, 2, 1, 8, 7, 6, 5,                 // start, end
    12, 11, 10, 9, 14, 13, 16, 15,          // target, exception register, slots to keep
];

/// A complete file from before the format changed.
#[rustfmt::skip]
const VERSION_1_FILE: &[u8] = &[
    b'K', b'R', b'N', 0, 1, 0,              // magic and version
    1, 0, 0, 0, b'a',                       // file name
    1, 0, 0, 0, 1, 0, 0, 0, b'g',           // globals
    2, 0, 0, 0,                             // constants
    0, 1, 0, 0, 0, b's',                    // text
    1, 1, 0, 0, 0, b'7',                    // integer
    1, 0, 0, 0,                             // functions
    1, 0, 0, 0, b'f',                       // name
    0, 0, 1, 0,                             // parameters and registers
    0, 0, 0, 0,                             // locals
    1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0,       // instructions
    1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,     // lines
];

// Positions in ONE_INSTRUCTION.
const VERSION: usize = 4;
const FILE_NAME_LENGTH: usize = 6;
const FILE_NAME: usize = 10;
const GLOBAL_COUNT: usize = 11;
const NAME_COUNT: usize = 20;
const CONSTANT_COUNT: usize = 29;
const CONSTANT_KIND: usize = 33;
const BYTES_LENGTH: usize = 44;
const TUPLE_LENGTH: usize = 65;
const FUNCTION_KIND: usize = 77;
const HAS_DOC: usize = 88;
const HAS_REST: usize = 100;
const HAS_KEYWORDS: usize = 101;
const SITE_COUNT: usize = 124;
const OP: usize = 136;
const HANDLER_COUNT: usize = 155;

/// `ONE_INSTRUCTION` with some bytes replaced, starting at `position`.
fn damaged(position: usize, replacement: &[u8]) -> Vec<u8> {
    let mut bytes = ONE_INSTRUCTION.to_vec();
    for (byte, new) in bytes.iter_mut().skip(position).zip(replacement) {
        *byte = *new;
    }
    bytes
}

#[test]
fn program_survives_a_round_trip() {
    let program = sample();
    assert_eq!(Program::from_bytes(&program.to_bytes()), Ok(program));
}

#[test]
fn layout_matches_the_format() {
    assert_eq!(one_instruction().to_bytes(), ONE_INSTRUCTION);
    assert_eq!(Program::from_bytes(ONE_INSTRUCTION), Ok(one_instruction()));
}

#[test]
fn instruction_is_eight_bytes() {
    assert_eq!(size_of::<Instruction>(), 8);
}

#[test]
fn wide_keeps_negative_values() {
    for value in [-70_000, -1, 0, 70_000, i32::MIN, i32::MAX] {
        assert_eq!(Instruction::wide(Op::Jump, 0, value).value(), value);
    }
}

#[test]
fn other_files_are_rejected() {
    for bytes in [&b""[..], b"KRN", b"KRNG = 1", b"#!/bin/sh"] {
        assert_eq!(Program::from_bytes(bytes), Err(LoadError::NotKringel));
    }
}

#[test]
fn other_versions_are_rejected() {
    for found in [2_u16, 4, u16::MAX] {
        let error = Program::from_bytes(&damaged(VERSION, &found.to_le_bytes())).unwrap_err();
        assert_eq!(error, LoadError::Version { found });
    }
}

#[test]
fn version_1_files_are_rejected() {
    let error = Program::from_bytes(VERSION_1_FILE).unwrap_err();
    assert_eq!(error, LoadError::Version { found: 1 });
    assert_eq!(
        error.to_string(),
        "this file was compiled for Kringel format 1, but this engine reads format 3; compile it again"
    );
}

#[test]
fn every_shorter_file_is_rejected() {
    let bytes = sample().to_bytes();
    for length in 0..bytes.len() {
        assert!(
            Program::from_bytes(&bytes[..length]).is_err(),
            "accepted the first {length} bytes"
        );
    }
}

#[test]
fn extra_bytes_are_rejected() {
    let mut bytes = sample().to_bytes();
    bytes.push(0);
    assert!(matches!(
        Program::from_bytes(&bytes),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn huge_length_does_not_allocate() {
    for position in [
        FILE_NAME_LENGTH,
        GLOBAL_COUNT,
        NAME_COUNT,
        BYTES_LENGTH,
        TUPLE_LENGTH,
        SITE_COUNT,
        HANDLER_COUNT,
    ] {
        assert_eq!(
            Program::from_bytes(&damaged(position, &u32::MAX.to_le_bytes())),
            Err(LoadError::Truncated)
        );
    }
    // The unknown constant kind after the count shows that nothing reads the
    // entries: reading one would give `Invalid`.
    assert_eq!(
        Program::from_bytes(&damaged(CONSTANT_COUNT, &[255, 255, 255, 255, 9])),
        Err(LoadError::Truncated)
    );
}

#[test]
fn function_kind_is_one_byte() {
    for (byte, kind) in [
        (0, FunctionKind::Plain),
        (1, FunctionKind::Generator),
        (2, FunctionKind::Coroutine),
    ] {
        let bytes = damaged(FUNCTION_KIND, &[byte]);
        assert_eq!(Program::from_bytes(&bytes).unwrap().functions[0].kind, kind);
    }
    for byte in [3, 255] {
        assert!(matches!(
            Program::from_bytes(&damaged(FUNCTION_KIND, &[byte])),
            Err(LoadError::Invalid(_))
        ));
    }
}

#[test]
fn truncated_handler_table_is_rejected() {
    for end in HANDLER_COUNT..ONE_INSTRUCTION.len() {
        assert_eq!(
            Program::from_bytes(&ONE_INSTRUCTION[..end]),
            Err(LoadError::Truncated)
        );
    }
}

#[test]
fn unknown_op_is_rejected() {
    assert!(matches!(
        Program::from_bytes(&damaged(OP, &[255])),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn unknown_constant_kind_is_rejected() {
    assert!(matches!(
        Program::from_bytes(&damaged(CONSTANT_KIND, &[9])),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn text_that_is_not_utf8_is_rejected() {
    assert!(matches!(
        Program::from_bytes(&damaged(FILE_NAME, &[0xff])),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn a_flag_is_0_or_1() {
    for position in [HAS_DOC, HAS_REST, HAS_KEYWORDS] {
        for flag in [2, 255] {
            assert_eq!(
                Program::from_bytes(&damaged(position, &[flag])),
                Err(LoadError::Invalid(format!("{flag} is not a flag")))
            );
        }
    }
}

/// These constants take one byte each, so the check of the length must allow that.
#[test]
fn constants_can_be_one_byte_long() {
    let program = Program {
        file_name: String::new(),
        globals: Vec::new(),
        names: Vec::new(),
        constants: vec![Constant::Ellipsis; 100],
        functions: Vec::new(),
    };
    assert_eq!(Program::from_bytes(&program.to_bytes()), Ok(program));
}

#[test]
fn every_operation_survives_a_round_trip() {
    let mut program = one_instruction();
    program.functions[0].instructions = Op::ALL
        .iter()
        .map(|&op| Instruction::abc(op, 1, 2, 3))
        .collect();
    assert_eq!(Program::from_bytes(&program.to_bytes()), Ok(program));
}
