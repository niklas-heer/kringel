//! Breaks one rule at a time and expects the program to be rejected.

#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

use std::panic::catch_unwind;

use kringel_bytecode::{Constant, Function, Instruction, LineEntry, LoadError, Op, Program, load};

// Sizes of the function that `with_instructions` changes.
const REGISTERS: u16 = 5;
const LOCALS: u16 = 3;

/// A valid program that uses every instruction.
fn valid() -> Program {
    Program {
        file_name: "valid.py".to_owned(),
        globals: vec!["print".to_owned(), "f".to_owned()],
        constants: vec![
            Constant::Str("hello".to_owned()),
            Constant::Int("-1267650600228229401496703205376".to_owned()),
        ],
        functions: vec![
            Function {
                name: "<module>".to_owned(),
                parameters: 0,
                registers: 4,
                locals: Vec::new(),
                instructions: vec![
                    Instruction::wide(Op::MakeFunction, 0, 1),
                    Instruction::wide(Op::StoreGlobal, 0, 1),
                    Instruction::wide(Op::LoadGlobal, 1, 0),
                    Instruction::wide(Op::LoadConst, 2, 1),
                    Instruction::wide(Op::LoadInt, 3, -5),
                    Instruction::abc(Op::Call, 0, 1, 2),
                    Instruction::wide(Op::LoadSpecial, 0, 2),
                    Instruction::wide(Op::JumpIfTrue, 0, -8),
                    Instruction::abc(Op::Return, 0, 0, 0),
                ],
                lines: vec![
                    LineEntry { start: 0, line: 1 },
                    LineEntry { start: 2, line: 7 },
                    LineEntry { start: 8, line: 9 },
                ],
            },
            Function {
                name: "f".to_owned(),
                parameters: 2,
                registers: REGISTERS,
                locals: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
                instructions: vec![
                    Instruction::abc(Op::CheckLocal, 2, 0, 0),
                    Instruction::abc(Op::Move, 3, 0, 0),
                    Instruction::abc(Op::Add, 4, 0, 1),
                    Instruction::abc(Op::Sub, 4, 4, 1),
                    Instruction::abc(Op::Mul, 4, 4, 1),
                    Instruction::abc(Op::FloorDiv, 4, 4, 1),
                    Instruction::abc(Op::Mod, 4, 4, 1),
                    Instruction::abc(Op::Pow, 4, 4, 1),
                    Instruction::abc(Op::Eq, 4, 4, 1),
                    Instruction::abc(Op::Ne, 4, 4, 1),
                    Instruction::abc(Op::Lt, 4, 4, 1),
                    Instruction::abc(Op::Le, 4, 4, 1),
                    Instruction::abc(Op::Gt, 4, 4, 1),
                    Instruction::abc(Op::Ge, 4, 4, 1),
                    Instruction::abc(Op::Neg, 4, 4, 0),
                    Instruction::abc(Op::Not, 4, 4, 0),
                    Instruction::wide(Op::JumpIfFalse, 4, 1),
                    Instruction::abc(Op::Return, 4, 0, 0),
                    Instruction::wide(Op::Jump, 0, -19),
                ],
                lines: vec![LineEntry { start: 0, line: 2 }],
            },
        ],
    }
}

/// `valid` with other instructions in its second function.
fn with_instructions(instructions: Vec<Instruction>) -> Program {
    let mut program = valid();
    program.functions[1].instructions = instructions;
    program
}

/// `valid` with one instruction and a `Return` in its second function.
fn with_instruction(instruction: Instruction) -> Program {
    with_instructions(vec![instruction, Instruction::abc(Op::Return, 0, 0, 0)])
}

#[track_caller]
fn assert_accepted(program: &Program) {
    let verified = program.clone().verify().unwrap();
    assert_eq!(verified.program(), program);
}

/// Checks the reason too, so that a test cannot pass because of another rule.
#[track_caller]
fn assert_rejected(program: &Program, expected: &str) {
    let Err(LoadError::Invalid(reason)) = program.clone().verify() else {
        panic!("not rejected as invalid: {program:?}");
    };
    assert!(
        reason.contains(expected),
        "expected {expected:?} in {reason:?}"
    );
}

#[test]
fn valid_program_is_accepted() {
    assert_accepted(&valid());
    let loaded = load(&valid().to_bytes()).unwrap();
    assert_eq!(loaded.program(), &valid());
    assert_eq!(loaded.to_bytes(), valid().to_bytes());
}

