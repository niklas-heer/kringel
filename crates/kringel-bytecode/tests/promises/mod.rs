//! A second checker for the promises of `VerifiedProgram`.
//!
//! It shares no code with `verify.rs` and follows the program like the engine
//! does: it lists the registers and the next instructions of each instruction. A
//! mistake in one checker is unlikely to be in the other one too.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "all numbers come from 32-bit values or lengths, so i64 holds every sum"
)]

use std::collections::HashSet;

use kringel_bytecode::{Constant, Function, FunctionKind, Op, Program};

/// Returns the first broken promise.
pub fn check(program: &Program) -> Result<(), String> {
    let module = program.functions.first().ok_or("module")?;
    ensure(
        module.kind == FunctionKind::Plain && parameters(module) == 0 && module.free.is_empty(),
        "module parameters",
    )?;
    for (index, constant) in program.constants.iter().enumerate() {
        let is_right = match constant {
            Constant::Tuple(entries) => entries.iter().all(|&entry| i64::from(entry) < int(index)),
            Constant::Int(text) => {
                let digits = text.strip_prefix('-').unwrap_or(text);
                !digits.is_empty() && digits.chars().all(|digit| digit.is_ascii_hexdigit())
            }
            _ => true,
        };
        ensure(is_right, "constant")?;
    }
    program
        .functions
        .iter()
        .try_for_each(|function| check_function(program, function))
}

fn ensure(condition: bool, promise: &str) -> Result<(), String> {
    condition.then_some(()).ok_or_else(|| promise.to_owned())
}

fn int(length: usize) -> i64 {
    i64::try_from(length).unwrap_or(i64::MAX)
}

fn parameters(function: &Function) -> i64 {
    i64::from(function.positional)
        + i64::from(function.keyword_only)
        + i64::from(function.has_rest)
        + i64::from(function.has_keywords)
}

fn check_function(program: &Program, function: &Function) -> Result<(), String> {
    ensure(
        function.kind == FunctionKind::Plain
            || function.locals.first().is_none_or(|s| s != ".namespace"),
        "unsupported function metadata",
    )?;
    let locals = int(function.locals.len());
    let first_free = i64::from(function.first_free);
    ensure(
        function.positional_only <= function.positional
            && parameters(function) <= locals
            && locals <= first_free
            && first_free + int(function.free.len()) <= i64::from(function.registers),
        "layout",
    )?;
    let names = int(program.names.len());
    ensure(
        function.sites.iter().all(|&site| i64::from(site) < names),
        "site names",
    )?;
    let starts: Vec<u32> = function.lines.iter().map(|entry| entry.start).collect();
    let length = int(function.instructions.len());
    ensure(
        starts.first() == Some(&0)
            && starts.is_sorted()
            && starts.iter().all(|&start| {
                usize::try_from(start)
                    .ok()
                    .and_then(|at| function.instructions.get(at))
                    .is_some_and(|ins| ins.op != Op::KeywordNames)
            }),
        "lines",
    )?;
    check_handlers(function)?;
    let mut used_sites = HashSet::new();
    (0..length).try_for_each(|index| check_instruction(program, function, index, &mut used_sites))
}

