//! A generator expression is a call with one argument, its outer iterator.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{Expr, ExprGenerator};
use ruff_text_size::{Ranged, TextSize};

use super::{Lowered, Lowering};
use crate::literals::NONE;

impl Lowering<'_> {
    pub(super) fn delegate_expression(
        &mut self,
        pos: TextSize,
        expr: &Expr,
        target: u16,
    ) -> Lowered {
        let mark = self.body.next_register;
        let source = self.operand(expr)?;
        self.body.next_register = mark;
        self.delegate(pos, source, target, u16::from(self.is_coroutine()))
    }

    pub(super) fn delegate(
        &mut self,
        pos: TextSize,
        source: u16,
        target: u16,
        mode: u16,
    ) -> Lowered {
        let mark = self.body.next_register;
        let iterator = self.push_register(pos)?;
        let sent = self.push_register(pos)?;
        // A yield must not overwrite an assignment target. Only commit the
        // result after the delegate has returned successfully.
        let result = self.push_register(pos)?;
        self.emit(pos, Instruction::abc(Op::Delegate, iterator, source, mode))?;
        self.emit(pos, Instruction::wide(Op::LoadSpecial, sent, NONE))?;
        self.emit(pos, Instruction::abc(Op::Send, result, iterator, sent))?;
        self.emit(pos, Instruction::wide(Op::Jump, 0, 2))?;
        self.emit(pos, Instruction::abc(Op::Yield, result, sent, 0))?;
        self.emit(pos, Instruction::wide(Op::Jump, 0, -4))?;
        self.body.next_register = mark;
        self.emit(pos, Instruction::abc(Op::Move, target, result, 0))
    }

    pub(super) fn suspend(
        &mut self,
        position: TextSize,
        value: Option<&Expr>,
        target: u16,
    ) -> Lowered {
        let mark = self.body.next_register;
        let item = if let Some(value) = value {
            self.operand(value)?
        } else {
            let item = self.push_register(position)?;
            self.emit(position, Instruction::wide(Op::LoadSpecial, item, NONE))?;
            item
        };
        self.body.next_register = mark;
        self.emit(position, Instruction::abc(Op::Yield, item, target, 0))
    }

    pub(super) fn generator_expression(
        &mut self,
        expression: &Expr,
        node: &ExprGenerator,
        target: u16,
    ) -> Lowered {
        let position = expression.start();
        if node.generators.iter().any(|g| g.is_async) {
            return Err(self.unsupported(expression, "an asynchronous generator expression"));
        }
        let Some((first, rest)) = node.generators.split_first() else {
            return Err(self.syntax(expression, "expected 'for'"));
        };
        let scope = self.scope_of(expression)?;
        self.enter_scope(position, scope)?;
        // Scope analysis assigns parameter .0 to the first register.
        let mut rounds = vec![self.start_round(expression, first, 0)?];
        for clause in rest {
            let iterator = self.iterator(&clause.iter)?;
            rounds.push(self.start_round(expression, clause, iterator)?);
        }
        let ignored = self.push_register(position)?;
        self.suspend(node.elt.start(), Some(&node.elt), ignored)?;
        for mut round in rounds.into_iter().rev() {
            self.jump(position, Op::Jump, 0, &mut round.start)?;
            self.bind(position, &mut round.end)?;
        }
        let index = self.leave_scope(position)?;

        let mark = self.body.next_register;
        let function = self.push_register(position)?;
        self.make_function(position, function, index, scope, &[])?;
        self.iterator(&first.iter)?;
        self.body.next_register = mark;
        self.emit(position, Instruction::abc(Op::Call, target, function, 1))
    }
}
