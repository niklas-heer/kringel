//! Each case tests a saved subject and writes captures to temporary registers.
//! A successful pattern commits those registers before its guard runs.

use std::collections::{HashMap, HashSet};

use kringel_bytecode::{Constant, Instruction, Op};
use num_bigint::ToBigInt;
use ruff_python_ast::{
    Expr, Identifier, IrrefutablePatternKind, Pattern, PatternMatchClass, PatternMatchMapping,
    PatternMatchSequence, Singleton, StmtMatch,
};
use ruff_text_size::{Ranged, TextSize};

use super::{Label, Lowered, Lowering};
use crate::literals::{FALSE, Literal, NONE, TRUE, literal, special_constant};
use crate::scope::capture;
use crate::{CompileError, Source};

type Slots<'a> = HashMap<&'a str, u16>;

/// Keep the store order of the first alternative even when a later one
/// captures the same names in a different order.
#[derive(Default)]
struct Names<'a> {
    order: Vec<&'a Identifier>,
    seen: HashSet<&'a str>,
}

impl<'a> Names<'a> {
    fn add(&mut self, source: &Source<'_>, name: &'a Identifier) -> Lowered {
        if !self.seen.insert(name) {
            let message = format!("multiple assignments to name '{name}' in pattern");
            return Err(source.syntax(name.start(), message));
        }
        self.order.push(name);
        Ok(())
    }

    fn collect(&mut self, source: &Source<'_>, pattern: &'a Pattern) -> Lowered {
        match pattern {
            Pattern::MatchAs(node) => {
                if let Some(inner) = &node.pattern {
                    self.collect(source, inner)?;
                }
            }
            Pattern::MatchSequence(node) => {
                for part in &node.patterns {
                    self.collect(source, part)?;
                }
            }
            Pattern::MatchMapping(node) => {
                for part in &node.patterns {
                    self.collect(source, part)?;
                }
            }
            Pattern::MatchClass(node) => {
                for part in &node.arguments.patterns {
                    self.collect(source, part)?;
                }
                for keyword in &node.arguments.keywords {
                    self.collect(source, &keyword.pattern)?;
                }
            }
            Pattern::MatchOr(node) => {
                let mut first: Option<Self> = None;
                let mut parts = node.patterns.iter().peekable();
                while let Some(part) = parts.next() {
                    if parts.peek().is_some() {
                        check_refutable(source, part)?;
                    }
                    let mut names = Self::default();
                    names.collect(source, part)?;
                    if let Some(first) = &first {
                        if names.seen != first.seen {
                            return Err(source.syntax(
                                part.start(),
                                "alternative patterns bind different names",
                            ));
                        }
                    } else {
                        first = Some(names);
                    }
                }
                if let Some(first) = first {
                    for name in first.order {
                        self.add(source, name)?;
                    }
                }
            }
            Pattern::MatchValue(_) | Pattern::MatchSingleton(_) | Pattern::MatchStar(_) => {}
        }
        if let Some(name) = capture(pattern) {
            self.add(source, name)?;
        }
        Ok(())
    }
}

fn check_refutable(source: &Source<'_>, pattern: &Pattern) -> Lowered {
    if let Some(always) = pattern.irrefutable_pattern() {
        let what = match always.kind {
            IrrefutablePatternKind::Name(name) => format!("name capture '{name}'"),
            IrrefutablePatternKind::Wildcard => "wildcard".to_owned(),
        };
        return Err(source.syntax(
            always.range.start(),
            format!("{what} makes remaining patterns unreachable"),
        ));
    }
    Ok(())
}