#[allow(
    clippy::too_many_lines,
    reason = "one list shows what every instruction uses"
)]
fn check_instruction(
    program: &Program,
    function: &Function,
    index: i64,
    used_sites: &mut HashSet<i64>,
) -> Result<(), String> {
    let at = |index: i64| function.instructions.get(usize::try_from(index).ok()?);
    let op_at = |index| at(index).map(|instruction| instruction.op);
    let instruction = *at(index).ok_or("index")?;
    let (a, b, c) = (
        i64::from(instruction.a),
        i64::from(instruction.b),
        i64::from(instruction.c),
    );
    let value = i64::from(instruction.value());
    let is_index = |length: usize| (0..int(length)).contains(&value);
    let is_module = program
        .functions
        .first()
        .is_some_and(|body| std::ptr::eq(body, function));
    let is_class_body = function.kind == FunctionKind::Plain
        && parameters(function) == 1
        && function.positional == 1;

    // The highest register that the engine uses for the instruction.
    let mut highest = -1;
    let mut uses = |registers: &[i64]| {
        highest = registers.iter().copied().fold(highest, i64::max);
    };
    // The end of a range, which can be the position after the last register.
    let mut range_end = 0;
    // Where the engine can continue.
    let mut next = [Some(index + 1), None];
    // Everything else that the instruction needs.
    let mut is_right = true;

    match instruction.op {
        Op::LoadConst => {
            uses(&[a]);
            is_right = is_index(program.constants.len());
        }
        Op::LoadInt | Op::DeleteCell => uses(&[a]),
        Op::LoadSpecial => {
            uses(&[a]);
            is_right = (0..=4).contains(&value);
        }
        Op::LoadGlobal | Op::StoreGlobal => {
            uses(&[a]);
            is_right = is_index(program.globals.len());
        }
        Op::DeleteGlobal => is_right = is_index(program.globals.len()),
        Op::CheckLocal | Op::DeleteLocal => {
            uses(&[a]);
            is_right = a < int(function.locals.len());
        }
        Op::MakeCell => {
            uses(&[a]);
            is_right = b <= 1;
        }
        Op::Move
        | Op::Neg
        | Op::Not
        | Op::Pos
        | Op::Invert
        | Op::LoadCell
        | Op::StoreCell
        | Op::GetIter
        | Op::ListAppend
        | Op::SetAdd
        | Op::ListExtend
        | Op::SetUpdate
        | Op::DictUpdate
        | Op::KeywordsUpdate
        | Op::ListToTuple
        | Op::DeleteItem
        | Op::SetDefaults
        | Op::SetKeywordDefaults
        | Op::SetAnnotations => uses(&[a, b]),
        Op::GetLen | Op::MatchSequence | Op::MatchMapping => {
            uses(&[a, b]);
            is_right = c == 0;
        }
        Op::CheckExc
        | Op::ImportFrom
        | Op::MatchKeys
        | Op::Add
        | Op::Sub
        | Op::Mul
        | Op::FloorDiv
        | Op::Mod
        | Op::Pow
        | Op::TrueDiv
        | Op::MatMul
        | Op::LShift
        | Op::RShift
        | Op::And
        | Op::Or
        | Op::Xor
        | Op::InPlaceAdd
        | Op::InPlaceSub
        | Op::InPlaceMul
        | Op::InPlaceFloorDiv
        | Op::InPlaceMod
        | Op::InPlacePow
        | Op::InPlaceTrueDiv
        | Op::InPlaceMatMul
        | Op::InPlaceLShift
        | Op::InPlaceRShift
        | Op::InPlaceAnd
        | Op::InPlaceOr
        | Op::InPlaceXor
        | Op::Eq
        | Op::Ne
        | Op::Lt
        | Op::Le
        | Op::Gt
        | Op::Ge
        | Op::Is
        | Op::IsNot
        | Op::In
        | Op::NotIn
        | Op::DictSet
        | Op::GetItem
        | Op::SetItem => uses(&[a, b, c]),
        Op::Jump => next = [Some(index + 1 + value), None],
        Op::JumpIfFalse | Op::JumpIfTrue | Op::JumpIfSet => {
            uses(&[a]);
            next = [Some(index + 1), Some(index + 1 + value)];
        }
        Op::MakeFunction => {
            uses(&[a]);
            is_right = is_index(program.functions.len());
        }
        Op::Call => uses(&[a, b, b + c]),
        Op::Return => {
            uses(&[a]);
            next = [None, None];
        }
        Op::ForIter => {
            uses(&[a, b]);
            is_right = op_at(index + 1) == Some(Op::Jump);
            next = [Some(index + 1), Some(index + 2)];
        }
        Op::Unpack => {
            uses(&[b]);
            range_end = a + c;
        }
        Op::UnpackRest => {
            uses(&[b]);
            range_end = a + (c >> 8) + 1 + (c & 0xff);
        }
        Op::BuildList | Op::BuildTuple | Op::BuildSet | Op::BuildString | Op::SetClosure => {
            uses(&[a]);
            range_end = b + c;
        }
        Op::BuildDict => {
            uses(&[a]);
            range_end = b + 2 * c;
        }
        Op::FormatValue => {
            uses(&[a, b]);
            if c & 4 != 0 {
                uses(&[b + 1]);
            }
            is_right = c <= 7;
        }
        Op::BuildSlice | Op::MatchClass => uses(&[a, b, b + 1, b + 2]),
        Op::GetAttr | Op::SetAttr => {
            uses(&[a, b]);
            is_right = c < int(function.sites.len()) && used_sites.insert(c);
        }
        Op::LoadMethod => {
            uses(&[a, a + 1, b]);
            is_right = c < int(function.sites.len()) && used_sites.insert(c);
        }
        Op::DeleteAttr | Op::Import => {
            uses(&[a]);
            is_right = is_index(program.names.len());
        }
        Op::CallMethod => uses(&[a, b, b + 1 + c]),
        Op::CallKeywords => {
            uses(&[a, b, b + c]);
            is_right = op_at(index + 1) == Some(Op::KeywordNames);
            // The call uses up the names.
            next = [Some(index + 2), None];
        }
        Op::KeywordNames => {
            let call = at(index - 1).filter(|call| call.op == Op::CallKeywords);
            let names = keyword_names(program, value);
            is_right = a == 0
                && call
                    .zip(names)
                    .is_some_and(|(call, names)| names <= usize::from(call.c));
        }
        Op::CallSpread => {
            uses(&[a, b, b + 1 + c]);
            is_right = c <= 1;
        }
        Op::MakeClass => {
            uses(&[a, b, b + 2 + c]);
            is_right = c <= 1;
        }
        Op::LoadNamespace | Op::StoreNamespace => {
            uses(&[0, a]);
            is_right = (is_class_body || is_module) && is_index(program.names.len());
        }
        Op::DeleteNamespace => {
            if !is_module {
                uses(&[0]);
            }
            is_right = (is_class_body || is_module) && is_index(program.names.len());
        }
        Op::Raise => {
            is_right = c == 0 && b <= 2 && (b != 0 || a == 0);
            if b > 0 {
                uses(&[a + b - 1]);
            }
            next = [None, None];
        }
        Op::PushNoExc | Op::Reraise | Op::PopExc => {
            is_right = a == 0 && b == 0 && c == 0;
            if instruction.op == Op::Reraise {
                next = [None, None];
            }
        }
        Op::Yield => {
            uses(&[a, b]);
            is_right = c == 0
                && (function.kind == FunctionKind::Generator
                    || (function.kind == FunctionKind::Coroutine
                        && op_at(index - 2) == Some(Op::Send)));
        }
        Op::BindSpecial => {
            uses(&[a, b]);
            is_right = c <= 3;
        }
        Op::ExcInfo => {
            uses(&[a + 2, b]);
            is_right = c == 0;
        }
        Op::Delegate => {
            uses(&[a, b]);
            is_right = matches!(
                (function.kind, c),
                (FunctionKind::Generator, 0) | (FunctionKind::Coroutine, 1..=3)
            );
        }
        Op::Send => {
            uses(&[a, b, c]);
            next = [Some(index + 1), Some(index + 2)];
            is_right = function.kind != FunctionKind::Plain
                && a != b
                && b != c
                && a != c
                && op_at(index + 1) == Some(Op::Jump)
                && at(index + 2).is_some_and(|ins| {
                    ins.op == Op::Yield && ins.a == instruction.a && ins.b == instruction.c
                })
                && at(index + 3).is_some_and(|ins| ins.op == Op::Jump && ins.value() == -4);
        }
        Op::RaiseAssertion => {
            if b == 1 {
                uses(&[a]);
            }
            is_right = b <= 1;
            next = [None, None];
        }
    }

    let count = i64::from(function.registers);
    let fits = highest < count && range_end <= count;
    // Only its call reaches `KeywordNames`, and that skips it.
    let can_continue = next
        .into_iter()
        .flatten()
        .all(|next| op_at(next).is_some_and(|op| op != Op::KeywordNames));
    // The verifier has this rule for every function, even if nothing gets there.
    let ends = index + 1 < int(function.instructions.len())
        || matches!(instruction.op, Op::Return | Op::Jump);
    ensure(
        is_right && fits && can_continue && ends,
        &format!("instruction {index} {instruction:?}"),
    )
}

