//! Statements, loops and assignment targets.

use kringel_bytecode::{Constant, Instruction, Op};
use ruff_python_ast::statement_visitor::{StatementVisitor, walk_stmt};
use ruff_python_ast::visitor::{Visitor, walk_comprehension, walk_expr, walk_parameters};
use ruff_python_ast::{
    Comprehension, Expr, Stmt, StmtAnnAssign, StmtAssert, StmtAssign, StmtAugAssign, StmtFor,
    StmtIf, StmtWhile,
};
use ruff_text_size::{Ranged, TextRange, TextSize};

use super::exceptions::Exit;
use super::expressions::{MAX_OPERANDS, in_place};
use super::{Label, Lowered, Lowering};
use crate::CompileError;
use crate::literals::{Literal, NONE, is_always_true, literal};
use crate::scope::ScopeKind;

/// The limit of `CPython`.
const MAX_NESTED_BLOCKS: usize = 21;
/// How many targets can be before or after one with a star. Both counts share an
/// operand of [`Op::UnpackRest`].
const MAX_TARGETS_BESIDE_STAR: usize = 255;
/// The variable with the annotations of a module or class.
const ANNOTATIONS: &str = "__annotations__";

/// Where `break` and `continue` go.
#[derive(Default)]
pub struct Loop {
    pub(super) action_depth: usize,
    pub(super) end: Label,
    pub(super) next_round: Label,
}