impl Lowering<'_> {
    pub(super) fn match_statement(&mut self, node: &StmtMatch) -> Lowered {
        let mark = self.body.next_register;
        // A guard may reassign even a simple local used as the subject.
        let subject = self.push(&node.subject)?;
        let mut end = Label::default();
        let mut cases = node.cases.iter().peekable();
        while let Some(case) = cases.next() {
            let position = case.pattern.start();
            if case.guard.is_none() && cases.peek().is_some() {
                check_refutable(self.module.source, &case.pattern)?;
            }
            let mut names = Names::default();
            names.collect(self.module.source, &case.pattern)?;
            let mut failed = Label::default();
            let first = self.body.next_register;
            let mut slots = Slots::new();
            for &name in &names.order {
                slots.insert(name, self.push_register(name.start())?);
            }
            self.pattern(&case.pattern, subject, &slots, &mut failed)?;
            for name in names.order {
                let value = self.capture_slot(name, &slots)?;
                self.store_name(name.start(), name, value)?;
            }
            self.body.next_register = first;
            if let Some(guard) = &case.guard {
                self.jump_if(guard, false, &mut failed)?;
            }
            self.statements(&case.body)?;
            if cases.peek().is_some() {
                self.jump(position, Op::Jump, 0, &mut end)?;
            }
            self.bind(position, &mut failed)?;
        }
        self.body.next_register = mark;
        self.bind(node.start(), &mut end)
    }

    fn capture_slot(&self, name: &Identifier, slots: &Slots<'_>) -> Result<u16, CompileError> {
        slots
            .get(name.as_str())
            .copied()
            .ok_or_else(|| self.syntax(name, "alternative patterns bind different names"))
    }

    fn pattern(
        &mut self,
        pattern: &Pattern,
        subject: u16,
        slots: &Slots<'_>,
        failed: &mut Label,
    ) -> Lowered {
        let mark = self.body.next_register;
        let pos = pattern.start();
        let mut value = subject;
        match pattern {
            Pattern::MatchValue(node) => {
                let right = self.push(&node.value)?;
                self.emit(pos, Instruction::abc(Op::Eq, right, subject, right))?;
                self.jump(pos, Op::JumpIfFalse, right, failed)?;
            }
            Pattern::MatchSingleton(node) => {
                let special = match node.value {
                    Singleton::True => TRUE,
                    Singleton::False => FALSE,
                    Singleton::None => NONE,
                };
                let right = self.push_register(pos)?;
                self.load_literal(pos, Literal::Special(special), right)?;
                self.emit(pos, Instruction::abc(Op::Is, right, subject, right))?;
                self.jump(pos, Op::JumpIfFalse, right, failed)?;
            }
            Pattern::MatchAs(node) => {
                if let Some(inner) = &node.pattern {
                    self.pattern(inner, subject, slots, failed)?;
                }
            }
            Pattern::MatchStar(_) => {}
            Pattern::MatchOr(node) => {
                let mut matched = Label::default();
                if let Some((last, others)) = node.patterns.split_last() {
                    for part in others {
                        let mut next = Label::default();
                        self.pattern(part, subject, slots, &mut next)?;
                        self.jump(part.start(), Op::Jump, 0, &mut matched)?;
                        self.bind(part.start(), &mut next)?;
                    }
                    self.pattern(last, subject, slots, failed)?;
                }
                self.bind(pos, &mut matched)?;
            }
            Pattern::MatchSequence(node) => self.sequence_pattern(node, subject, slots, failed)?,
            Pattern::MatchMapping(node) => {
                value = self.mapping_pattern(node, subject, slots, failed)?;
            }
            Pattern::MatchClass(node) => self.class_pattern(node, subject, slots, failed)?,
        }
        if let Some(name) = capture(pattern) {
            let target = self.capture_slot(name, slots)?;
            self.emit(name.start(), Instruction::abc(Op::Move, target, value, 0))?;
        }
        self.body.next_register = mark;
        Ok(())
    }

    fn test_kind(&mut self, pos: TextSize, subject: u16, kind: Op, failed: &mut Label) -> Lowered {
        let mark = self.body.next_register;
        let result = self.push_register(pos)?;
        self.emit(pos, Instruction::abc(kind, result, subject, 0))?;
        self.body.next_register = mark;
        self.jump(pos, Op::JumpIfFalse, result, failed)
    }

    fn test_length(
        &mut self,
        pos: TextSize,
        subject: u16,
        op: Op,
        count: usize,
        failed: &mut Label,
    ) -> Lowered {
        if op == Op::Ge && count == 0 {
            return Ok(());
        }
        let mark = self.body.next_register;
        let length = self.push_register(pos)?;
        let expected = self.push_register(pos)?;
        self.emit(pos, Instruction::abc(Op::GetLen, length, subject, 0))?;
        self.emit_index(pos, Op::LoadInt, expected, count)?;
        self.emit(pos, Instruction::abc(op, length, length, expected))?;
        self.body.next_register = mark;
        self.jump(pos, Op::JumpIfFalse, length, failed)
    }

    fn sequence_pattern(
        &mut self,
        node: &PatternMatchSequence,
        subject: u16,
        slots: &Slots<'_>,
        failed: &mut Label,
    ) -> Lowered {
        let pos = node.start();
        let parts = &node.patterns;
        let mut stars = parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.is_match_star());
        let star = stars.next();
        if stars.next().is_some() {
            return Err(self.syntax(node, "multiple starred names in sequence pattern"));
        }
        self.test_kind(pos, subject, Op::MatchSequence, failed)?;
        let count = parts.len().saturating_sub(usize::from(star.is_some()));
        let op = if star.is_some() { Op::Ge } else { Op::Eq };
        self.test_length(pos, subject, op, count, failed)?;
        if parts.iter().all(discarded) {
            return Ok(());
        }
        let first = self.register(self.body.next_register, pos)?;
        let unpack = if let Some((before, part)) = star {
            if discarded(part) {
                return self.indexed_pattern(parts, before, subject, slots, failed);
            }
            let after = count.saturating_sub(before);
            let before = u8::try_from(before).map_err(|_| {
                self.syntax(node, "too many expressions in star-unpacking assignment")
            })?;
            let after = u8::try_from(after).map_err(|_| {
                self.unsupported(node, "a starred target with more than 255 targets after it")
            })?;
            Instruction::abc(
                Op::UnpackRest,
                first,
                subject,
                u16::from_be_bytes([before, after]),
            )
        } else {
            Instruction::abc(Op::Unpack, first, subject, self.register(count, pos)?)
        };
        for part in parts {
            self.push_register(part.start())?;
        }
        self.emit(pos, unpack)?;
        for (part, item) in parts.iter().zip(first..=u16::MAX) {
            self.pattern(part, item, slots, failed)?;
        }
        Ok(())
    }

    /// With a discarded star, only read items that the pattern uses. Each
    /// trailing item asks for the current length again, including after callbacks.
    fn indexed_pattern(
        &mut self,
        parts: &[Pattern],
        star: usize,
        subject: u16,
        slots: &Slots<'_>,
        failed: &mut Label,
    ) -> Lowered {
        let mark = self.body.next_register;
        for (index, part) in parts.iter().enumerate() {
            if discarded(part) {
                continue;
            }
            let pos = part.start();
            let item = self.push_register(pos)?;
            if index < star {
                self.emit_index(pos, Op::LoadInt, item, index)?;
            } else {
                let offset = self.push_register(pos)?;
                self.emit(pos, Instruction::abc(Op::GetLen, item, subject, 0))?;
                self.emit_index(pos, Op::LoadInt, offset, parts.len().saturating_sub(index))?;
                self.emit(pos, Instruction::abc(Op::Sub, item, item, offset))?;
            }
            self.emit(pos, Instruction::abc(Op::GetItem, item, subject, item))?;
            self.pattern(part, item, slots, failed)?;
            self.body.next_register = mark;
        }
        Ok(())
    }

    fn mapping_pattern(
        &mut self,
        node: &PatternMatchMapping,
        subject: u16,
        slots: &Slots<'_>,
        failed: &mut Label,
    ) -> Result<u16, CompileError> {
        let pos = node.start();
        self.test_kind(pos, subject, Op::MatchMapping, failed)?;
        self.test_length(pos, subject, Op::Ge, node.keys.len(), failed)?;
        let first = self.register(self.body.next_register, pos)?;
        if !node.keys.is_empty() {
            let mut literals = HashSet::new();
            for key in &node.keys {
                if let Some(value) = literal_key(self.module.source, key)?
                    && !literals.insert(value)
                {
                    let text = self
                        .module
                        .source
                        .text
                        .get(key.start().to_usize()..key.end().to_usize())
                        .unwrap_or_default();
                    return Err(self.syntax(
                        node,
                        &format!("mapping pattern checks duplicate key ({text})"),
                    ));
                }
                self.push(key)?;
            }
            // Keep the original keys for **rest, even if a nested pattern
            // changes one of the attributes that provided them.
            let count = self.register(node.keys.len(), pos)?;
            let tuple = self.push_register(pos)?;
            self.emit(pos, Instruction::abc(Op::BuildTuple, tuple, first, count))?;
            self.emit(pos, Instruction::abc(Op::MatchKeys, tuple, subject, tuple))?;
            self.match_items(pos, tuple, node.patterns.iter(), slots, failed)?;
        }
        if node.rest.is_none() {
            return Ok(subject);
        }
        let rest = self.push_register(pos)?;
        self.emit(pos, Instruction::abc(Op::BuildDict, rest, rest, 0))?;
        self.emit(pos, Instruction::abc(Op::DictUpdate, rest, subject, 0))?;
        for (key, register) in node.keys.iter().zip(first..=u16::MAX) {
            self.emit(
                key.start(),
                Instruction::abc(Op::DeleteItem, rest, register, 0),
            )?;
        }
        Ok(rest)
    }

    fn class_pattern(
        &mut self,
        node: &PatternMatchClass,
        subject: u16,
        slots: &Slots<'_>,
        failed: &mut Label,
    ) -> Lowered {
        let pos = node.start();
        let args = &node.arguments;
        let first = self.push_register(pos)?;
        self.emit(pos, Instruction::abc(Op::Move, first, subject, 0))?;
        self.push(&node.cls)?;
        let start = self.body.next_register;
        let mut seen = HashSet::new();
        for keyword in &args.keywords {
            let name = keyword.attr.as_str();
            if !seen.insert(name) {
                return Err(self.syntax(
                    keyword,
                    &format!("attribute name repeated in class pattern: {name}"),
                ));
            }
            self.push_text(keyword.start(), name)?;
        }
        self.build(pos, Op::BuildTuple, start, args.keywords.len())?;
        let count = self.register(args.patterns.len(), pos)?;
        self.emit(pos, Instruction::abc(Op::MatchClass, first, first, count))?;
        let parts = args
            .patterns
            .iter()
            .chain(args.keywords.iter().map(|k| &k.pattern));
        self.match_items(pos, first, parts, slots, failed)
    }

    /// Both `MatchClass` and `MatchKeys` return `None` on a miss. An empty tuple succeeds.
    fn match_items<'a>(
        &mut self,
        pos: TextSize,
        tuple: u16,
        parts: impl Iterator<Item = &'a Pattern> + Clone,
        slots: &Slots<'_>,
        failed: &mut Label,
    ) -> Lowered {
        let mark = self.body.next_register;
        let first = self.push_register(pos)?;
        self.load_literal(pos, Literal::Special(NONE), first)?;
        self.emit(pos, Instruction::abc(Op::Is, first, tuple, first))?;
        self.jump(pos, Op::JumpIfTrue, first, failed)?;
        self.body.next_register = mark;
        for part in parts.clone() {
            self.push_register(part.start())?;
        }
        let count = self.register(self.body.next_register.saturating_sub(mark), pos)?;
        if count > 0 {
            self.emit(pos, Instruction::abc(Op::Unpack, first, tuple, count))?;
            for (part, value) in parts.zip(first..=u16::MAX) {
                self.pattern(part, value, slots, failed)?;
            }
        }
        self.body.next_register = mark;
        Ok(())
    }
}

const fn discarded(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::MatchAs(node) => node.pattern.is_none() && node.name.is_none(),
        Pattern::MatchStar(node) => node.name.is_none(),
        _ => false,
    }
}

/// A Python dictionary treats bools, integers and integral floats with the
/// same value as one key. Compare without rounding large integers to floats.
fn literal_key(source: &Source<'_>, key: &Expr) -> Result<Option<Constant>, CompileError> {
    Ok(Some(match literal(source, key)? {
        Some(Literal::Special(TRUE)) => Constant::Int("1".into()),
        Some(Literal::Special(FALSE)) => Constant::Int("0".into()),
        Some(Literal::Special(value)) => special_constant(value),
        Some(Literal::Small(value)) => {
            Constant::Int(num_bigint::BigInt::from(value).to_str_radix(16))
        }
        Some(Literal::Large(Constant::Float(bits))) => {
            let value = f64::from_bits(bits);
            if value.fract() == 0.0
                && let Some(number) = value.to_bigint()
            {
                Constant::Int(number.to_str_radix(16))
            } else {
                Constant::Float(bits)
            }
        }
        Some(Literal::Large(value)) => value,
        Some(Literal::Tuple(_)) | None => return Ok(None),
    }))
}