/// Returns the length of a constant tuple that contains only strings.
fn keyword_names(program: &Program, index: i64) -> Option<usize> {
    let constant = |index: usize| program.constants.get(index);
    let Constant::Tuple(names) = constant(usize::try_from(index).ok()?)? else {
        return None;
    };
    names
        .iter()
        .all(|&name| {
            let name = usize::try_from(name).ok().and_then(constant);
            matches!(name, Some(Constant::Str(_)))
        })
        .then_some(names.len())
}

/// Walk paths from the entry and each handler. An instruction can have
/// two incoming states at the same depth (empty or occupied top slot).
fn check_handlers(function: &Function) -> Result<(), String> {
    let code = &function.instructions;
    let at = |i: i64| code.get(usize::try_from(i).ok()?);
    let mut paths = vec![(0_i64, 0_i64, false)];
    let mut previous = 0;
    for h in &function.handlers {
        let target = i64::from(h.target);
        let boundary = |i: u32| at(i.into()).is_none_or(|x| x.op != Op::KeywordNames);
        ensure(
            previous <= h.start
                && h.start < h.end
                && i64::from(h.end) <= int(code.len())
                && !(h.start..h.end).contains(&h.target)
                && h.exc < function.registers
                && boundary(h.start)
                && boundary(h.end)
                && boundary(h.target),
            "handler",
        )?;
        previous = h.end;
        paths.push((target, i64::from(h.keep) + 1, true));
    }
    let mut seen = std::collections::HashMap::new();
    while let Some((i, depth, full)) = paths.pop() {
        let ins = at(i).ok_or("invalid path")?;
        ensure(
            (0..=int(code.len())).contains(&depth),
            "unbounded handler stack",
        )?;
        let (old, occupied) = seen.entry(i).or_insert((depth, None));
        ensure(*old == depth, "unequal handler depths")?;
        if *occupied == Some(true) || *occupied == Some(full) {
            continue;
        }
        *occupied = Some(full);
        let jump = i + 1 + i64::from(ins.value());
        match ins.op {
            Op::Raise | Op::RaiseAssertion | Op::Return | Op::Reraise => {}
            Op::PopExc => {
                paths.push((i + 1, depth - 1, depth > 1 && !function.handlers.is_empty()));
            }
            Op::PushNoExc => paths.push((i + 1, depth + 1, false)),
            Op::Jump => paths.push((jump, depth, full)),
            Op::CallKeywords => paths.push((i + 2, depth, full)),
            op => {
                if op == Op::ForIter {
                    paths.push((i + 2, depth, full));
                }
                if matches!(op, Op::JumpIfTrue | Op::JumpIfFalse | Op::JumpIfSet) {
                    paths.push((jump, depth, full));
                }
                paths.push((i + 1, depth, full));
            }
        }
    }
    for (i, (depth, full)) in seen {
        let pops = at(i).is_some_and(|x| x.op == Op::Reraise);
        ensure(!pops || full == Some(true), "empty reraise")?;
        for h in &function.handlers {
            if (i64::from(h.start)..i64::from(h.end)).contains(&i) {
                ensure(
                    i64::from(h.keep) <= depth - i64::from(pops),
                    "handler underflow",
                )?;
            }
        }
    }
    Ok(())
}