impl Lowering<'_> {
    pub fn statements(&mut self, body: &[Stmt]) -> Lowered {
        body.iter()
            .try_for_each(|statement| self.statement(statement))
    }

    fn statement(&mut self, statement: &Stmt) -> Lowered {
        // Do not add a `_` arm. A new kind of statement must not be ignored.
        let feature = match statement {
            Stmt::Expr(statement) => return self.discard(&statement.value),
            Stmt::Assign(assign) => return self.assign(assign),
            Stmt::AugAssign(assign) => return self.augmented_assign(assign),
            Stmt::If(branch) => return self.if_statement(branch),
            Stmt::While(repeat) => return self.while_statement(repeat),
            Stmt::For(repeat) if !repeat.is_async => return self.for_statement(repeat),
            Stmt::AnnAssign(assign) => return self.annotated_assign(assign),
            Stmt::Delete(delete) => {
                return delete.targets.iter().try_for_each(|node| self.delete(node));
            }
            Stmt::Assert(assertion) => return self.assert(assertion),
            Stmt::FunctionDef(function) => return self.function(function),
            Stmt::ClassDef(class) => return self.class(class),
            Stmt::Return(node) => {
                if !self.is_function() {
                    return Err(self.syntax(node, "'return' outside function"));
                }
                return self.return_value(node.start(), node.value.as_deref());
            }
            Stmt::Break(node) => {
                return self.leave_round(node, "'break' outside loop", Exit::Break);
            }
            Stmt::Continue(node) => {
                return self.leave_round(node, "'continue' not properly in loop", Exit::Continue);
            }
            // `scope` has already used these.
            Stmt::Global(_) | Stmt::Nonlocal(_) | Stmt::Pass(_) => return Ok(()),
            Stmt::TypeAlias(_) => "a type alias",
            Stmt::For(_) if self.is_coroutine() => "async for",
            Stmt::For(node) => {
                return Err(self.syntax(node, "'async for' outside async function"));
            }
            Stmt::With(node) if node.is_async && !self.is_coroutine() => {
                return Err(self.syntax(node, "'async with' outside async function"));
            }
            Stmt::With(node) => return self.with_statement(node),
            Stmt::Match(node) => return self.match_statement(node),
            Stmt::Raise(node) => return self.raise_statement(node),
            Stmt::Try(node) if node.is_star => "except*",
            Stmt::Try(node) => return self.try_statement(node),
            Stmt::Import(node) => return self.import(node),
            Stmt::ImportFrom(node) => return self.import_from(node),
            Stmt::IpyEscapeCommand(_) => "an IPython command",
        };
        Err(self.unsupported(statement, feature))
    }

    /// Runs an expression without using its value.
    pub fn discard(&mut self, expression: &Expr) -> Lowered {
        if literal(self.module.source, expression)?.is_some() {
            return Ok(());
        }
        let mark = self.body.next_register;
        self.operand(expression)?;
        self.body.next_register = mark;
        Ok(())
    }

    fn assign(&mut self, assign: &StmtAssign) -> Lowered {
        if let [target] = assign.targets.as_slice() {
            return match pairs(target, &assign.value) {
                Some((targets, values)) => self.assign_each(targets, values),
                None => self.assign_value(target, &assign.value),
            };
        }
        let mark = self.body.next_register;
        let targets = range_of(&assign.targets);
        let value = self.operand_before(&assign.value, targets)?;
        for target in &assign.targets {
            self.assign_target(target, value)?;
        }
        self.body.next_register = mark;
        Ok(())
    }

    /// Evaluates an expression and assigns its value to a target.
    fn assign_value(&mut self, target: &Expr, value: &Expr) -> Lowered {
        if let Expr::Name(name) = target
            && let Some(local) = self.local(&name.id)
        {
            self.evaluate(value, local)?;
            return self.store_name(name.start(), &name.id, local);
        }
        let mark = self.body.next_register;
        let value = self.operand_before(value, before_use(target))?;
        self.assign_target(target, value)?;
        self.body.next_register = mark;
        Ok(())
    }

    /// Assigns each value to the target at the same place, without creating a tuple.
    ///
    /// Like with a tuple, this evaluates all values before it changes the first target.
    fn assign_each(&mut self, targets: &[Expr], values: &[Expr]) -> Lowered {
        let mark = self.body.next_register;
        let start = targets
            .first()
            .map_or_else(TextSize::default, Ranged::start);
        let end = values.last().map_or_else(TextSize::default, Ranged::end);
        let mut registers = Vec::with_capacity(values.len());
        for (target, value) in targets.iter().zip(values) {
            // Nobody can notice when a constant is loaded, so it can go straight to
            // its target.
            if literal(self.module.source, value)?.is_some() {
                registers.push(None);
                continue;
            }
            let later = [
                TextRange::new(value.end(), end),
                TextRange::new(start, before_use(target).end()),
            ];
            registers.push(Some(self.operand_before_all(value, &later)?));
        }
        for ((target, value), register) in targets.iter().zip(values).zip(registers) {
            match register {
                Some(register) => self.assign_target(target, register)?,
                None => self.assign_value(target, value)?,
            }
        }
        self.body.next_register = mark;
        Ok(())
    }

    /// Assigns the value in a register to a target.
    ///
    /// The register must not belong to a local that the target changes before it uses
    /// the value.
    pub fn assign_target(&mut self, target: &Expr, value: u16) -> Lowered {
        let position = target.start();
        let mark = self.body.next_register;
        match target {
            Expr::Name(name) => self.store_name(position, &name.id, value)?,
            Expr::Attribute(node) => {
                let position = node.attr.start();
                self.check_assignable(position, &node.attr)?;
                let object = self.operand(&node.value)?;
                let site = self.site(position, &node.attr)?;
                self.emit(position, Instruction::abc(Op::SetAttr, object, value, site))?;
            }
            Expr::Subscript(node) => {
                let object = self.operand_before(&node.value, node.slice.range())?;
                let index = self.operand(&node.slice)?;
                self.emit(
                    position,
                    Instruction::abc(Op::SetItem, object, index, value),
                )?;
            }
            Expr::Tuple(tuple) => self.unpack(position, &tuple.elts, value)?,
            Expr::List(list) => self.unpack(position, &list.elts, value)?,
            Expr::Starred(_) => {
                let message = "starred assignment target must be in a list or tuple";
                return Err(self.syntax(target, message));
            }
            // The parser has already rejected everything else.
            _ => return Err(self.unsupported(target, "this assignment target")),
        }
        self.body.next_register = mark;
        Ok(())
    }

    /// Assigns the items of a value to targets.
    fn unpack(&mut self, position: TextSize, targets: &[Expr], value: u16) -> Lowered {
        let count = self.register(targets.len(), position)?;
        if let Some(first) = self.neighbouring_locals(targets) {
            // This writes nothing before all items are there.
            self.emit(position, Instruction::abc(Op::Unpack, first, value, count))?;
            for (local, target) in (first..=u16::MAX).zip(targets) {
                self.assign_target(target, local)?;
            }
            return Ok(());
        }
        let first = self.register(self.body.next_register, position)?;
        let instruction = match targets.iter().position(Expr::is_starred_expr) {
            None => Instruction::abc(Op::Unpack, first, value, count),
            Some(before) => {
                let source = self.module.source;
                if before > MAX_TARGETS_BESIDE_STAR {
                    let message = "too many expressions in star-unpacking assignment";
                    return Err(source.syntax(position, message));
                }
                let mut others = targets.iter().skip(before.saturating_add(1));
                if others.clone().any(Expr::is_starred_expr) {
                    let message = "multiple starred expressions in assignment";
                    return Err(source.syntax(position, message));
                }
                // CPython has a much higher limit here.
                if others.nth(MAX_TARGETS_BESIDE_STAR).is_some() {
                    let feature = "a starred target with more than 255 targets after it";
                    return Err(source.unsupported(position, feature));
                }
                let after = targets.len().saturating_sub(before).saturating_sub(1);
                let counts = before.saturating_mul(256).saturating_add(after);
                let counts = self.register(counts, position)?;
                Instruction::abc(Op::UnpackRest, first, value, counts)
            }
        };
        for _ in targets {
            self.push_register(position)?;
        }
        self.emit(position, instruction)?;
        for (item, target) in (first..=u16::MAX).zip(targets) {
            let target = match target {
                Expr::Starred(starred) => &starred.value,
                _ => target,
            };
            self.assign_target(target, item)?;
        }
        Ok(())
    }

    /// Returns the first register if all targets are locals and their registers follow
    /// each other.
    fn neighbouring_locals(&self, targets: &[Expr]) -> Option<u16> {
        let local = |target: &Expr| self.local(&target.as_name_expr()?.id);
        let first = local(targets.first()?)?;
        let mut expected = first..=u16::MAX;
        let mut locals = targets.iter().map(local);
        locals
            .all(|local| local.is_some() && local == expected.next())
            .then_some(first)
    }

    fn augmented_assign(&mut self, assign: &StmtAugAssign) -> Lowered {
        let position = assign.start();
        let op = in_place(assign.op);
        let right = assign.value.range();
        let mark = self.body.next_register;
        // Python reads the target before it runs the right side, and evaluates its
        // parts only once.
        match &*assign.target {
            Expr::Name(name) => {
                let old = self.operand_before(&assign.target, right)?;
                let value = self.operand(&assign.value)?;
                let target = self.local(&name.id).unwrap_or(old);
                self.emit(position, Instruction::abc(op, target, old, value))?;
                self.store_name(position, &name.id, target)?;
            }
            Expr::Attribute(node) => {
                let place = node.attr.start();
                let object = self.operand_before(&node.value, right)?;
                let old = self.push_register(place)?;
                let site = self.site(place, &node.attr)?;
                self.emit(place, Instruction::abc(Op::GetAttr, old, object, site))?;
                let value = self.operand(&assign.value)?;
                self.emit(position, Instruction::abc(op, old, old, value))?;
                let site = self.site(place, &node.attr)?;
                self.emit(place, Instruction::abc(Op::SetAttr, object, old, site))?;
            }
            Expr::Subscript(node) => {
                let place = node.start();
                let later = TextRange::new(node.slice.start(), right.end());
                let object = self.operand_before(&node.value, later)?;
                let index = self.operand_before(&node.slice, right)?;
                let old = self.push_register(place)?;
                self.emit(place, Instruction::abc(Op::GetItem, old, object, index))?;
                let value = self.operand(&assign.value)?;
                self.emit(position, Instruction::abc(op, old, old, value))?;
                self.emit(place, Instruction::abc(Op::SetItem, object, index, old))?;
            }
            // The parser has already rejected everything else.
            target => return Err(self.unsupported(target, "this assignment target")),
        }
        self.body.next_register = mark;
        Ok(())
    }

    fn annotated_assign(&mut self, assign: &StmtAnnAssign) -> Lowered {
        // If the parentheses are around the whole target, the statement starts before it.
        if assign.start() == assign.target.start() && starts_in_parentheses(&assign.target) {
            return Err(self.syntax(&*assign.target, "illegal target for annotation"));
        }
        if let Some(value) = &assign.value {
            self.assign_value(&assign.target, value)?;
        } else {
            self.discard_target(&assign.target)?;
        }
        if self.is_function() {
            return self.skip_annotation(&assign.annotation);
        }
        match &*assign.target {
            Expr::Name(name) if assign.simple => {
                self.store_annotation(assign.start(), &name.id, &assign.annotation)
            }
            _ => self.discard(&assign.annotation),
        }
    }

    /// Python never evaluates the annotations of variables in a function. But a `yield`
    /// in there still makes the function a generator.
    fn skip_annotation(&self, annotation: &Expr) -> Lowered {
        let mut finder = SuspensionFinder::default();
        finder.visit_expr(annotation);
        finder.found.map_or(Ok(()), |(position, feature)| {
            if feature == "await" && self.is_coroutine() {
                return Ok(());
            }
            Err(self.module.source.unsupported(position, feature))
        })
    }

    /// Runs the parts of a target that has an annotation but gets no value.
    fn discard_target(&mut self, target: &Expr) -> Lowered {
        match target {
            Expr::Attribute(node) => {
                self.check_assignable(node.attr.start(), &node.attr)?;
                self.discard(&node.value)
            }
            Expr::Subscript(node) => {
                self.discard(&node.value)?;
                self.discard_index(&node.slice)
            }
            Expr::Name(name) => self.check_assignable(name.start(), &name.id),
            _ => Ok(()),
        }
    }

    /// Runs the parts of an index without creating a tuple or slice, like `CPython`.
    fn discard_index(&mut self, index: &Expr) -> Lowered {
        match index {
            Expr::Tuple(tuple) => {
                let mut entries = tuple.elts.iter();
                entries.try_for_each(|entry| self.discard_index(entry))
            }
            Expr::Slice(slice) => {
                let mut parts = [&slice.lower, &slice.upper, &slice.step].into_iter();
                parts.try_for_each(|part| part.as_ref().map_or(Ok(()), |part| self.discard(part)))
            }
            _ => self.discard(index),
        }
    }

    fn store_annotation(&mut self, position: TextSize, name: &str, annotation: &Expr) -> Lowered {
        if !self.body.has_annotations {
            // Without this check, a class could change the annotations of its module.
            let feature = "an annotation without '__annotations__'; this is a bug in Kringel; it";
            return Err(self.module.source.unsupported(position, feature));
        }
        let mark = self.body.next_register;
        let value = self.operand(annotation)?;
        let annotations = self.push_register(position)?;
        self.load_name(position, ANNOTATIONS, annotations)?;
        let key = self.push_register(position)?;
        let name = Constant::Str(self.mangle(name).into_owned());
        self.load_literal(position, Literal::Large(name), key)?;
        self.emit(
            position,
            Instruction::abc(Op::SetItem, annotations, key, value),
        )?;
        self.body.next_register = mark;
        Ok(())
    }

    /// Creates `__annotations__` if a statement in the body of a module or class has an
    /// annotation. Call this before the first statement, also before the doc string is
    /// stored.
    pub fn create_annotations(&mut self, position: TextSize, body: &[Stmt]) -> Lowered {
        let mut finder = AnnotationFinder::default();
        finder.visit_body(body);
        if !finder.has_annotation {
            return Ok(());
        }
        self.body.has_annotations = true;
        let mark = self.body.next_register;
        let annotations = self.push_register(position)?;
        let mut end = Label::default();
        if self.module.scopes.get(self.body.scope).kind == ScopeKind::Class || self.dynamic {
            // A metaclass or the caller of exec may have supplied it.
            let index = self.name_index(ANNOTATIONS);
            self.emit_index(position, Op::LoadNamespace, annotations, index)?;
            self.jump(position, Op::JumpIfSet, annotations, &mut end)?;
        }
        let instruction = Instruction::abc(Op::BuildDict, annotations, annotations, 0);
        self.emit(position, instruction)?;
        self.store_name(position, ANNOTATIONS, annotations)?;
        self.bind(position, &mut end)?;
        self.body.next_register = mark;
        Ok(())
    }

    fn delete(&mut self, target: &Expr) -> Lowered {
        let position = target.start();
        let mark = self.body.next_register;
        match target {
            Expr::Name(name) => self.delete_name(position, &name.id)?,
            Expr::Attribute(node) => {
                let position = node.attr.start();
                let object = self.operand(&node.value)?;
                let index = self.name_index(&node.attr);
                self.emit_index(position, Op::DeleteAttr, object, index)?;
            }
            Expr::Subscript(node) => {
                let object = self.operand_before(&node.value, node.slice.range())?;
                let index = self.operand(&node.slice)?;
                self.emit(position, Instruction::abc(Op::DeleteItem, object, index, 0))?;
            }
            Expr::Tuple(tuple) => tuple.elts.iter().try_for_each(|node| self.delete(node))?,
            Expr::List(list) => list.elts.iter().try_for_each(|node| self.delete(node))?,
            // The parser has already rejected everything else.
            _ => return Err(self.unsupported(target, "this target of 'del'")),
        }
        self.body.next_register = mark;
        Ok(())
    }

    fn assert(&mut self, assertion: &StmtAssert) -> Lowered {
        // CPython reports the line of the test.
        let position = assertion.test.start();
        let mark = self.body.next_register;
        let mut end = Label::default();
        self.jump_if(&assertion.test, true, &mut end)?;
        let instruction = if let Some(message) = &assertion.msg {
            let message = self.operand(message)?;
            Instruction::abc(Op::RaiseAssertion, message, 1, 0)
        } else {
            Instruction::abc(Op::RaiseAssertion, 0, 0, 0)
        };
        self.emit(position, instruction)?;
        self.body.state = None;
        self.body.next_register = mark;
        self.bind(position, &mut end)
    }

    fn if_statement(&mut self, branch: &StmtIf) -> Lowered {
        let position = branch.start();
        let first = (Some(&*branch.test), branch.body.as_slice());
        let others = branch.elif_else_clauses.iter();
        let others = others.map(|clause| (clause.test.as_ref(), clause.body.as_slice()));
        let mut clauses = std::iter::once(first).chain(others).peekable();
        let mut end = Label::default();
        while let Some((test, body)) = clauses.next() {
            let mut next = Label::default();
            if let Some(test) = test {
                // The test itself can jump to where `break` and `continue` go.
                if let Some(label) = only_leaves_round(body)
                    && self
                        .body
                        .loops
                        .last()
                        .is_some_and(|inner| inner.action_depth == self.body.actions.len())
                    && let Some(mut inner) = self.body.loops.pop()
                {
                    self.jump_if(test, true, label(&mut inner))?;
                    self.body.loops.push(inner);
                    continue;
                }
                self.jump_if(test, false, &mut next)?;
            }
            self.statements(body)?;
            if clauses.peek().is_some() {
                self.jump(position, Op::Jump, 0, &mut end)?;
            }
            self.bind(position, &mut next)?;
        }
        self.bind(position, &mut end)
    }

    fn while_statement(&mut self, repeat: &StmtWhile) -> Lowered {
        let position = repeat.start();
        self.check_block_depth(repeat)?;
        let mut body = Label::default();
        let mut otherwise = Label::default();
        let mut inner = if is_always_true(&repeat.test) {
            self.bind_loop(repeat.range(), &mut body)?;
            let mut inner = self.loop_body(&repeat.body, body)?;
            self.jump(position, Op::Jump, 0, &mut inner.next_round)?;
            inner
        } else {
            // The test comes before and after the body, so that each round takes
            // only one jump.
            self.jump_if(&repeat.test, false, &mut otherwise)?;
            self.bind_loop(repeat.range(), &mut body)?;
            let mut inner = self.loop_body(&repeat.body, Label::default())?;
            self.bind(position, &mut inner.next_round)?;
            self.jump_if(&repeat.test, true, &mut body)?;
            inner
        };
        // An endless loop never jumps here, so its `else` creates no instructions.
        self.bind(position, &mut otherwise)?;
        // A `break` in here belongs to the loop around this one.
        self.statements(&repeat.orelse)?;
        self.bind(position, &mut inner.end)
    }

    fn for_statement(&mut self, repeat: &StmtFor) -> Lowered {
        self.check_block_depth(repeat)?;
        let position = repeat.iter.start();
        let mark = self.body.next_register;
        // The iterator keeps its register until the loop ends.
        let iterator = self.iterator(&repeat.iter)?;
        let mut start = Label::default();
        let mut otherwise = Label::default();
        self.bind_loop(repeat.range(), &mut start)?;
        self.next_item(position, iterator, &repeat.target, &mut otherwise)?;

        let mut inner = self.loop_body(&repeat.body, start)?;
        self.jump(position, Op::Jump, 0, &mut inner.next_round)?;
        self.body.next_register = mark;
        self.bind(position, &mut otherwise)?;
        // A `break` in here belongs to the loop around this one.
        self.statements(&repeat.orelse)?;
        self.bind(position, &mut inner.end)
    }

    /// Writes an iterator to the next register and takes it.
    pub fn iterator(&mut self, iterable: &Expr) -> Result<u16, CompileError> {
        let position = iterable.start();
        let mark = self.body.next_register;
        let value = self.operand(iterable)?;
        self.body.next_register = mark;
        let iterator = self.push_register(position)?;
        self.emit(position, Instruction::abc(Op::GetIter, iterator, value, 0))?;
        Ok(iterator)
    }

    /// Assigns the next item, or jumps if there is none.
    pub fn next_item(
        &mut self,
        position: TextSize,
        iterator: u16,
        target: &Expr,
        done: &mut Label,
    ) -> Lowered {
        let mark = self.body.next_register;
        // The item can go straight to a local.
        let name = target.as_name_expr();
        let item = match name.and_then(|name| self.local(&name.id)) {
            Some(local) => local,
            None => self.push_register(position)?,
        };
        self.for_iter(position, iterator, item, done)?;
        self.assign_target(target, item)?;
        self.body.next_register = mark;
        Ok(())
    }

    pub(super) fn check_block_depth(&self, block: &impl Ranged) -> Lowered {
        if self
            .body
            .loops
            .len()
            .saturating_add(self.body.actions.len())
            >= MAX_NESTED_BLOCKS
        {
            return Err(self.syntax(block, "too many statically nested blocks"));
        }
        Ok(())
    }

    /// Compiles the body of a loop and returns the labels that it used.
    fn loop_body(&mut self, body: &[Stmt], next_round: Label) -> Result<Loop, CompileError> {
        self.body.loops.push(Loop {
            action_depth: self.body.actions.len(),
            end: Label::default(),
            next_round,
        });
        self.statements(body)?;
        Ok(self.body.loops.pop().unwrap_or_default())
    }

    /// Jumps to a label of the innermost loop.
    fn leave_round(&mut self, node: &impl Ranged, message: &str, exit: Exit) -> Lowered {
        if self.body.loops.is_empty() {
            return Err(self.syntax(node, message));
        }
        self.exit(node.start(), exit)
    }

    pub fn return_value(&mut self, position: TextSize, value: Option<&Expr>) -> Lowered {
        // Both sides return on their own, which saves a jump.
        if let Some(Expr::If(choice)) = value {
            let mut otherwise = Label::default();
            self.jump_if(&choice.test, false, &mut otherwise)?;
            self.return_value(position, Some(&choice.body))?;
            self.bind(position, &mut otherwise)?;
            return self.return_value(position, Some(&choice.orelse));
        }
        let mark = self.body.next_register;
        let register = if let Some(value) = value {
            if self.body.actions.is_empty() {
                self.operand(value)?
            } else {
                // Cleanup can delete a local used as the result.
                self.push(value)?
            }
        } else {
            let none = self.push_register(position)?;
            self.emit(position, Instruction::wide(Op::LoadSpecial, none, NONE))?;
            none
        };
        self.exit(position, Exit::Return(register))?;
        self.body.next_register = mark;
        Ok(())
    }
}

