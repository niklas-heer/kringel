//! Each manager protects the assignment, all later managers and the body.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{StmtWith, WithItem};
use ruff_text_size::{Ranged, TextSize};

use super::{Label, Lowered, Lowering};
use crate::literals::NONE;

impl Lowering<'_> {
    pub(super) fn with_statement(&mut self, node: &StmtWith) -> Lowered {
        self.with_items(node, &node.items)
    }

    fn with_items(&mut self, node: &StmtWith, items: &[WithItem]) -> Lowered {
        let Some((item, rest)) = items.split_first() else {
            return self.statements(&node.body);
        };
        self.check_block_depth(item)?;
        let pos = item.context_expr.start();
        let mark = self.body.next_register;
        // Replace the manager with its bound exit. It must sit below the
        // enter call and every temporary register used by the body.
        let manager = self.push(&item.context_expr)?;
        let enter = self.push_register(pos)?;
        let mode = if node.is_async { 2 } else { 0 };
        self.emit(pos, Instruction::abc(Op::BindSpecial, enter, manager, mode))?;
        let exit = manager;
        self.emit(
            pos,
            Instruction::abc(Op::BindSpecial, exit, manager, mode | 1),
        )?;
        self.emit(pos, Instruction::abc(Op::Call, enter, enter, 0))?;
        if node.is_async {
            self.delegate(pos, enter, enter, 2)?;
        }

        self.begin_cleanup(pos)?;
        if let Some(target) = &item.optional_vars {
            self.assign_target(target, enter)?;
        }
        self.with_items(node, rest)?;
        let mut cleanup = self.take_cleanup(pos)?;

        // Only the exceptional call can suppress an exception. Keep its
        // handled slot live until both the call and truth test succeed.
        let mut suppressed = Label::default();
        let mut end = Label::default();
        self.call_exit(pos, node.is_async, exit, Some(cleanup.result))?;
        self.jump(pos, Op::JumpIfTrue, exit, &mut suppressed)?;
        self.reraise(pos)?;
        self.bind(pos, &mut suppressed)?;
        self.pop_slot(pos)?;
        self.jump(pos, Op::Jump, 0, &mut end)?;

        self.bind(pos, &mut cleanup.entry)?;
        self.call_exit(pos, node.is_async, exit, None)?;
        self.finish_cleanup(pos, &cleanup)?;
        self.bind(pos, &mut end)?;
        self.body.next_register = mark;
        Ok(())
    }

    fn call_exit(
        &mut self,
        pos: TextSize,
        asynchronous: bool,
        exit: u16,
        error: Option<u16>,
    ) -> Lowered {
        let mark = self.body.next_register;
        // Call can overwrite the callee and all higher registers. Copy
        // the method above the pending return value and the exit reason.
        let callee = self.push_register(pos)?;
        self.emit(pos, Instruction::abc(Op::Move, callee, exit, 0))?;
        if let Some(error) = error {
            let first = self.push_register(pos)?;
            self.push_register(pos)?;
            self.push_register(pos)?;
            self.emit(pos, Instruction::abc(Op::ExcInfo, first, error, 0))?;
        } else {
            for _ in 0..3 {
                let arg = self.push_register(pos)?;
                self.emit(pos, Instruction::wide(Op::LoadSpecial, arg, NONE))?;
            }
        }
        self.emit(pos, Instruction::abc(Op::Call, exit, callee, 3))?;
        if asynchronous {
            self.delegate(pos, exit, exit, 3)?;
        }
        self.body.next_register = mark;
        Ok(())
    }
}
