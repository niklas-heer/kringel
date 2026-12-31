//! Operators, displays, subscripts, f-strings, calls and conditions.

use std::collections::HashMap;

use kringel_bytecode::{Constant, Instruction, Op};
use ruff_python_ast::{
    BoolOp, CmpOp, ConversionFlag, Expr, ExprAttribute, ExprBinOp, ExprBoolOp, ExprCall,
    ExprCompare, ExprDict, ExprFString, ExprIf, ExprNamed, ExprSlice, ExprSubscript, ExprUnaryOp,
    FStringPartRef, InterpolatedElement, InterpolatedStringElement, InterpolatedStringElements,
    Keyword, Operator, UnaryOp,
};
use ruff_text_size::{Ranged, TextRange, TextSize};

use super::{Label, Lowered, Lowering};
use crate::CompileError;
use crate::literals::{Literal, NONE, check_string, check_text, literal};

/// Up to this many operands, a display evaluates all of them before it creates the
/// object. A longer one adds them one by one, so it does not need many registers.
///
/// `CPython` has the same limit, and programs can notice it: it decides when a set
/// calculates the hash of an element.
const MAX_OPERANDS: usize = 30;
/// `CPython` divides the pairs of a long dictionary into groups of this size.
const MAX_PAIRS: usize = 17;
/// How deep values can be in format specifications. This is the limit of `CPython`.
const MAX_SPECIFICATIONS: usize = 2;

/// A display that is not a dictionary.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sequence {
    List,
    Tuple,
    Set,
}

/// An entry of a dictionary or a keyword of a call.
#[derive(Clone, Copy)]
pub struct Entry<'ast> {
    pub key: Key<'ast>,
    pub value: &'ast Expr,
}

#[derive(Clone, Copy)]
pub enum Key<'ast> {
    Expression(&'ast Expr),
    Name(&'ast str),
    /// `**` before the value.
    Spread,
}

/// A part of an f-string.
enum Piece<'ast> {
    Text(String),
    Value {
        element: &'ast InterpolatedElement,
        context: PieceContext,
    },
}

/// Where a part of an f-string is.
#[derive(Clone, Copy)]
struct PieceContext {
    /// If the f-string has an `r` before it.
    is_raw: bool,
    /// How many format specifications are around the part.
    depth: usize,
}