/// Returns the targets and values of an assignment like `a, b = b, a`.
fn pairs<'ast>(target: &'ast Expr, value: &'ast Expr) -> Option<(&'ast [Expr], &'ast [Expr])> {
    let entries = |node: &'ast Expr| {
        let entries = match node {
            Expr::Tuple(tuple) => &tuple.elts,
            Expr::List(list) => &list.elts,
            _ => return None,
        };
        let is_simple = !entries.iter().any(Expr::is_starred_expr);
        is_simple.then_some(entries.as_slice())
    };
    let (targets, values) = (entries(target)?, entries(value)?);
    // Longer ones would need many registers for the values.
    let is_short = values.len() <= MAX_OPERANDS;
    (is_short && targets.len() == values.len()).then_some((targets, values))
}

/// Returns the part of a target that runs before the target uses its value.
fn before_use(target: &Expr) -> TextRange {
    match target {
        // The first step of these is to use the value.
        Expr::Name(_) | Expr::Tuple(_) | Expr::List(_) => TextRange::empty(target.start()),
        _ => target.range(),
    }
}

/// Returns the label for the body of an `if` that is only `break` or `continue`.
fn only_leaves_round(body: &[Stmt]) -> Option<fn(&mut Loop) -> &mut Label> {
    match body {
        [Stmt::Break(_)] => Some(|inner| &mut inner.end),
        [Stmt::Continue(_)] => Some(|inner| &mut inner.next_round),
        _ => None,
    }
}

