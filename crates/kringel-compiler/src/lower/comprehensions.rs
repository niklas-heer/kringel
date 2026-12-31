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
struct Round {
    /// Gets the next item.
    start: Label,
    end: Label,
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
            let message = "asynchronous comprehension outside of an asynchronous function";
            return Err(self.syntax(expression, message));
        }
        let mark = self.body.next_register;
        // The target can be a local that the comprehension still reads.
        let result = self.push_register(position)?;

        // This is not recursive, because the number of `for` has no limit.
        let mut rounds: Vec<Round> = Vec::new();
        for generator in generators {
            let iterator = self.iterator(&generator.iter)?;
            if rounds.is_empty() {
                // Only the first iterable belongs to the scope outside.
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
        self.leave_comprehension();

        self.body.next_register = mark;
        if result == target {
            return Ok(());
        }
        self.emit(position, Instruction::abc(Op::Move, target, result, 0))
    }

    /// Writes an iterator to the next register and takes it.
    fn iterator(&mut self, iterable: &Expr) -> Result<u16, CompileError> {
        let position = iterable.start();
        let mark = self.body.next_register;
        let value = self.operand(iterable)?;
        self.body.next_register = mark;
        let iterator = self.push_register(position)?;
        self.emit(position, Instruction::abc(Op::GetIter, iterator, value, 0))?;
        Ok(iterator)
    }

    /// Gets the next item, assigns it and checks the conditions.
    fn start_round(
        &mut self,
        comprehension: &Expr,
        generator: &Comprehension,
        iterator: u16,
    ) -> Result<Round, CompileError> {
        let position = generator.iter.start();
        let mut round = Round::default();
        self.bind_loop(comprehension.range(), &mut round.start)?;
        let mark = self.body.next_register;
        let name = generator.target.as_name_expr();
        let item = match name.and_then(|name| self.local(&name.id)) {
            Some(local) => local,
            None => self.push_register(position)?,
        };
        self.for_iter(position, iterator, item, &mut round.end)?;
        self.assign_target(&generator.target, item)?;
        self.body.next_register = mark;
        for test in &generator.ifs {
            self.jump_if(test, false, &mut round.start)?;
        }
        Ok(round)
    }

    /// Adds one element to the result.
    fn add_element(&mut self, comprehension: &Expr, result: u16) -> Lowered {
        let mark = self.body.next_register;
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
        self.body.next_register = mark;
        self.emit(position, instruction)
    }
}