impl Lowering<'_> {
    /// Returns a register with the value of an expression.
    ///
    /// For a local, this is its own register and not a copy. If another expression
    /// runs before the value is used, call [`Lowering::operand_before`] instead.
    pub fn operand(&mut self, expression: &Expr) -> Result<u16, CompileError> {
        match expression {
            Expr::Name(name) => self.read_name(name.start(), &name.id),
            Expr::Named(named) => {
                let Some((name, local)) = self.local_of(expression) else {
                    return self.push(expression);
                };
                self.evaluate(&named.value, local)?;
                self.store_name(named.target.start(), name, local)?;
                Ok(local)
            }
            _ => self.push(expression),
        }
    }

    /// Like [`Lowering::operand`], if the code in another range runs before the value is
    /// used.
    ///
    /// `x + (x := 1)` must add the old value. So this copies a local if that code
    /// assigns it. Inner functions cannot do that, because their variables are in
    /// cells.
    pub fn operand_before(
        &mut self,
        expression: &Expr,
        later: TextRange,
    ) -> Result<u16, CompileError> {
        if let Some((name, _)) = self.local_of(expression)
            && self.module.assignments.contain(later, name)
        {
            return self.push(expression);
        }
        self.operand(expression)
    }

    /// Returns the local whose register [`Lowering::operand`] would return.
    fn local_of<'ast>(&self, expression: &'ast Expr) -> Option<(&'ast str, u16)> {
        let name = match expression {
            Expr::Name(name) => name,
            Expr::Named(named) => named.target.as_name_expr()?,
            _ => return None,
        };
        Some((name.id.as_str(), self.local(&name.id)?))
    }

    /// Writes the value of an expression to the next register and takes it.
    pub fn push(&mut self, expression: &Expr) -> Result<u16, CompileError> {
        let target = self.register(self.body.next_register, expression.start())?;
        self.evaluate(expression, target)?;
        self.push_register(expression.start())
    }

    /// Writes the value of an expression to a register.
    ///
    /// The target is a local or the next register. On every path, writing to a
    /// local is the last step, because the expression can still read its old value
    /// before that.
    pub fn evaluate(&mut self, expression: &Expr, target: u16) -> Lowered {
        let position = expression.start();
        if let Some(literal) = literal(self.module.source, expression)? {
            return self.load_literal(position, literal, target);
        }
        // Do not add a `_` arm. A new kind of expression must not be ignored.
        let feature = match expression {
            Expr::Name(name) => return self.load_name(position, &name.id, target),
            Expr::BinOp(operation) => return self.binary(operation, target),
            Expr::UnaryOp(operation) => return self.unary(operation, target),
            Expr::Compare(comparison) => return self.compare(comparison, target),
            Expr::BoolOp(operation) => return self.and_or(operation, target),
            Expr::If(choice) => return self.choose(choice, target),
            Expr::Call(call) => return self.call(call, target),
            Expr::Lambda(lambda) => return self.lambda(lambda, target),
            Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_) => {
                return self.comprehension(expression, target);
            }
            Expr::Named(named) => return self.named(named, target),
            Expr::Attribute(attribute) => return self.attribute(attribute, target),
            Expr::Subscript(subscript) => return self.subscript(subscript, target),
            Expr::Slice(slice) => return self.slice(slice, target),
            Expr::List(list) => return self.sequence(position, Sequence::List, &list.elts, target),
            Expr::Tuple(tuple) => {
                return self.sequence(position, Sequence::Tuple, &tuple.elts, target);
            }
            Expr::Set(set) => return self.sequence(position, Sequence::Set, &set.elts, target),
            Expr::Dict(dict) => return self.dictionary(dict, target),
            Expr::FString(string) => return self.f_string(string, target),
            Expr::Starred(_) => {
                return Err(self.syntax(expression, "can't use starred expression here"));
            }
            // `literal` has already handled these.
            Expr::StringLiteral(_)
            | Expr::BytesLiteral(_)
            | Expr::NumberLiteral(_)
            | Expr::BooleanLiteral(_)
            | Expr::NoneLiteral(_)
            | Expr::EllipsisLiteral(_) => "this literal",
            Expr::Generator(_) => "a generator expression",
            Expr::Await(_) => "await",
            Expr::Yield(_) => "yield",
            Expr::YieldFrom(_) => "yield from",
            Expr::TString(_) => "a t-string",
            Expr::IpyEscapeCommand(_) => "an IPython command",
        };
        Err(self.unsupported(expression, feature))
    }

    pub fn load_literal(&mut self, position: TextSize, literal: Literal, target: u16) -> Lowered {
        match literal {
            Literal::Special(value) => {
                self.emit(position, Instruction::wide(Op::LoadSpecial, target, value))
            }
            Literal::Small(value) => {
                self.emit(position, Instruction::wide(Op::LoadInt, target, value))
            }
            Literal::Large(_) | Literal::Tuple(_) => {
                let index = self.constant(position, literal)?;
                self.emit_index(position, Op::LoadConst, target, index)
            }
        }
    }

    pub fn load_text(&mut self, position: TextSize, text: String, target: u16) -> Lowered {
        self.load_literal(position, Literal::Large(Constant::Str(text)), target)
    }

    fn move_to(&mut self, position: TextSize, target: u16, value: u16) -> Lowered {
        if target == value {
            return Ok(());
        }
        self.emit(position, Instruction::abc(Op::Move, target, value, 0))
    }

    fn named(&mut self, named: &ExprNamed, target: u16) -> Lowered {
        let position = named.target.start();
        let Some(name) = named.target.as_name_expr() else {
            // The parser has already rejected this.
            return Err(self.unsupported(named, "this target of ':='"));
        };
        self.evaluate(&named.value, target)?;
        self.store_name(position, &name.id, target)
    }

    fn attribute(&mut self, attribute: &ExprAttribute, target: u16) -> Lowered {
        // CPython reports the line of the name after the dot.
        let position = attribute.attr.start();
        let mark = self.body.next_register;
        let object = self.operand(&attribute.value)?;
        self.body.next_register = mark;
        let site = self.site(position, &attribute.attr)?;
        self.emit(
            position,
            Instruction::abc(Op::GetAttr, target, object, site),
        )
    }

    fn subscript(&mut self, subscript: &ExprSubscript, target: u16) -> Lowered {
        let ExprSubscript { value, slice, .. } = subscript;
        self.operator(subscript, Op::GetItem, value, slice, target)
    }

    fn slice(&mut self, slice: &ExprSlice, target: u16) -> Lowered {
        let position = slice.start();
        let mark = self.body.next_register;
        let first = self.register(mark, position)?;
        for part in [&slice.lower, &slice.upper, &slice.step] {
            if let Some(part) = part {
                self.push(part)?;
            } else {
                let none = self.push_register(position)?;
                self.load_literal(position, Literal::Special(NONE), none)?;
            }
        }
        self.body.next_register = mark;
        self.emit(position, Instruction::abc(Op::BuildSlice, target, first, 0))
    }

    /// Creates a list, tuple or set. The order in which this evaluates the elements,
    /// runs through those with a star and calculates hashes is that of `CPython`.
    pub fn sequence(
        &mut self,
        position: TextSize,
        kind: Sequence,
        elements: &[Expr],
        target: u16,
    ) -> Lowered {
        let (build, add, extend) = match kind {
            Sequence::List => (Op::BuildList, Op::ListAppend, Op::ListExtend),
            // A tuple cannot grow, so a long one starts as a list.
            Sequence::Tuple => (Op::BuildTuple, Op::ListAppend, Op::ListExtend),
            Sequence::Set => (Op::BuildSet, Op::SetAdd, Op::SetUpdate),
        };
        let mark = self.body.next_register;
        let first = self.register(mark, position)?;
        let is_long = elements.len() > MAX_OPERANDS;
        let star = elements.iter().position(Expr::is_starred_expr);
        let at_once = if is_long {
            0
        } else {
            star.unwrap_or(elements.len())
        };
        let (start, rest) = elements.split_at_checked(at_once).unwrap_or_default();
        for element in start {
            self.push(element)?;
        }
        let count = self.register(start.len(), position)?;
        self.body.next_register = mark;
        if !is_long && star.is_none() {
            return self.emit(position, Instruction::abc(build, target, first, count));
        }

        let result = self.push_register(position)?;
        let build = if kind == Sequence::Tuple {
            Op::BuildList
        } else {
            build
        };
        self.emit(position, Instruction::abc(build, result, first, count))?;
        for element in rest {
            let (op, element) = match element {
                Expr::Starred(starred) => (extend, &*starred.value),
                _ => (add, element),
            };
            let in_loop = self.body.next_register;
            let value = self.operand(element)?;
            self.body.next_register = in_loop;
            self.emit(position, Instruction::abc(op, result, value, 0))?;
        }
        self.body.next_register = mark;
        if kind == Sequence::Tuple {
            return self.emit(
                position,
                Instruction::abc(Op::ListToTuple, target, result, 0),
            );
        }
        self.move_to(position, target, result)
    }

    fn dictionary(&mut self, dict: &ExprDict, target: u16) -> Lowered {
        let entries: Vec<_> = dict
            .items
            .iter()
            .map(|item| Entry {
                key: item.key.as_ref().map_or(Key::Spread, Key::Expression),
                value: &item.value,
            })
            .collect();
        self.mapping(dict.start(), &entries, Op::DictUpdate, target)
    }

    /// Creates a dictionary. The instruction adds one dictionary to another.
    pub fn mapping(
        &mut self,
        position: TextSize,
        entries: &[Entry<'_>],
        update: Op,
        target: u16,
    ) -> Lowered {
        let is_spread = |entry: &Entry<'_>| matches!(entry.key, Key::Spread);
        if entries.len() < MAX_PAIRS && !entries.iter().any(is_spread) {
            return self.pairs(position, entries, target);
        }
        let mark = self.body.next_register;
        let result = self.register(mark, position)?;
        let mut is_empty = true;
        // Every `**x` is a group of its own.
        for group in entries.chunk_by(|left, right| !is_spread(left) && !is_spread(right)) {
            for group in group.chunks(MAX_PAIRS) {
                let spread = group.first().filter(|entry| is_spread(entry));
                if spread.is_some() && is_empty {
                    self.pairs(position, &[], result)?;
                    is_empty = false;
                }
                if is_empty {
                    self.pairs(position, group, result)?;
                    is_empty = false;
                    continue;
                }
                self.body.next_register = mark;
                self.push_register(position)?;
                let other = if let Some(entry) = spread {
                    self.operand(entry.value)?
                } else {
                    let other = self.register(self.body.next_register, position)?;
                    self.pairs(position, group, other)?;
                    self.push_register(position)?
                };
                self.emit(position, Instruction::abc(update, result, other, 0))?;
            }
        }
        self.body.next_register = mark;
        self.move_to(position, target, result)
    }

    /// Creates a dictionary from entries without `**`.
    fn pairs(&mut self, position: TextSize, entries: &[Entry<'_>], target: u16) -> Lowered {
        let mark = self.body.next_register;
        let first = self.register(mark, position)?;
        let is_long = entries.len().saturating_mul(2) > MAX_OPERANDS;
        if is_long {
            let result = self.push_register(position)?;
            self.emit(position, Instruction::abc(Op::BuildDict, result, result, 0))?;
        }
        for entry in entries {
            let in_loop = self.body.next_register;
            let key = match entry.key {
                Key::Expression(key) => self.push(key)?,
                Key::Name(name) => {
                    let key = self.push_register(position)?;
                    self.load_text(position, name.to_owned(), key)?;
                    key
                }
                // `mapping` handles these.
                Key::Spread => continue,
            };
            let value = self.push(entry.value)?;
            if is_long {
                self.body.next_register = in_loop;
                self.emit(position, Instruction::abc(Op::DictSet, first, key, value))?;
            }
        }
        self.body.next_register = mark;
        if is_long {
            return self.move_to(position, target, first);
        }
        let count = self.register(entries.len(), position)?;
        self.emit(
            position,
            Instruction::abc(Op::BuildDict, target, first, count),
        )
    }

    fn f_string(&mut self, string: &ExprFString, target: u16) -> Lowered {
        let mut pieces = Vec::new();
        for part in &string.value {
            match part {
                FStringPartRef::Literal(literal) => {
                    check_string(self.module.source, literal)?;
                    add_text(&mut pieces, &literal.value);
                }
                FStringPartRef::FString(part) => {
                    let context = PieceContext {
                        is_raw: part.flags.prefix().is_raw(),
                        depth: 0,
                    };
                    self.add_pieces(&mut pieces, &part.elements, context)?;
                }
            }
        }
        self.join_pieces(string.start(), pieces, target)
    }

    /// Adds the parts of an f-string or of a format specification.
    fn add_pieces<'ast>(
        &self,
        pieces: &mut Vec<Piece<'ast>>,
        elements: &'ast InterpolatedStringElements,
        context: PieceContext,
    ) -> Lowered {
        for element in elements {
            match element {
                InterpolatedStringElement::Literal(text) => {
                    check_text(self.module.source, text.range, context.is_raw)?;
                    add_text(pieces, &text.value);
                }
                InterpolatedStringElement::Interpolation(element) => {
                    if context.depth > MAX_SPECIFICATIONS {
                        let message = "f-string: expressions nested too deeply";
                        return Err(self.syntax(element, message));
                    }
                    if let Some(text) = &element.debug_text {
                        add_text(pieces, text.as_str());
                    }
                    pieces.push(Piece::Value { element, context });
                }
            }
        }
        Ok(())
    }

    fn join_pieces(
        &mut self,
        position: TextSize,
        mut pieces: Vec<Piece<'_>>,
        target: u16,
    ) -> Lowered {
        if pieces.len() <= 1 {
            let piece = pieces.pop().unwrap_or_else(|| Piece::Text(String::new()));
            return self.piece(position, piece, target);
        }
        let mark = self.body.next_register;
        let first = self.register(mark, position)?;
        for piece in pieces {
            let count = self.body.next_register.saturating_sub(mark);
            if count >= MAX_OPERANDS {
                // This joins what is there, so that a long f-string needs few registers.
                let count = self.register(count, position)?;
                self.emit(
                    position,
                    Instruction::abc(Op::BuildString, first, first, count),
                )?;
                self.body.next_register = mark;
                self.push_register(position)?;
            }
            let register = self.register(self.body.next_register, position)?;
            self.piece(position, piece, register)?;
            self.push_register(position)?;
        }
        let count = self.body.next_register.saturating_sub(mark);
        let count = self.register(count, position)?;
        self.body.next_register = mark;
        self.emit(
            position,
            Instruction::abc(Op::BuildString, target, first, count),
        )
    }

    /// Writes one part of an f-string as text to a register.
    fn piece(&mut self, position: TextSize, piece: Piece<'_>, target: u16) -> Lowered {
        let (value, context) = match piece {
            Piece::Text(text) => return self.load_text(position, text, target),
            Piece::Value { element, context } => (element, context),
        };
        let conversion = match value.conversion {
            // `{x=}` shows the value like `repr`, but not with a specification.
            ConversionFlag::None if value.debug_text.is_some() && value.format_spec.is_none() => 2,
            ConversionFlag::None => 0,
            ConversionFlag::Str => 1,
            ConversionFlag::Repr => 2,
            ConversionFlag::Ascii => 3,
        };
        let mark = self.body.next_register;
        let (operand, options) = if let Some(specification) = &value.format_spec {
            let operand = self.push(&value.expression)?;
            let mut pieces = Vec::new();
            let context = PieceContext {
                depth: context.depth.saturating_add(1),
                ..context
            };
            self.add_pieces(&mut pieces, &specification.elements, context)?;
            let register = self.register(self.body.next_register, position)?;
            self.join_pieces(specification.start(), pieces, register)?;
            self.push_register(position)?;
            (operand, conversion | 0b100)
        } else {
            (self.operand(&value.expression)?, conversion)
        };
        self.body.next_register = mark;
        let instruction = Instruction::abc(Op::FormatValue, target, operand, options);
        self.emit(value.start(), instruction)
    }

    fn binary(&mut self, operation: &ExprBinOp, target: u16) -> Lowered {
        let op = arithmetic(operation.op);
        self.operator(operation, op, &operation.left, &operation.right, target)
    }

    fn compare(&mut self, comparison: &ExprCompare, target: u16) -> Lowered {
        if let ([op], [left, right]) = (&*comparison.ops, &*comparison.operands) {
            return self.operator(comparison, comparing(*op), left, right, target);
        }
        let position = comparison.start();
        let mark = self.body.next_register;
        // The next operand can still read the local, so the results cannot go there.
        let result = self.push_register(position)?;
        let mut end = Label::default();
        self.compare_chain(comparison, result, |lowering, is_last| {
            if is_last {
                return Ok(());
            }
            // The first false comparison is the result.
            lowering.jump(position, Op::JumpIfFalse, result, &mut end)
        })?;
        self.bind(position, &mut end)?;
        self.body.next_register = mark;
        self.move_to(position, target, result)
    }

    /// Compares neighbouring operands. After each comparison, this calls a function that
    /// jumps away or continues. It gets true after the last comparison.
    fn compare_chain(
        &mut self,
        comparison: &ExprCompare,
        result: u16,
        mut decide: impl FnMut(&mut Self, bool) -> Lowered,
    ) -> Lowered {
        let position = comparison.start();
        let Some((first, others)) = comparison.operands.split_first() else {
            return Ok(());
        };
        let next = |index: usize| {
            others
                .get(index)
                .map_or_else(TextRange::default, Ranged::range)
        };
        let mut left = self.operand_before(first, next(0))?;
        for (index, (op, operand)) in comparison.ops.iter().zip(others).enumerate() {
            let index = index.saturating_add(1);
            let right = self.operand_before(operand, next(index))?;
            self.emit(
                position,
                Instruction::abc(comparing(*op), result, left, right),
            )?;
            decide(self, index == others.len())?;
            left = right;
        }
        Ok(())
    }

    fn operator(
        &mut self,
        node: &impl Ranged,
        op: Op,
        left: &Expr,
        right: &Expr,
        target: u16,
    ) -> Lowered {
        let mark = self.body.next_register;
        let left = self.operand_before(left, right.range())?;
        let right = self.operand(right)?;
        self.body.next_register = mark;
        self.emit(node.start(), Instruction::abc(op, target, left, right))
    }

    fn unary(&mut self, operation: &ExprUnaryOp, target: u16) -> Lowered {
        let op = match operation.op {
            UnaryOp::Not => Op::Not,
            UnaryOp::USub => Op::Neg,
            UnaryOp::UAdd => Op::Pos,
            UnaryOp::Invert => Op::Invert,
        };
        let mark = self.body.next_register;
        let operand = self.operand(&operation.operand)?;
        self.body.next_register = mark;
        self.emit(operation.start(), Instruction::abc(op, target, operand, 0))
    }

    /// `and` and `or` return the value of the operand that decides.
    fn and_or(&mut self, operation: &ExprBoolOp, target: u16) -> Lowered {
        let position = operation.start();
        let mark = self.body.next_register;
        // This writes the result before it runs the next operand, which may still
        // read the local.
        let result = self.register(mark, position)?;
        let op = match operation.op {
            BoolOp::And => Op::JumpIfFalse,
            BoolOp::Or => Op::JumpIfTrue,
        };
        let mut end = Label::default();
        for (index, value) in operation.values.iter().enumerate() {
            if index > 0 {
                self.jump(position, op, result, &mut end)?;
            }
            self.evaluate(value, result)?;
        }
        self.bind(position, &mut end)?;
        self.push_register(position)?;
        self.body.next_register = mark;
        self.move_to(position, target, result)
    }

    fn choose(&mut self, choice: &ExprIf, target: u16) -> Lowered {
        let position = choice.start();
        let mut otherwise = Label::default();
        let mut end = Label::default();
        self.jump_if(&choice.test, false, &mut otherwise)?;
        self.evaluate(&choice.body, target)?;
        self.jump(position, Op::Jump, 0, &mut end)?;
        self.bind(position, &mut otherwise)?;
        self.evaluate(&choice.orelse, target)?;
        self.bind(position, &mut end)
    }

    fn call(&mut self, call: &ExprCall, target: u16) -> Lowered {
        let (arguments, keywords) = (&*call.arguments.args, &*call.arguments.keywords);
        self.check_keywords(keywords)?;
        let has_spread = arguments.iter().any(Expr::is_starred_expr)
            || keywords.iter().any(|keyword| keyword.arg.is_none());
        if has_spread {
            return self.call_spread(call, target);
        }
        let mark = self.body.next_register;
        let count = arguments.len().saturating_add(keywords.len());
        let position = match &*call.func {
            // CPython optimizes these calls and then reports the line of the name.
            Expr::Attribute(method)
                if count.saturating_add((!keywords.is_empty()).into()) < MAX_OPERANDS =>
            {
                method.attr.start()
            }
            _ => call.start(),
        };
        let count = self.register(count, position)?;
        if let Expr::Attribute(method) = &*call.func
            && keywords.is_empty()
        {
            let name = method.attr.start();
            let object = self.operand(&method.value)?;
            self.body.next_register = mark;
            let callee = self.push_register(name)?;
            self.push_register(name)?;
            let site = self.site(name, &method.attr)?;
            self.emit(name, Instruction::abc(Op::LoadMethod, callee, object, site))?;
            for argument in arguments {
                self.push(argument)?;
            }
            self.body.next_register = mark;
            return self.emit(
                position,
                Instruction::abc(Op::CallMethod, target, callee, count),
            );
        }
        let callee = self.push(&call.func)?;
        for argument in arguments {
            self.push(argument)?;
        }
        for keyword in keywords {
            self.push(&keyword.value)?;
        }
        self.body.next_register = mark;
        if keywords.is_empty() {
            return self.emit(position, Instruction::abc(Op::Call, target, callee, count));
        }
        let names = keywords.iter().filter_map(|keyword| keyword.arg.as_ref());
        let names = names.map(|name| Literal::Large(Constant::Str(name.to_string())));
        let names = self.constant(position, Literal::Tuple(names.collect()))?;
        self.emit(
            position,
            Instruction::abc(Op::CallKeywords, target, callee, count),
        )?;
        self.emit_index(position, Op::KeywordNames, 0, names)
    }

    /// Compiles a call with `*` or `**`.
    ///
    /// The function, the positional arguments and the keywords are in neighbouring
    /// registers. So the engine finds the function for the messages of
    /// [`Op::KeywordsUpdate`] two registers before the dictionary.
    fn call_spread(&mut self, call: &ExprCall, target: u16) -> Lowered {
        let position = call.start();
        let mark = self.body.next_register;
        let callee = self.push(&call.func)?;
        if let [Expr::Starred(only)] = &*call.arguments.args {
            // The call itself turns this into a tuple. In CPython, that also happens
            // after the keywords, and the message for a wrong value names the function.
            self.push(&only.value)?;
        } else {
            let positional = self.register(self.body.next_register, position)?;
            let arguments = &call.arguments.args;
            self.sequence(position, Sequence::Tuple, arguments, positional)?;
            self.push_register(position)?;
        }
        let entries: Vec<_> = call
            .arguments
            .keywords
            .iter()
            .map(|keyword| Entry {
                key: keyword.arg.as_deref().map_or(Key::Spread, Key::Name),
                value: &keyword.value,
            })
            .collect();
        if !entries.is_empty() {
            let named = self.register(self.body.next_register, position)?;
            self.mapping(position, &entries, Op::KeywordsUpdate, named)?;
            self.push_register(position)?;
        }
        self.body.next_register = mark;
        let has_keywords = (!entries.is_empty()).into();
        let instruction = Instruction::abc(Op::CallSpread, target, callee, has_keywords);
        self.emit(position, instruction)
    }

    /// Finds the mistakes in keywords that `CPython` finds when compiling.
    pub fn check_keywords(&self, keywords: &[Keyword]) -> Lowered {
        let mut first_uses = HashMap::new();
        let mut repeated: Option<(usize, &Keyword)> = None;
        for (index, keyword) in keywords.iter().enumerate() {
            let Some(name) = &keyword.arg else { continue };
            self.check_assignable(keyword.start(), name)?;
            let first = *first_uses.entry(name.as_str()).or_insert(index);
            // CPython compares the first keyword with all others, then the second one.
            if first != index && repeated.is_none_or(|(earlier, _)| first < earlier) {
                repeated = Some((first, keyword));
            }
        }
        let Some((_, keyword)) = repeated else {
            return Ok(());
        };
        let name = keyword.arg.as_deref().unwrap_or_default();
        Err(self.syntax(keyword, &format!("keyword argument repeated: {name}")))
    }

    /// Jumps if the truth of an expression equals `when`.
    pub fn jump_if(&mut self, test: &Expr, when: bool, label: &mut Label) -> Lowered {
        match test {
            Expr::UnaryOp(operation) if operation.op == UnaryOp::Not => {
                self.jump_if(&operation.operand, !when, label)
            }
            Expr::BoolOp(operation) => self.jump_if_and_or(operation, when, label),
            Expr::Compare(comparison) if comparison.ops.len() > 1 => {
                self.jump_if_chain(comparison, when, label)
            }
            Expr::If(choice) => self.jump_if_choice(choice, when, label),
            _ => {
                let mark = self.body.next_register;
                let register = self.operand(test)?;
                self.body.next_register = mark;
                let op = if when {
                    Op::JumpIfTrue
                } else {
                    Op::JumpIfFalse
                };
                self.jump(test.start(), op, register, label)
            }
        }
    }

    fn jump_if_choice(&mut self, choice: &ExprIf, when: bool, label: &mut Label) -> Lowered {
        let position = choice.start();
        let mut otherwise = Label::default();
        let mut end = Label::default();
        self.jump_if(&choice.test, false, &mut otherwise)?;
        self.jump_if(&choice.body, when, label)?;
        self.jump(position, Op::Jump, 0, &mut end)?;
        self.bind(position, &mut otherwise)?;
        self.jump_if(&choice.orelse, when, label)?;
        self.bind(position, &mut end)
    }

    fn jump_if_chain(
        &mut self,
        comparison: &ExprCompare,
        when: bool,
        label: &mut Label,
    ) -> Lowered {
        let position = comparison.start();
        let mark = self.body.next_register;
        let result = self.push_register(position)?;
        let mut end = Label::default();
        self.compare_chain(comparison, result, |lowering, is_last| {
            match (when, is_last) {
                (false, _) => lowering.jump(position, Op::JumpIfFalse, result, label),
                (true, false) => lowering.jump(position, Op::JumpIfFalse, result, &mut end),
                (true, true) => lowering.jump(position, Op::JumpIfTrue, result, label),
            }
        })?;
        self.body.next_register = mark;
        self.bind(position, &mut end)
    }

    fn jump_if_and_or(&mut self, operation: &ExprBoolOp, when: bool, label: &mut Label) -> Lowered {
        // One operand with this truth decides the result.
        let deciding = operation.op == BoolOp::Or;
        if when == deciding {
            return operation
                .values
                .iter()
                .try_for_each(|value| self.jump_if(value, when, label));
        }
        let mut end = Label::default();
        if let Some((last, others)) = operation.values.split_last() {
            for value in others {
                self.jump_if(value, deciding, &mut end)?;
            }
            self.jump_if(last, when, label)?;
        }
        self.bind(operation.start(), &mut end)
    }
}

