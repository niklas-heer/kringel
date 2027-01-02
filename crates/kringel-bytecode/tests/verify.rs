//! Breaks one rule at a time and expects the program to be rejected.

#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod promises;

use std::collections::HashMap;
use std::panic::catch_unwind;

use kringel_bytecode::{
    Constant, ExceptionHandler, Function, FunctionKind, Instruction, LineEntry, LoadError, Op,
    Program, ProgramIdentity, VerifiedProgram, load,
};

// Sizes of the function that `with_instructions` changes.
const REGISTERS: u16 = 5;
const LOCALS: u16 = 3;
const SITES: u16 = 2;

// Positions in the constants of `valid`.
const INTEGER: usize = 1;
const TUPLE: usize = 2;
const KEYWORD_NAMES: i32 = 3;
const KEYWORD_NAMES_AND_NUMBER: i32 = 4;

fn texts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|&text| text.to_owned()).collect()
}

/// A function without parameters.
fn function(name: &str, registers: u16, instructions: Vec<Instruction>) -> Function {
    Function {
        name: name.to_owned(),
        kind: FunctionKind::Plain,
        handlers: Vec::new(),
        qualified_name: name.to_owned(),
        doc: None,
        positional_only: 0,
        positional: 0,
        keyword_only: 0,
        has_rest: false,
        has_keywords: false,
        registers,
        locals: Vec::new(),
        first_free: 0,
        free: Vec::new(),
        sites: Vec::new(),
        instructions,
        lines: vec![LineEntry { start: 0, line: 1 }],
    }
}

