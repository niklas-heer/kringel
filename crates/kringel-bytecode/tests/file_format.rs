//! Writes programs to bytes, reads them back and rejects damaged files.

use kringel_bytecode::{Constant, Function, Instruction, LineEntry, LoadError, Op, Program};

fn sample() -> Program {
    Program {
        file_name: "größe.py".to_owned(),
        globals: vec!["print".to_owned(), "add".to_owned()],
        constants: vec![
            Constant::Str("hello\n".to_owned()),
            Constant::Int("-1267650600228229401496703205376".to_owned()),
        ],
        functions: vec![
            Function {
                name: "<module>".to_owned(),
                parameters: 0,
                registers: 3,
                locals: Vec::new(),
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
                name: "add".to_owned(),
                parameters: 2,
                registers: 3,
                locals: vec!["left".to_owned(), "right".to_owned()],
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
        constants: vec![Constant::Str("s".to_owned()), Constant::Int("7".to_owned())],
        functions: vec![Function {
            name: "f".to_owned(),
            parameters: 1,
            registers: 0x0203,
            locals: vec!["x".to_owned()],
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
    b'K', b'R', b'N', 0, 1, 0,              // magic and version
    1, 0, 0, 0, b'a',                       // file name
    1, 0, 0, 0, 1, 0, 0, 0, b'g',           // globals
    2, 0, 0, 0,                             // constants
    0, 1, 0, 0, 0, b's',                    // text
    1, 1, 0, 0, 0, b'7',                    // integer
    1, 0, 0, 0,                             // functions
    1, 0, 0, 0, b'f',                       // name
    1, 0, 3, 2,                             // parameters and registers
    1, 0, 0, 0, 1, 0, 0, 0, b'x',           // locals
    1, 0, 0, 0, 26, 5, 4, 7, 6, 9, 8,       // instructions
    1, 0, 0, 0, 0, 0, 0, 0, 13, 12, 11, 10, // lines
];

// Positions in ONE_INSTRUCTION.
const VERSION: usize = 4;
const FILE_NAME_LENGTH: usize = 6;
const FILE_NAME: usize = 10;
const GLOBAL_COUNT: usize = 11;
const CONSTANT_COUNT: usize = 20;
const CONSTANT_KIND: usize = 24;
const OP: usize = 62;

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
    let error = Program::from_bytes(&damaged(VERSION, &[2, 0])).unwrap_err();
    assert_eq!(error, LoadError::Version { found: 2 });
    assert_eq!(
        error.to_string(),
        "this file was compiled for Kringel format 2, but this engine reads format 1; compile it again"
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
    for position in [FILE_NAME_LENGTH, GLOBAL_COUNT] {
        assert_eq!(
            Program::from_bytes(&damaged(position, &u32::MAX.to_le_bytes())),
            Err(LoadError::Truncated)
        );
    }
    // The unknown constant kind after the count shows that nothing reads the
    // entries: reading one would give `Invalid`.
    assert_eq!(
        Program::from_bytes(&damaged(CONSTANT_COUNT, &[255, 255, 255, 255, 2])),
        Err(LoadError::Truncated)
    );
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
        Program::from_bytes(&damaged(CONSTANT_KIND, &[2])),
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