/// Adds text to an f-string. Neighbouring texts become one.
fn add_text(pieces: &mut Vec<Piece<'_>>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Piece::Text(last)) = pieces.last_mut() {
        last.push_str(text);
    } else {
        pieces.push(Piece::Text(text.to_owned()));
    }
}

const fn arithmetic(operator: Operator) -> Op {
    match operator {
        Operator::Add => Op::Add,
        Operator::Sub => Op::Sub,
        Operator::Mult => Op::Mul,
        Operator::MatMult => Op::MatMul,
        Operator::Div => Op::TrueDiv,
        Operator::FloorDiv => Op::FloorDiv,
        Operator::Mod => Op::Mod,
        Operator::Pow => Op::Pow,
        Operator::LShift => Op::LShift,
        Operator::RShift => Op::RShift,
        Operator::BitAnd => Op::And,
        Operator::BitOr => Op::Or,
        Operator::BitXor => Op::Xor,
    }
}

/// Returns the instruction for an augmented assignment.
pub const fn in_place(operator: Operator) -> Op {
    match operator {
        Operator::Add => Op::InPlaceAdd,
        Operator::Sub => Op::InPlaceSub,
        Operator::Mult => Op::InPlaceMul,
        Operator::MatMult => Op::InPlaceMatMul,
        Operator::Div => Op::InPlaceTrueDiv,
        Operator::FloorDiv => Op::InPlaceFloorDiv,
        Operator::Mod => Op::InPlaceMod,
        Operator::Pow => Op::InPlacePow,
        Operator::LShift => Op::InPlaceLShift,
        Operator::RShift => Op::InPlaceRShift,
        Operator::BitAnd => Op::InPlaceAnd,
        Operator::BitOr => Op::InPlaceOr,
        Operator::BitXor => Op::InPlaceXor,
    }
}

const fn comparing(operator: CmpOp) -> Op {
    match operator {
        CmpOp::Eq => Op::Eq,
        CmpOp::NotEq => Op::Ne,
        CmpOp::Lt => Op::Lt,
        CmpOp::LtE => Op::Le,
        CmpOp::Gt => Op::Gt,
        CmpOp::GtE => Op::Ge,
        CmpOp::Is => Op::Is,
        CmpOp::IsNot => Op::IsNot,
        CmpOp::In => Op::In,
        CmpOp::NotIn => Op::NotIn,
    }
}