/// Looks for annotations of variables, but not in inner functions and classes.
#[derive(Default)]
struct AnnotationFinder {
    has_annotation: bool,
}

impl StatementVisitor<'_> for AnnotationFinder {
    fn visit_stmt(&mut self, statement: &Stmt) {
        match statement {
            Stmt::AnnAssign(_) => self.has_annotation = true,
            Stmt::FunctionDef(_) | Stmt::ClassDef(_) => {}
            _ => walk_stmt(self, statement),
        }
    }
}

/// Looks for the first expression that makes the function around it a generator or a
/// coroutine.
#[derive(Default)]
struct SuspensionFinder {
    found: Option<(TextSize, &'static str)>,
}

impl Visitor<'_> for SuspensionFinder {
    fn visit_comprehension(&mut self, comprehension: &Comprehension) {
        if comprehension.is_async {
            let found = (comprehension.start(), "async for");
            self.found.get_or_insert(found);
        }
        walk_comprehension(self, comprehension);
    }

    fn visit_expr(&mut self, expression: &Expr) {
        let feature = match expression {
            Expr::Await(_) => "await",
            // The other parts of these two belong to functions of their own.
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    walk_parameters(self, parameters);
                }
                return;
            }
            Expr::Generator(generator) => {
                if let Some(first) = generator.generators.first() {
                    self.visit_expr(&first.iter);
                }
                return;
            }
            _ => return walk_expr(self, expression),
        };
        let found = (expression.start(), feature);
        self.found.get_or_insert(found);
    }
}

/// Returns true for targets like `(a).b` and `(a)[1].b`. `CPython` allows no annotation
/// for these, but it does for `(a()).b`.
fn starts_in_parentheses(target: &Expr) -> bool {
    let mut node = target;
    while node.start() == target.start() {
        node = match node {
            Expr::Attribute(node) => &node.value,
            Expr::Subscript(node) => &node.value,
            Expr::Call(node) => &node.func,
            _ => return false,
        };
    }
    matches!(
        node,
        Expr::Name(_) | Expr::Attribute(_) | Expr::Subscript(_)
    )
}

/// Returns the range from the first node to the last one.
fn range_of(nodes: &[Expr]) -> TextRange {
    let start = nodes.first().map_or_else(TextSize::default, Ranged::start);
    let end = nodes.last().map_or_else(TextSize::default, Ranged::end);
    TextRange::new(start, end)
}