/// A valid program that uses every supported instruction.
fn valid() -> Program {
    Program {
        file_name: "valid.py".to_owned(),
        globals: texts(&["print", "f"]),
        names: texts(&["x", "y"]),
        constants: vec![
            Constant::Str("hello".to_owned()),
            Constant::Int("-100000000000000000000000000".to_owned()),
            Constant::Tuple(vec![1, 0]),
            Constant::Tuple(vec![0, 0]),
            Constant::Tuple(vec![0, 1]),
            Constant::Bytes(vec![0xff]),
            Constant::Float(f64::NAN.to_bits()),
            Constant::Ellipsis,
        ],
        functions: vec![
            Function {
                lines: vec![
                    LineEntry { start: 0, line: 1 },
                    LineEntry { start: 2, line: 7 },
                    LineEntry { start: 8, line: 9 },
                ],
                ..function(
                    "<module>",
                    4,
                    vec![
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
                )
            },
            Function {
                positional: 2,
                locals: texts(&["a", "b", "c"]),
                first_free: LOCALS,
                free: texts(&["outer"]),
                sites: vec![0, 1],
                ..function(
                    "f",
                    REGISTERS,
                    vec![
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
                )
            },
            Function {
                doc: Some("Uses the instructions for objects.".to_owned()),
                positional_only: 1,
                positional: 2,
                keyword_only: 1,
                has_rest: true,
                has_keywords: true,
                locals: texts(&["a", "b", "c", "rest", "keywords", "other"]),
                first_free: 7,
                free: texts(&["outer"]),
                sites: vec![1, 0, 1],
                ..function("objects", 12, object_instructions())
            },
            class_body_function(),
        ],
    }
}

fn class_body_function() -> Function {
    Function {
        positional: 1,
        locals: texts(&["namespace"]),
        first_free: 1,
        ..function(
            "C",
            2,
            vec![
                Instruction::wide(Op::LoadNamespace, 1, 0),
                Instruction::wide(Op::JumpIfSet, 1, 1),
                Instruction::wide(Op::LoadGlobal, 1, 0),
                Instruction::wide(Op::StoreNamespace, 1, 1),
                Instruction::wide(Op::DeleteNamespace, 0, 1),
                Instruction::abc(Op::Return, 1, 0, 0),
            ],
        )
    }
}

/// Every instruction of format 2 that does not need a class body.
fn object_instructions() -> Vec<Instruction> {
    let mut instructions = vec![
        Instruction::wide(Op::LoadSpecial, 8, 4),
        Instruction::wide(Op::StoreGlobal, 8, 0),
        Instruction::wide(Op::DeleteGlobal, 0, 0),
        Instruction::abc(Op::DeleteLocal, 5, 0, 0),
        Instruction::abc(Op::MakeCell, 5, 0, 0),
        Instruction::abc(Op::MakeCell, 0, 1, 0),
        Instruction::abc(Op::LoadCell, 8, 7, 0),
        Instruction::abc(Op::StoreCell, 5, 8, 0),
        Instruction::abc(Op::DeleteCell, 5, 0, 0),
        Instruction::abc(Op::GetIter, 8, 1, 0),
        Instruction::abc(Op::ForIter, 9, 8, 0),
        Instruction::wide(Op::Jump, 0, 3),
        Instruction::abc(Op::Unpack, 9, 9, 3),
        Instruction::abc(Op::UnpackRest, 9, 9, 0x0101),
        Instruction::wide(Op::Jump, 0, -5),
        Instruction::abc(Op::BuildSlice, 8, 9, 0),
        Instruction::abc(Op::GetLen, 8, 9, 0),
        Instruction::abc(Op::MatchSequence, 8, 9, 0),
        Instruction::abc(Op::MatchMapping, 8, 9, 0),
        Instruction::abc(Op::MatchKeys, 8, 9, 10),
        Instruction::abc(Op::MatchClass, 8, 9, 1),
        Instruction::abc(Op::FormatValue, 8, 9, 0b110),
        Instruction::abc(Op::GetAttr, 8, 1, 0),
        Instruction::abc(Op::SetAttr, 8, 1, 1),
        Instruction::wide(Op::DeleteAttr, 8, 1),
        Instruction::wide(Op::Import, 8, 1),
        Instruction::abc(Op::LoadMethod, 8, 1, 2),
        Instruction::abc(Op::CallMethod, 8, 8, 2),
        Instruction::abc(Op::CallKeywords, 8, 8, 3),
        Instruction::wide(Op::KeywordNames, 0, KEYWORD_NAMES),
        Instruction::abc(Op::CallSpread, 8, 8, 1),
        Instruction::abc(Op::SetClosure, 8, 7, 1),
        Instruction::abc(Op::MakeClass, 8, 8, 1),
        Instruction::abc(Op::BindSpecial, 8, 8, 0),
        Instruction::abc(Op::BindSpecial, 8, 8, 1),
        Instruction::abc(Op::ExcInfo, 9, 11, 0),
        Instruction::abc(Op::PushNoExc, 0, 0, 0),
        Instruction::abc(Op::PopExc, 0, 0, 0),
        Instruction::abc(Op::RaiseAssertion, 8, 1, 0),
        Instruction::abc(Op::Raise, 8, 2, 0),
        Instruction::abc(Op::Reraise, 0, 0, 0),
    ];
    instructions.extend(
        TWO_REGISTERS
            .into_iter()
            .chain(THREE_REGISTERS)
            .chain(BUILD)
            .chain([Op::BuildDict])
            .map(|op| Instruction::abc(op, 8, 9, 1)),
    );
    instructions.push(Instruction::abc(Op::Return, 8, 0, 0));
    instructions
}

/// Instructions that use only the registers `a` and `b`.
const TWO_REGISTERS: [Op; 20] = [
    Op::Move,
    Op::Neg,
    Op::Not,
    Op::LoadCell,
    Op::StoreCell,
    Op::Pos,
    Op::Invert,
    Op::GetIter,
    Op::ListAppend,
    Op::SetAdd,
    Op::ListExtend,
    Op::SetUpdate,
    Op::DictUpdate,
    Op::KeywordsUpdate,
    Op::ListToTuple,
    Op::DeleteItem,
    Op::SetDefaults,
    Op::SetKeywordDefaults,
    Op::SetAnnotations,
    // With `c = 0`, this uses no other register.
    Op::FormatValue,
];

/// Instructions that use the registers `a`, `b` and `c`.
const THREE_REGISTERS: [Op; 41] = [
    Op::ImportFrom,
    Op::CheckExc,
    Op::Add,
    Op::Sub,
    Op::Mul,
    Op::FloorDiv,
    Op::Mod,
    Op::Pow,
    Op::TrueDiv,
    Op::MatMul,
    Op::LShift,
    Op::RShift,
    Op::And,
    Op::Or,
    Op::Xor,
    Op::InPlaceAdd,
    Op::InPlaceSub,
    Op::InPlaceMul,
    Op::InPlaceFloorDiv,
    Op::InPlaceMod,
    Op::InPlacePow,
    Op::InPlaceTrueDiv,
    Op::InPlaceMatMul,
    Op::InPlaceLShift,
    Op::InPlaceRShift,
    Op::InPlaceAnd,
    Op::InPlaceOr,
    Op::InPlaceXor,
    Op::Eq,
    Op::Ne,
    Op::Lt,
    Op::Le,
    Op::Gt,
    Op::Ge,
    Op::Is,
    Op::IsNot,
    Op::In,
    Op::NotIn,
    Op::DictSet,
    Op::GetItem,
    Op::SetItem,
];

/// Instructions that use the register `a` and `c` registers from `b` on.
const BUILD: [Op; 5] = [
    Op::BuildList,
    Op::BuildTuple,
    Op::BuildSet,
    Op::BuildString,
    Op::SetClosure,
];

/// `valid` with other instructions in its second function.
///
/// The other functions only return, because Miri takes long to check all of
/// `valid` for each test case.
fn with_instructions(instructions: Vec<Instruction>) -> Program {
    let mut program = valid();
    for function in &mut program.functions {
        function.instructions = vec![Instruction::abc(Op::Return, 0, 0, 0)];
        function.lines = vec![LineEntry { start: 0, line: 1 }];
    }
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
fn clones_share_a_program_but_verifying_the_same_contents_creates_a_new_identity() {
    let original = valid().verify().unwrap();
    let clone = original.clone();
    let independent = valid().verify().unwrap();
    assert!(std::ptr::eq(original.program(), clone.program()));
    assert_eq!(original.identity(), clone.identity());
    assert_eq!(original, independent);
    assert_ne!(original.identity(), independent.identity());

    let bytes = original.to_bytes();
    let loaded = load(&bytes).unwrap();
    assert_eq!(loaded, original);
    assert_ne!(loaded.identity(), original.identity());
}

#[test]
fn identity_lookup_survives_the_last_program_owner() {
    let original = valid().verify().unwrap();
    let key = original.identity();
    let entries = HashMap::from([(key.clone(), 42)]);
    let clone = original.clone();
    drop(original);
    assert_eq!(entries.get(&clone.identity()), Some(&42));
    drop(clone);
    assert_eq!(entries.get(&key), Some(&42));

    let later = valid().verify().unwrap().identity();
    assert_ne!(key, later);
    assert!(!entries.contains_key(&later));
}

#[test]
fn programs_and_identities_can_cross_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<VerifiedProgram>();
    assert_send_sync::<ProgramIdentity>();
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
fn valid_program_uses_every_supported_instruction() {
    let mut program = valid();
    program.functions.push(Function {
        kind: FunctionKind::Generator,
        ..function(
            "g",
            3,
            vec![
                Instruction::abc(Op::Delegate, 1, 0, 0),
                Instruction::abc(Op::Send, 0, 1, 2),
                Instruction::wide(Op::Jump, 0, 2),
                Instruction::abc(Op::Yield, 0, 2, 0),
                Instruction::wide(Op::Jump, 0, -4),
                Instruction::abc(Op::Return, 0, 0, 0),
            ],
        )
    });
    assert_accepted(&program);
    let used: Vec<Op> = program
        .functions
        .iter()
        .flat_map(|function| &function.instructions)
        .map(|instruction| instruction.op)
        .collect();
    for op in Op::ALL {
        assert!(used.contains(op), "{op:?} is missing");
    }
}

#[test]
fn module_body_takes_no_parameters() {
    let changes: [fn(&mut Function); 4] = [
        |module| module.positional = 1,
        |module| module.keyword_only = 1,
        |module| module.has_rest = true,
        |module| module.has_keywords = true,
    ];
    for change in changes {
        let mut program = valid();
        let module = &mut program.functions[0];
        module.locals = texts(&["a"]);
        module.first_free = 1;
        assert_accepted(&program);
        change(&mut program.functions[0]);
        assert_rejected(&program, "module body has parameters");
    }
}

#[test]
fn module_body_has_no_free_names() {
    let mut program = valid();
    program.functions[0].free = texts(&["a"]);
    assert_rejected(&program, "module body has free names");
}

#[test]
fn positional_only_parameters_are_positional() {
    let mut program = valid();
    program.functions[1].positional_only = 2;
    assert_accepted(&program);
    program.functions[1].positional_only = 3;
    assert_rejected(
        &program,
        "more positional-only parameters than positional ones",
    );
}

#[test]
fn parameters_are_locals() {
    // Positional, keyword-only, `*args` and `**kwargs`, for three locals.
    let with_parameters = |(positional, keyword_only, has_rest, has_keywords)| {
        let mut program = valid();
        let function = &mut program.functions[1];
        function.positional = positional;
        function.keyword_only = keyword_only;
        function.has_rest = has_rest;
        function.has_keywords = has_keywords;
        program
    };
    for parameters in [
        (LOCALS, 0, false, false),
        (0, LOCALS, false, false),
        (1, 1, true, false),
        (1, 1, false, true),
        (1, 0, true, true),
    ] {
        assert_accepted(&with_parameters(parameters));
    }
    // The sums of the last three do not fit in 16 bits.
    for parameters in [
        (LOCALS + 1, 0, false, false),
        (0, LOCALS + 1, false, false),
        (LOCALS, 0, true, false),
        (LOCALS, 0, false, true),
        (1, 1, true, true),
        (u16::MAX, 1, false, false),
        (u16::MAX, u16::MAX, true, true),
        (u16::MAX, 0, true, true),
    ] {
        assert_rejected(&with_parameters(parameters), "more parameters than locals");
    }
}

#[test]
fn locals_come_before_free_names() {
    let mut program = valid();
    program.functions[1].first_free = LOCALS + 1;
    assert_accepted(&program);
    program.functions[1].first_free = LOCALS - 1;
    assert_rejected(&program, "more locals than registers before the free names");
}

#[test]
fn free_names_are_registers() {
    let with_free = |first_free: u16, count: usize| {
        let mut program = valid();
        program.functions[1].first_free = first_free;
        program.functions[1].free = vec!["outer".to_owned(); count];
        program
    };
    assert_accepted(&with_free(LOCALS, 2));
    assert_accepted(&with_free(REGISTERS, 0));
    // The last sum does not fit in 16 bits.
    for (first_free, count) in [
        (LOCALS, 3),
        (REGISTERS, 1),
        (REGISTERS + 1, 0),
        (u16::MAX, 5),
    ] {
        assert_rejected(
            &with_free(first_free, count),
            "more free names than registers",
        );
    }
}

#[test]
fn locals_are_registers() {
    let mut program = with_instruction(Instruction::abc(Op::Return, 0, 0, 0));
    program.functions[1].free.clear();
    program.functions[1].registers = LOCALS;
    assert_accepted(&program);
    program.functions[1].registers = LOCALS - 1;
    assert_rejected(&program, "more free names than registers");
}

#[test]
fn sites_name_attributes() {
    let mut program = valid();
    program.functions[1].sites = vec![1, 2];
    assert_rejected(&program, "name 2 is out of range");
    program.functions[1].sites = vec![u32::MAX];
    assert_rejected(&program, "name 4294967295 is out of range");
}

/// The engine keeps what an instruction has found at its site.
#[test]
fn attribute_instructions_do_not_share_sites() {
    let with_sites = |first, second| {
        with_instructions(vec![
            Instruction::abc(Op::GetAttr, 0, 0, first),
            Instruction::abc(Op::SetAttr, 0, 0, second),
            Instruction::abc(Op::Return, 0, 0, 0),
        ])
    };
    assert_accepted(&with_sites(0, 1));
    assert_accepted(&with_sites(1, 0));
    assert_rejected(&with_sites(1, 1), "another instruction uses site 1");
}

#[test]
fn registers_are_in_range() {
    let last = REGISTERS - 1;
    // Their other operands are 0, which is valid for each of them.
    let one_register = [
        Op::LoadConst,
        Op::LoadInt,
        Op::LoadSpecial,
        Op::LoadGlobal,
        Op::StoreGlobal,
        Op::JumpIfFalse,
        Op::JumpIfTrue,
        Op::JumpIfSet,
        Op::MakeFunction,
        Op::MakeCell,
        Op::DeleteCell,
        Op::DeleteAttr,
        Op::Import,
        Op::Return,
    ];
    let attributes = [Op::GetAttr, Op::SetAttr];
    let two_registers = TWO_REGISTERS.into_iter().chain(attributes);
    let calls = [
        Op::Call,
        Op::CallMethod,
        Op::CallSpread,
        Op::MakeClass,
        Op::BuildSlice,
        Op::BuildDict,
    ];
    let a = one_register
        .into_iter()
        .chain(two_registers.clone())
        .chain(THREE_REGISTERS)
        .chain(BUILD)
        .chain(calls);
    // These write to registers from `a` on.
    let b = two_registers
        .chain(THREE_REGISTERS)
        .chain([Op::Unpack, Op::LoadMethod]);
    // Creating a program for each of the many cases takes long under Miri.
    let mut program = with_instruction(Instruction::abc(Op::Return, 0, 0, 0));
    for (operand, ops) in [
        (0, a.collect::<Vec<_>>()),
        (1, b.collect()),
        (2, THREE_REGISTERS.to_vec()),
    ] {
        let instruction = |op, register| {
            let mut operands = [0; 3];
            operands[operand] = register;
            let [a, b, c] = operands;
            Instruction::abc(op, a, b, c)
        };
        for op in ops {
            program.functions[1].instructions[0] = instruction(op, last);
            assert_accepted(&program);
            for register in [REGISTERS, u16::MAX] {
                program.functions[1].instructions[0] = instruction(op, register);
                assert_rejected(
                    &program,
                    &format!("{op:?}: register {register} is out of range"),
                );
            }
        }
    }
}

/// Checks instructions with several registers in a row. The reason names the
/// highest one.
#[track_caller]
fn assert_highest_register(op: Op, accepted: &[[u16; 3]], rejected: &[([u16; 3], u32)]) {
    for &[a, b, c] in accepted {
        assert_accepted(&with_instruction(Instruction::abc(op, a, b, c)));
    }
    for &([a, b, c], register) in rejected {
        assert_rejected(
            &with_instruction(Instruction::abc(op, a, b, c)),
            &format!("{op:?}: register {register} is out of range"),
        );
    }
}

/// Checks instructions with a counted range, which may be empty.
#[track_caller]
fn assert_range(op: Op, accepted: &[[u16; 3]], rejected: &[([u16; 3], u32)]) {
    for &[a, b, c] in accepted {
        assert_accepted(&with_instruction(Instruction::abc(op, a, b, c)));
    }
    for &([a, b, c], end) in rejected {
        assert_rejected(
            &with_instruction(Instruction::abc(op, a, b, c)),
            &format!("{op:?}: the registers up to {end} are out of range"),
        );
    }
}

#[test]
fn unpack_targets_are_in_range() {
    assert_range(
        Op::Unpack,
        &[[0, 0, 5], [4, 0, 1], [5, 0, 0]],
        // The sum of the last one does not fit in 16 bits.
        &[
            ([0, 0, 6], 6),
            ([4, 0, 2], 6),
            ([6, 0, 0], 6),
            ([u16::MAX, 0, u16::MAX], 131_070),
        ],
    );
}

#[test]
fn unpack_rest_targets_are_in_range() {
    // The high byte of `c` counts the targets before the star.
    assert_range(
        Op::UnpackRest,
        &[[4, 0, 0], [0, 0, 0x0400], [0, 0, 0x0004], [1, 0, 0x0102]],
        &[
            ([5, 0, 0], 6),
            ([0, 0, 0x0500], 6),
            ([0, 0, 0x0005], 6),
            ([1, 0, 0x0202], 6),
            ([u16::MAX, 0, u16::MAX], 66_046),
        ],
    );
    assert_highest_register(Op::UnpackRest, &[[0, 4, 0]], &[([0, 5, 0], 5)]);
}

#[test]
fn build_ranges_are_in_range() {
    for op in BUILD {
        assert_range(
            op,
            &[[0, 0, 5], [4, 4, 1], [0, 5, 0]],
            &[
                ([0, 0, 6], 6),
                ([0, 4, 2], 6),
                ([0, 6, 0], 6),
                ([0, u16::MAX, u16::MAX], 131_070),
            ],
        );
    }
    // Each entry takes two registers.
    assert_range(
        Op::BuildDict,
        &[[0, 1, 2], [4, 3, 1], [0, 5, 0]],
        &[
            ([0, 0, 3], 6),
            ([0, 4, 1], 6),
            ([0, 6, 0], 6),
            ([0, u16::MAX, u16::MAX], 196_605),
        ],
    );
}

#[test]
fn build_slice_reads_three_registers() {
    assert_highest_register(
        Op::BuildSlice,
        &[[4, 2, 0]],
        &[([0, 3, 0], 5), ([0, u16::MAX, 0], 65_537)],
    );
}

#[test]
fn format_value_reads_a_specification_only_if_there_is_one() {
    assert_highest_register(
        Op::FormatValue,
        &[[0, 4, 0], [0, 4, 3], [0, 3, 4], [0, 3, 7]],
        &[
            ([0, 5, 0], 5),
            ([0, 4, 4], 5),
            ([0, 4, 7], 5),
            ([0, u16::MAX, 4], 65_536),
        ],
    );
    for c in [8, u16::MAX] {
        assert_rejected(
            &with_instruction(Instruction::abc(Op::FormatValue, 0, 0, c)),
            &format!("format option {c} is out of range"),
        );
    }
}

#[test]
fn load_method_writes_two_registers() {
    assert_highest_register(
        Op::LoadMethod,
        &[[3, 4, 1]],
        &[([4, 0, 0], 5), ([u16::MAX, 0, 0], 65_536)],
    );
}

#[test]
fn call_method_registers_are_in_range() {
    assert_highest_register(
        Op::CallMethod,
        &[[4, 0, 3], [0, 3, 0], [0, 1, 2]],
        &[
            ([0, 4, 0], 5),
            ([0, 0, 4], 5),
            ([0, 2, 2], 5),
            ([0, u16::MAX, u16::MAX], 131_071),
        ],
    );
}

#[test]
fn call_spread_registers_are_in_range() {
    assert_highest_register(
        Op::CallSpread,
        &[[4, 3, 0], [4, 2, 1]],
        &[([0, 4, 0], 5), ([0, 3, 1], 5), ([0, u16::MAX, 1], 65_537)],
    );
}

#[test]
fn make_class_registers_are_in_range() {
    assert_highest_register(
        Op::MakeClass,
        &[[4, 2, 0], [4, 1, 1]],
        &[([0, 3, 0], 5), ([0, 2, 1], 5), ([0, u16::MAX, 1], 65_538)],
    );
}

#[test]
fn flags_are_0_or_1() {
    for op in [Op::CallSpread, Op::MakeClass] {
        for c in [2, u16::MAX] {
            assert_rejected(
                &with_instruction(Instruction::abc(op, 0, 0, c)),
                &format!("flag {c} is out of range"),
            );
        }
    }
    for op in [Op::MakeCell, Op::RaiseAssertion] {
        for b in [0, 1] {
            assert_accepted(&with_instruction(Instruction::abc(op, 0, b, 0)));
        }
        for b in [2, u16::MAX] {
            assert_rejected(
                &with_instruction(Instruction::abc(op, 0, b, 0)),
                &format!("flag {b} is out of range"),
            );
        }
    }
}

#[test]
fn assertion_message_is_a_register() {
    assert_highest_register(
        Op::RaiseAssertion,
        // Without a message, `a` is not used.
        &[[4, 1, 0], [5, 0, 0]],
        &[([5, 1, 0], 5), ([u16::MAX, 1, 0], 65_535)],
    );
}

#[test]
fn attribute_sites_are_in_range() {
    for op in [Op::GetAttr, Op::SetAttr, Op::LoadMethod] {
        assert_accepted(&with_instruction(Instruction::abc(op, 0, 0, SITES - 1)));
        for site in [SITES, u16::MAX] {
            assert_rejected(
                &with_instruction(Instruction::abc(op, 0, 0, site)),
                &format!("site {site} is out of range"),
            );
        }
    }
}

/// A call with keywords, and the instruction after it.
fn keyword_call(count: u16, names: Instruction) -> Program {
    with_instructions(vec![
        Instruction::abc(Op::CallKeywords, 0, 0, count),
        names,
        Instruction::abc(Op::Return, 0, 0, 0),
    ])
}

const fn keyword_names(constant: i32) -> Instruction {
    Instruction::wide(Op::KeywordNames, 0, constant)
}

#[test]
fn call_keywords_registers_are_in_range() {
    let with_registers = |a, b, c| {
        let mut program = keyword_call(0, keyword_names(KEYWORD_NAMES));
        program.functions[1].instructions[0] = Instruction::abc(Op::CallKeywords, a, b, c);
        program
    };
    assert_accepted(&with_registers(4, 0, 4));
    assert_accepted(&with_registers(0, 2, 2));
    for (a, b, c, register) in [
        (5, 0, 2, 5),
        (0, 0, 5, 5),
        (0, 3, 2, 5),
        (0, u16::MAX, u16::MAX, 131_070),
    ] {
        assert_rejected(
            &with_registers(a, b, c),
            &format!("CallKeywords: register {register} is out of range"),
        );
    }
}

#[test]
fn keyword_names_follow_their_call() {
    assert_accepted(&keyword_call(2, keyword_names(KEYWORD_NAMES)));
    assert_rejected(
        &keyword_call(2, Instruction::wide(Op::LoadConst, 0, KEYWORD_NAMES)),
        "CallKeywords: KeywordNames does not follow",
    );
    let alone = "KeywordNames: there is no CallKeywords before it";
    assert_rejected(&with_instruction(keyword_names(KEYWORD_NAMES)), alone);
    let mut program = keyword_call(2, keyword_names(KEYWORD_NAMES));
    program.functions[1]
        .instructions
        .insert(2, keyword_names(KEYWORD_NAMES));
    assert_rejected(&program, alone);
}

#[test]
fn keyword_names_are_a_tuple_of_strings() {
    for (constant, reason) in [
        (0, "constant 0 is not a tuple of strings"),
        (1, "constant 1 is not a tuple of strings"),
        (
            KEYWORD_NAMES_AND_NUMBER,
            "constant 4 is not a tuple of strings",
        ),
        (8, "constant 8 is out of range"),
        (-1, "constant -1 is out of range"),
    ] {
        assert_rejected(&keyword_call(2, keyword_names(constant)), reason);
    }
}

#[test]
fn keyword_names_are_not_more_than_the_arguments() {
    for count in [2, 3] {
        assert_accepted(&keyword_call(count, keyword_names(KEYWORD_NAMES)));
    }
    for count in [0, 1] {
        assert_rejected(
            &keyword_call(count, keyword_names(KEYWORD_NAMES)),
            "more keyword names than arguments",
        );
    }
}

/// Walking the tuple again for each call would take minutes here.
#[test]
fn many_calls_can_share_long_keyword_names() {
    // Miri is far slower than a normal test run.
    const CALLS: usize = if cfg!(miri) { 50 } else { 75_000 };
    const NAMES: u16 = if cfg!(miri) { 50 } else { 65_000 };

    let with_last_call = |count| {
        let mut instructions = [
            Instruction::abc(Op::CallKeywords, 0, 0, NAMES),
            keyword_names(1),
        ]
        .repeat(CALLS);
        instructions.extend([
            Instruction::abc(Op::CallKeywords, 0, 0, count),
            keyword_names(1),
            Instruction::abc(Op::Return, 0, 0, 0),
        ]);
        let mut program = valid();
        program.constants = vec![
            Constant::Str("a".to_owned()),
            Constant::Tuple(vec![0; NAMES.into()]),
        ];
        program.functions = vec![function("<module>", u16::MAX, instructions)];
        program
    };
    assert_accepted(&with_last_call(NAMES));
    // The checks of the last call still happen.
    assert_rejected(
        &with_last_call(NAMES - 1),
        "more keyword names than arguments",
    );
}

/// One entry of a long tuple decides, also if it is the last one.
#[test]
fn every_keyword_name_is_a_string() {
    let mut names = vec![0; 1000];
    names.push(1);
    let mut program = keyword_call(0, keyword_names(8));
    program.constants.push(Constant::Tuple(names));
    program.functions[1].registers = 2000;
    program.functions[1].instructions[0] = Instruction::abc(Op::CallKeywords, 0, 0, 1001);
    assert_rejected(&program, "constant 8 is not a tuple of strings");
}

#[test]
fn keyword_names_have_no_register() {
    for a in [1, u16::MAX] {
        assert_rejected(
            &keyword_call(2, Instruction::wide(Op::KeywordNames, a, KEYWORD_NAMES)),
            "operand a is not 0",
        );
    }
}

#[test]
fn no_jump_lands_on_keyword_names() {
    for op in [Op::Jump, Op::JumpIfFalse, Op::JumpIfTrue, Op::JumpIfSet] {
        let with_jumps = |forward, backward| {
            with_instructions(vec![
                Instruction::wide(op, 0, forward),
                Instruction::abc(Op::CallKeywords, 0, 0, 2),
                keyword_names(KEYWORD_NAMES),
                Instruction::wide(op, 0, backward),
                Instruction::abc(Op::Return, 0, 0, 0),
            ])
        };
        assert_accepted(&with_jumps(0, -3));
        assert_accepted(&with_jumps(2, 0));
        assert_rejected(&with_jumps(1, 0), "the jump goes to KeywordNames");
        assert_rejected(&with_jumps(0, -2), "the jump goes to KeywordNames");
    }
}

#[test]
fn a_jump_and_another_instruction_follow_for_iter() {
    let for_iter = Instruction::abc(Op::ForIter, 0, 1, 0);
    let jump = Instruction::wide(Op::Jump, 0, -2);
    let end = Instruction::abc(Op::Return, 0, 0, 0);
    assert_accepted(&with_instructions(vec![for_iter, jump, end]));
    assert_rejected(
        &with_instructions(vec![for_iter, end, end]),
        "ForIter: Jump does not follow",
    );
    assert_rejected(
        &with_instructions(vec![
            for_iter,
            Instruction::wide(Op::JumpIfTrue, 0, -2),
            end,
        ]),
        "ForIter: Jump does not follow",
    );
    // Without this rule, the engine would skip past the end.
    assert_rejected(
        &with_instructions(vec![for_iter, jump]),
        "ForIter: nothing follows the Jump",
    );
    for (a, b) in [(REGISTERS, 0), (0, REGISTERS)] {
        assert_rejected(
            &with_instructions(vec![Instruction::abc(Op::ForIter, a, b, 0), jump, end]),
            "ForIter: register 5 is out of range",
        );
    }
}

/// A function that could be a class body, with one instruction and a `Return`.
fn class_body(instruction: Instruction) -> Program {
    let mut program = with_instruction(instruction);
    program.functions[1].positional = 1;
    program
}

#[test]
fn only_class_bodies_have_a_namespace() {
    let changes: [fn(&mut Function); 6] = [
        |function| function.positional = 0,
        |function| {
            function.positional = 0;
            function.keyword_only = 1;
        },
        |function| function.positional = 2,
        |function| function.keyword_only = 1,
        |function| function.has_rest = true,
        |function| function.has_keywords = true,
    ];
    for op in [Op::LoadNamespace, Op::StoreNamespace, Op::DeleteNamespace] {
        let program = class_body(Instruction::wide(op, 0, 0));
        assert_accepted(&program);
        for change in changes {
            let mut program = program.clone();
            change(&mut program.functions[1]);
            assert_rejected(&program, "the function is not a class body");
        }
    }
}

#[test]
fn dynamic_module_names_are_checked_without_a_class_parameter() {
    for op in [Op::LoadNamespace, Op::StoreNamespace, Op::DeleteNamespace] {
        let mut program = with_instruction(Instruction::abc(Op::Return, 0, 0, 0));
        program.functions[0]
            .instructions
            .insert(0, Instruction::wide(op, 0, 0));
        assert_accepted(&program);
        program.functions[0].instructions[0] = Instruction::wide(op, 0, -1);
        assert_rejected(&program, "name -1 is out of range");
    }
}

#[test]
fn namespace_operands_are_in_range() {
    for op in [Op::LoadNamespace, Op::StoreNamespace, Op::DeleteNamespace] {
        assert_accepted(&class_body(Instruction::wide(op, REGISTERS - 1, 1)));
        for name in [2, -1, i32::MIN, i32::MAX] {
            assert_rejected(
                &class_body(Instruction::wide(op, 0, name)),
                &format!("name {name} is out of range"),
            );
        }
    }
    for op in [Op::LoadNamespace, Op::StoreNamespace] {
        assert_rejected(
            &class_body(Instruction::wide(op, REGISTERS, 0)),
            "register 5 is out of range",
        );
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
    // Each table with its length in `valid`.
    for (op, table, length) in [
        (Op::LoadConst, "constant", 8),
        (Op::LoadGlobal, "global", 2),
        (Op::StoreGlobal, "global", 2),
        (Op::DeleteGlobal, "global", 2),
        (Op::DeleteAttr, "name", 2),
        (Op::Import, "name", 2),
        (Op::MakeFunction, "function", 4),
    ] {
        for index in [0, length - 1] {
            assert_accepted(&with_instruction(Instruction::wide(op, 0, index)));
        }
        for index in [length, -1, i32::MIN, i32::MAX] {
            assert_rejected(
                &with_instruction(Instruction::wide(op, 0, index)),
                &format!("{table} {index} is out of range"),
            );
        }
    }
}

#[test]
fn special_values_are_known() {
    for value in 0..=4 {
        assert_accepted(&with_instruction(Instruction::wide(
            Op::LoadSpecial,
            0,
            value,
        )));
    }
    for value in [5, -1, i32::MIN, i32::MAX] {
        assert_rejected(
            &with_instruction(Instruction::wide(Op::LoadSpecial, 0, value)),
            "special value",
        );
    }
}

#[test]
fn local_operands_name_a_local() {
    for op in [Op::CheckLocal, Op::DeleteLocal] {
        assert_accepted(&with_instruction(Instruction::abc(op, LOCALS - 1, 0, 0)));
        // This register exists, but it is not a local.
        assert_rejected(
            &with_instruction(Instruction::abc(op, LOCALS, 0, 0)),
            "local 3 is out of range",
        );
    }
}

#[test]
fn jumps_stay_in_the_function() {
    for op in [Op::Jump, Op::JumpIfFalse, Op::JumpIfTrue, Op::JumpIfSet] {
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
fn operand_a_is_not_always_a_register() {
    for op in [Op::Jump, Op::DeleteGlobal] {
        assert_accepted(&with_instruction(Instruction::wide(op, u16::MAX, 0)));
    }
    assert_accepted(&class_body(Instruction::wide(
        Op::DeleteNamespace,
        u16::MAX,
        0,
    )));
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
        Instruction::wide(Op::JumpIfSet, 0, -1),
        Instruction::abc(Op::RaiseAssertion, 0, 0, 0),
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
fn integers_are_hexadecimal() {
    let with_digits = |digits: &str| {
        let mut program = valid();
        program.constants[INTEGER] = Constant::Int(digits.to_owned());
        program
    };
    for digits in ["0", "-1", "1234567890abcdef", "-ABCDEF"] {
        assert_accepted(&with_digits(digits));
    }
    for digits in [
        "", "-", "--1", "+1", "1-", "1_000", " 1", "0x1", "1.0", "g", "٣",
    ] {
        assert_rejected(&with_digits(digits), "constant 1 is not an integer");
    }
}

/// So a tuple cannot contain itself.
#[test]
fn tuples_contain_only_earlier_constants() {
    let with_entries = |entries: &[u32]| {
        let mut program = valid();
        program.constants[TUPLE] = Constant::Tuple(entries.to_vec());
        program
    };
    for entries in [&[][..], &[0], &[1, 0, 1]] {
        assert_accepted(&with_entries(entries));
    }
    // The tuple itself, a later constant and no constant.
    for index in [2, 3, 8, u32::MAX] {
        assert_rejected(
            &with_entries(&[0, index]),
            &format!("constant 2 contains constant {index}, which does not come before it"),
        );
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
fn damaged_files_never_panic_or_break_a_promise() {
    const SEED: u64 = 0x4b52_4e47_2026_1231;
    // Miri is far slower than a normal test run, which makes the same changes and
    // more.
    const CHANGES: usize = if cfg!(miri) { 50 } else { 20_000 };

    let original = valid().to_bytes();
    let mut random = Random(SEED);
    let mut accepted: usize = 0;
    let mut rejected_by_verify: usize = 0;
    for change in 0..CHANGES {
        // Damage a fresh copy each time. Otherwise the start of the file soon
        // breaks and the later checks never run.
        let mut bytes = original.clone();
        let position = random.below(bytes.len());
        // Small numbers are more often close to a limit.
        let mask = [0x0f, 0xff][random.below(2)];
        let byte = random.byte() & mask;
        bytes[position] = byte;
        // These are the two steps of `load`, kept apart to see which one fails.
        let result = catch_unwind(|| {
            let program = Program::from_bytes(&bytes).ok()?;
            Some((promises::check(&program), program.verify()))
        });
        let place = || format!("seed {SEED:#x}, change {change}, byte {position} = {byte}");
        match result.unwrap_or_else(|_| panic!("loading panicked: {}", place())) {
            Some((Ok(()), Ok(_))) => accepted += 1,
            Some((Err(_), Err(_))) => rejected_by_verify += 1,
            Some((promises, verified)) => {
                panic!(
                    "the checkers disagree: {promises:?}, {verified:?}, {}",
                    place()
                )
            }
            None => {}
        }
    }
    // Both must occur, or the test does not reach the checks in `verify`.
    assert!(
        accepted > 0 && rejected_by_verify > 0,
        "of {CHANGES} files, verify accepted {accepted} and rejected {rejected_by_verify}, seed {SEED:#x}"
    );
}

#[test]
fn unsupported_function_metadata_cannot_reach_the_vm() {
    for kind in [FunctionKind::Generator, FunctionKind::Coroutine] {
        let mut program = valid();
        program.functions[0].kind = kind;
        assert_rejected(&program, "module body cannot resume");
        let mut program = valid();
        program.functions[3].kind = kind;
        assert_rejected(&program, "class body cannot resume");
        program.functions[3].instructions = vec![Instruction::abc(Op::Return, 0, 0, 0)];
        program.functions[3].locals = texts(&[".namespace"]);
        assert_rejected(&program, "class body cannot resume");
        let mut program = valid();
        program.functions[1].kind = kind;
        assert_accepted(&program);
    }
    let ret = Instruction::abc(Op::Return, 0, 0, 0);
    let mut program = with_instructions(vec![Instruction::wide(Op::LoadInt, 0, 0), ret, ret]);
    program.functions[1].handlers.push(ExceptionHandler {
        start: 0,
        end: 1,
        target: 2,
        exc: 0,
        keep: 0,
    });
    assert_accepted(&program);
    program.functions[1].handlers[0].target = 0;
    let error = load(&program.to_bytes()).unwrap_err();
    assert!(error.to_string().contains("handler targets its own range"));
}

#[test]
fn a_line_cannot_start_between_a_keyword_call_and_its_names() {
    let mut program = keyword_call(2, keyword_names(KEYWORD_NAMES));
    program.functions[1]
        .lines
        .push(LineEntry { start: 1, line: 2 });
    assert_rejected(&program, "line starts at KeywordNames");
}