#[test]
fn load_rejects_what_either_step_rejects() {
    assert_eq!(load(b"KRN\0"), Err(LoadError::Truncated));
    let mut program = valid();
    program.functions.clear();
    assert!(matches!(
        load(&program.to_bytes()),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn message_names_the_function_and_instruction() {
    let error = with_instruction(Instruction::abc(Op::Add, 0, 5, 0))
        .verify()
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "this compiled Kringel file is damaged: \
         function 1 \"f\", instruction 0 Add: register 5 is out of range"
    );
}

#[test]
fn module_body_must_exist() {
    let mut program = valid();
    program.functions.clear();
    assert_rejected(&program, "no module body");
}

#[test]
fn module_body_takes_no_parameters() {
    let mut program = valid();
    program.functions[0].parameters = 1;
    program.functions[0].locals = vec!["a".to_owned()];
    assert_rejected(&program, "module body has parameters");
}

#[test]
fn parameters_are_locals() {
    let mut program = valid();
    program.functions[1].parameters = LOCALS;
    assert_accepted(&program);
    program.functions[1].parameters = LOCALS + 1;
    assert_rejected(&program, "more parameters than locals");
}

#[test]
fn locals_are_registers() {
    let mut program = with_instruction(Instruction::abc(Op::Return, 0, 0, 0));
    program.functions[1].registers = LOCALS;
    assert_accepted(&program);
    program.functions[1].registers = LOCALS - 1;
    assert_rejected(&program, "more locals than registers");
}

#[test]
fn registers_are_in_range() {
    let last = REGISTERS - 1;
    let a = [
        Op::LoadConst,
        Op::LoadInt,
        Op::LoadSpecial,
        Op::LoadGlobal,
        Op::StoreGlobal,
        Op::JumpIfFalse,
        Op::JumpIfTrue,
        Op::MakeFunction,
        Op::Return,
    ];
    let a_and_b = [Op::Move, Op::Neg, Op::Not];
    let a_b_and_c = [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::FloorDiv,
        Op::Mod,
        Op::Pow,
        Op::Eq,
        Op::Ne,
        Op::Lt,
        Op::Le,
        Op::Gt,
        Op::Ge,
    ];
    for op in a.into_iter().chain(a_and_b).chain(a_b_and_c) {
        assert_accepted(&with_instruction(Instruction::abc(op, last, 0, 0)));
        for register in [REGISTERS, u16::MAX] {
            let instruction = Instruction::abc(op, register, 0, 0);
            assert_rejected(
                &with_instruction(instruction),
                &format!("register {register} is out of range"),
            );
        }
    }
    for op in a_and_b.into_iter().chain(a_b_and_c) {
        assert_accepted(&with_instruction(Instruction::abc(op, 0, last, 0)));
        for register in [REGISTERS, u16::MAX] {
            let instruction = Instruction::abc(op, 0, register, 0);
            assert_rejected(
                &with_instruction(instruction),
                &format!("register {register} is out of range"),
            );
        }
    }
    for op in a_b_and_c {
        assert_accepted(&with_instruction(Instruction::abc(op, 0, 0, last)));
        for register in [REGISTERS, u16::MAX] {
            let instruction = Instruction::abc(op, 0, 0, register);
            assert_rejected(
                &with_instruction(instruction),
                &format!("register {register} is out of range"),
            );
        }
    }
}

#[test]
fn call_registers_are_in_range() {
    for (a, b, c) in [(4, 0, 0), (0, 4, 0), (0, 0, 4), (0, 2, 2)] {
        assert_accepted(&with_instruction(Instruction::abc(Op::Call, a, b, c)));
    }
    // The last two sums do not fit in 16 bits.
    for (a, b, c, register) in [
        (5, 0, 0, 5),
        (0, 5, 0, 5),
        (0, 0, 5, 5),
        (0, 2, 3, 5),
        (0, 4, u16::MAX, 65_539),
        (0, u16::MAX, u16::MAX, 131_070),
    ] {
        let instruction = Instruction::abc(Op::Call, a, b, c);
        assert_rejected(
            &with_instruction(instruction),
            &format!("register {register} is out of range"),
        );
    }
}

#[test]
fn indexes_are_in_range() {
    for (op, table) in [
        (Op::LoadConst, "constant"),
        (Op::LoadGlobal, "global"),
        (Op::StoreGlobal, "global"),
        (Op::MakeFunction, "function"),
    ] {
        // Each table in `valid` has two entries.
        for index in [0, 1] {
            assert_accepted(&with_instruction(Instruction::wide(op, 0, index)));
        }
        for index in [2, -1, i32::MIN, i32::MAX] {
            assert_rejected(
                &with_instruction(Instruction::wide(op, 0, index)),
                &format!("{table} {index} is out of range"),
            );
        }
    }
}

#[test]
fn special_values_are_known() {
    for value in 0..=2 {
        assert_accepted(&with_instruction(Instruction::wide(
            Op::LoadSpecial,
            0,
            value,
        )));
    }
    for value in [3, -1, i32::MIN, i32::MAX] {
        assert_rejected(
            &with_instruction(Instruction::wide(Op::LoadSpecial, 0, value)),
            "special value",
        );
    }
}

#[test]
fn check_local_names_a_local() {
    assert_accepted(&with_instruction(Instruction::abc(
        Op::CheckLocal,
        LOCALS - 1,
        0,
        0,
    )));
    // This register exists, but it is not a local.
    assert_rejected(
        &with_instruction(Instruction::abc(Op::CheckLocal, LOCALS, 0, 0)),
        "local 3 is out of range",
    );
}

#[test]
fn jumps_stay_in_the_function() {
    for op in [Op::Jump, Op::JumpIfFalse, Op::JumpIfTrue] {
        let jump_in_the_middle = |value| {
            with_instructions(vec![
                Instruction::wide(Op::LoadInt, 0, 0),
                Instruction::wide(op, 0, value),
                Instruction::abc(Op::Return, 0, 0, 0),
            ])
        };
        for value in [-2, -1, 0] {
            assert_accepted(&jump_in_the_middle(value));
        }
        for value in [-3, 1, i32::MIN, i32::MAX] {
            assert_rejected(&jump_in_the_middle(value), "jump leaves the function");
        }
    }
}

#[test]
fn jump_operand_a_is_not_a_register() {
    assert_accepted(&with_instruction(Instruction::wide(Op::Jump, u16::MAX, 0)));
}

#[test]
fn last_instruction_does_not_fall_through() {
    let after = "the last instruction is not Return or Jump";
    assert_accepted(&with_instructions(vec![Instruction::wide(Op::Jump, 0, -1)]));
    assert_rejected(&with_instructions(Vec::new()), after);
    for instruction in [
        Instruction::abc(Op::Add, 0, 0, 0),
        Instruction::wide(Op::JumpIfFalse, 0, -1),
        Instruction::wide(Op::JumpIfTrue, 0, -1),
    ] {
        assert_rejected(&with_instructions(vec![instruction]), after);
    }
}

#[test]
fn lines_cover_the_function_in_order() {
    let with_starts = |starts: &[u32]| {
        let mut program = valid();
        program.functions[0].lines = starts
            .iter()
            .map(|&start| LineEntry { start, line: 1 })
            .collect();
        program
    };
    assert_accepted(&with_starts(&[0]));
    assert_accepted(&with_starts(&[0, 8]));
    assert_rejected(&with_starts(&[]), "line table does not start");
    assert_rejected(&with_starts(&[1, 2]), "line table does not start");
    assert_rejected(&with_starts(&[0, 5, 4]), "line table is not sorted");
    assert_rejected(&with_starts(&[0, 9]), "line table goes past");
    assert_rejected(&with_starts(&[0, u32::MAX]), "line table goes past");
}

#[test]
fn integers_are_decimal() {
    let with_digits = |digits: &str| {
        let mut program = valid();
        program.constants[1] = Constant::Int(digits.to_owned());
        program
    };
    for digits in ["0", "-1", "12345678901234567890"] {
        assert_accepted(&with_digits(digits));
    }
    for digits in ["", "-", "--1", "+1", "1-", "1_000", " 1", "0x1", "1.0", "٣"] {
        assert_rejected(&with_digits(digits), "constant 1 is not an integer");
    }
}

/// Xorshift, a small random generator. The state must not be zero.
struct Random(u64);

impl Random {
    const fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        let limit = u64::try_from(limit).unwrap();
        usize::try_from(self.next().rem_euclid(limit)).unwrap()
    }

    const fn byte(&mut self) -> u8 {
        self.next().to_be_bytes()[0]
    }
}

#[test]
fn damaged_files_never_panic() {
    const SEED: u64 = 0x4b52_4e47_2026_1231;
    // Miri is far slower than a normal test run.
    const CHANGES: usize = if cfg!(miri) { 200 } else { 20_000 };

    let original = valid().to_bytes();
    let mut random = Random(SEED);
    let mut accepted: usize = 0;
    let mut rejected_by_verify: usize = 0;
    for change in 0..CHANGES {
        // Damage a fresh copy each time. Otherwise the start of the file soon
        // breaks and the later checks never run.
        let mut bytes = original.clone();
        let position = random.below(bytes.len());
        let byte = random.byte();
        bytes[position] = byte;
        // These are the two steps of `load`, kept apart to see which one fails.
        let result = catch_unwind(|| Program::from_bytes(&bytes).map(Program::verify))
            .unwrap_or_else(|_| {
                panic!(
                    "loading panicked: seed {SEED:#x}, change {change}, byte {position} = {byte}"
                )
            });
        match result {
            Ok(Ok(_)) => accepted += 1,
            Ok(Err(_)) => rejected_by_verify += 1,
            Err(_) => {}
        }
    }
    // Both must occur, or the test does not reach the checks in `verify`.
    assert!(
        accepted > 0 && rejected_by_verify > 0,
        "of {CHANGES} files, verify accepted {accepted} and rejected {rejected_by_verify}, seed {SEED:#x}"
    );
}
