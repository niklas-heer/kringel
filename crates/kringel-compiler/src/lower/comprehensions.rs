//! List, set and dictionary comprehensions.
//!
//! They run inside the function around them, as in `CPython` 3.12. Their variables
//! have registers of their own there.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{Comprehension, Expr, ExprDictComp};
use ruff_text_size::Ranged;

use super::{Label, Lowered, Lowering};
use crate::CompileError;

/// A `for` of a comprehension.
#[derive(Default)]
pub(super) struct Round {
    /// Gets the next item.
    pub(super) start: Label,
    pub(super) end: Label,
}

impl Lowering<'_> {
    pub fn comprehension(&mut self, expression: &Expr, target: u16) -> Lowered {
        let position = expression.start();
        let (generators, build): (&[Comprehension], Op) = match expression {
            Expr::ListComp(node) => (&node.generators, Op::BuildList),
            Expr::SetComp(node) => (&node.generators, Op::BuildSet),
            Expr::DictComp(node) => (&node.generators, Op::BuildDict),
            _ => return Err(self.unsupported(expression, "this comprehension")),
        };
        if generators.iter().any(|generator| generator.is_async) {
            if self.is_coroutine() {
                return Err(self.unsupported(expression, "an asynchronous comprehension"));
            }
            let message = "asynchronous comprehension outside of an asynchronous function";
            return Err(self.syntax(expression, message));
        }
        let mark = self.body.next_register;
        // The target can be a local that the comprehension still reads.
        let result = self.push_register(position)?;
        let marker = self.module.scopes.get(self.body.scope).marker;

        // This is not recursive, because there can be hundreds of `for`.
        let mut rounds: Vec<Round> = Vec::new();
        for generator in generators {
            let iterator = self.iterator(&generator.iter)?;
            if rounds.is_empty() {
                // Only the first iterable belongs to the scope outside.
                if let Some(marker) = marker {
                    self.protect_marker(marker);
                }
                self.enter_comprehension(position, self.scope_of(expression)?)?;
                self.emit(position, Instruction::abc(build, result, result, 0))?;
            }
            rounds.push(self.start_round(expression, generator, iterator)?);
        }
        self.add_element(expression, result)?;
        for round in rounds.iter_mut().rev() {
            self.jump(position, Op::Jump, 0, &mut round.start)?;
            self.bind(position, &mut round.end)?;
        }
        // The first iterable runs outside. Nested scopes have their own registers
        // and shorter ranges, so even a caught exception needs no cleanup here.
        if let Some(start) = rounds.first().and_then(|round| round.start.position) {
            let end = self.body.instructions.len();
            for slot in self.module.scopes.get(self.body.scope).local_registers() {
                if let Some(name) = self.body.locals.get_mut(usize::from(slot)) {
                    *name = kringel_bytecode::comprehension_local(name, start, end);
                }
            }
        }
        self.leave_comprehension(position)?;
        if marker.is_some() {
            self.restore_marker(position)?;
        }

        self.body.next_register = mark;
        if result == target {
            return Ok(());
        }
        self.emit(position, Instruction::abc(Op::Move, target, result, 0))
    }

    /// Gets the next item, assigns it and checks the conditions.
    pub(super) fn start_round(
        &mut self,
        comprehension: &Expr,
        generator: &Comprehension,
        iterator: u16,
    ) -> Result<Round, CompileError> {
        let position = generator.iter.start();
        let mut round = Round::default();
        self.bind_loop(comprehension.range(), &mut round.start)?;
        self.next_item(position, iterator, &generator.target, &mut round.end)?;
        for test in &generator.ifs {
            self.jump_if(test, false, &mut round.start)?;
        }
        Ok(round)
    }

    /// Adds one element to the result.
    fn add_element(&mut self, comprehension: &Expr, result: u16) -> Lowered {
        let (position, instruction) = match comprehension {
            Expr::ListComp(node) => {
                let element = self.operand(&node.elt)?;
                let instruction = Instruction::abc(Op::ListAppend, result, element, 0);
                (node.elt.start(), instruction)
            }
            Expr::SetComp(node) => {
                let element = self.operand(&node.elt)?;
                let instruction = Instruction::abc(Op::SetAdd, result, element, 0);
                (node.elt.start(), instruction)
            }
            Expr::DictComp(ExprDictComp {
                key: Some(key),
                value,
                ..
            }) => {
                let key_register = self.operand_before(key, value.range())?;
                let value = self.operand(value)?;
                let instruction = Instruction::abc(Op::DictSet, result, key_register, value);
                (key.start(), instruction)
            }
            // Python 3.12 does not have this.
            _ => return Err(self.unsupported(comprehension, "'**' in a comprehension")),
        };
        self.emit(position, instruction)
    }
}
