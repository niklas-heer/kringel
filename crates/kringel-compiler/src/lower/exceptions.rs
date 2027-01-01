//! Exception ranges, handled slots and exits through shared cleanup bodies.

use kringel_bytecode::{ExceptionHandler, Instruction, Op};
use ruff_python_ast::{ExceptHandler, StmtRaise, StmtTry};
use ruff_text_size::{Ranged, TextSize};

use super::{Body, Label, Locals, Lowered, Lowering};
use crate::CompileError;
use crate::literals::NONE;

/// A block can protect several disjoint ranges. Only the innermost
/// protection applies to an instruction. Its handler runs under the next one.
pub(super) struct Region {
    exc: u16,
    keep: u16,
    ranges: Vec<usize>,
}

pub(super) enum Action {
    Catch(Region),
    Finally(Region, Cleanup),
    /// A handler or a running cleanup owns one handled slot. An alias
    /// needs its own protection to delete the name even on an error.
    Slot(Option<(String, Region)>),
}

#[derive(Clone, Copy)]
pub(super) enum Exit {
    Return(u16),
    Break,
    Continue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reason {
    Normal,
    Exception,
    Return,
    Break,
    Continue,
}

impl Reason {
    const fn tag(self) -> i32 {
        match self {
            Self::Normal => 0,
            Self::Exception => 1,
            Self::Return => 2,
            Self::Break => 3,
            Self::Continue => 4,
        }
    }
}

pub(super) struct Cleanup {
    pub(super) entry: Label,
    reason: u16,
    pub(super) result: u16,
    paths: Vec<Reason>,
}

impl Body {
    fn region(&self, exc: u16) -> Region {
        let slots = self
            .actions
            .iter()
            .filter(|a| matches!(a, Action::Slot(_)))
            .count();
        Region {
            exc,
            keep: u16::try_from(slots).unwrap_or(u16::MAX),
            ranges: Vec::new(),
        }
    }

    pub(super) fn protect(&mut self, index: u32) {
        let Some(region) = self
            .actions
            .iter_mut()
            .rev()
            .find_map(|action| match action {
                Action::Finally(region, _)
                | Action::Catch(region)
                | Action::Slot(Some((_, region))) => Some(region),
                Action::Slot(None) => None,
            })
        else {
            return;
        };
        let end = index.saturating_add(1);
        if let Some(last) = region.ranges.last().and_then(|&i| self.handlers.get_mut(i))
            && last.end == index
        {
            last.end = end;
        } else {
            region.ranges.push(self.handlers.len());
            self.handlers.push(ExceptionHandler {
                start: index,
                end,
                target: 0,
                exc: region.exc,
                keep: region.keep,
            });
        }
    }
}

impl Lowering<'_> {
    pub(super) fn raise_statement(&mut self, node: &StmtRaise) -> Lowered {
        let mark = self.body.next_register;
        let (first, mode) = if let Some(exc) = &node.exc {
            if let Some(cause) = &node.cause {
                let first = self.push(exc)?;
                self.push(cause)?;
                (first, 2)
            } else {
                (self.operand(exc)?, 1)
            }
        } else {
            (0, 0)
        };
        self.emit(node.start(), Instruction::abc(Op::Raise, first, mode, 0))?;
        self.body.next_register = mark;
        self.body.state = None;
        Ok(())
    }

    fn handler(&mut self, pos: TextSize, region: Region) -> Lowered {
        if region.ranges.is_empty() {
            return Ok(());
        }
        let target = self
            .operand_value(self.body.instructions.len(), pos)?
            .unsigned_abs();
        for index in region.ranges {
            if let Some(range) = self.body.handlers.get_mut(index) {
                range.target = target;
            }
        }
        // Failure may precede any assignment or follow any deletion.
        let locals = self.module.scopes.get(self.body.scope).locals.len();
        self.body.state = Some(Locals::first(0, locals));
        Ok(())
    }

    fn pop_action(&mut self, pos: TextSize) -> Result<Action, CompileError> {
        self.body
            .actions
            .pop()
            .ok_or_else(|| self.module.source.syntax(pos, "missing cleanup block"))
    }

    pub(super) fn reraise(&mut self, pos: TextSize) -> Lowered {
        self.emit(pos, Instruction::abc(Op::Reraise, 0, 0, 0))?;
        self.body.state = None;
        Ok(())
    }

    pub(super) fn begin_cleanup(&mut self, pos: TextSize) -> Lowered {
        let reason = self.push_register(pos)?;
        let result = self.push_register(pos)?;
        let region = self.body.region(result);
        let cleanup = Cleanup {
            entry: Label::default(),
            reason,
            result,
            paths: Vec::new(),
        };
        self.body.actions.push(Action::Finally(region, cleanup));
        Ok(())
    }

    /// Stop protecting the body before emitting any cleanup code. Normal
    /// exits jump to the shared entry. The exception handler starts here.
    pub(super) fn take_cleanup(&mut self, pos: TextSize) -> Result<Cleanup, CompileError> {
        let Action::Finally(region, mut cleanup) = self.pop_action(pos)? else {
            return Err(self.module.source.syntax(pos, "missing cleanup block"));
        };
        self.enter_cleanup(pos, &mut cleanup, Reason::Normal)?;
        self.handler(pos, region)?;
        Ok(cleanup)
    }

    pub(super) fn try_statement(&mut self, node: &StmtTry) -> Lowered {
        let pos = node.start();
        let mark = self.body.next_register;
        self.check_block_depth(node)?;
        if !node.finalbody.is_empty() {
            self.begin_cleanup(pos)?;
        }
        if node.handlers.is_empty() {
            self.statements(&node.body)?;
        } else {
            self.try_except(node)?;
        }
        if !node.finalbody.is_empty() {
            let mut cleanup = self.take_cleanup(pos)?;
            self.enter_cleanup(pos, &mut cleanup, Reason::Exception)?;
            self.bind(pos, &mut cleanup.entry)?;
            self.body.actions.push(Action::Slot(None));
            self.statements(&node.finalbody)?;
            self.pop_action(pos)?;
            self.finish_cleanup(pos, &cleanup)?;
        }
        self.body.next_register = mark;
        Ok(())
    }

    /// Only a comprehension entered directly from a class body changes
    /// the marker. Nested comprehensions leave the outer marker intact.
    pub(super) fn protect_marker(&mut self, marker: u16) {
        self.body
            .actions
            .push(Action::Catch(self.body.region(marker)));
    }

    pub(super) fn restore_marker(&mut self, pos: TextSize) -> Lowered {
        let Action::Catch(region) = self.pop_action(pos)? else {
            return Err(self
                .module
                .source
                .syntax(pos, "missing comprehension block"));
        };
        let mut end = Label::default();
        self.jump(pos, Op::Jump, 0, &mut end)?;
        self.handler(pos, region)?;
        self.mark_comprehension(pos, NONE)?;
        self.reraise(pos)?;
        self.bind(pos, &mut end)
    }

    fn try_except(&mut self, node: &StmtTry) -> Lowered {
        let pos = node.start();
        let mark = self.body.next_register;
        let exc = self.push_register(pos)?;
        self.body.actions.push(Action::Catch(self.body.region(exc)));
        self.statements(&node.body)?;
        let Action::Catch(region) = self.pop_action(pos)? else {
            return Err(self.syntax(node, "missing try block"));
        };
        let mut end = Label::default();
        self.statements(&node.orelse)?;
        self.jump(pos, Op::Jump, 0, &mut end)?;
        self.handler(pos, region)?;
        for (index, ExceptHandler::ExceptHandler(clause)) in node.handlers.iter().enumerate() {
            let at = clause.start();
            let mut next = Label::default();
            // The exception is active while the handler type runs too.
            self.body.actions.push(Action::Slot(None));
            if let Some(test) = &clause.type_ {
                let saved = self.body.next_register;
                let class = self.push(test)?;
                self.emit(
                    test.start(),
                    Instruction::abc(Op::CheckExc, class, exc, class),
                )?;
                self.jump(at, Op::JumpIfFalse, class, &mut next)?;
                self.body.next_register = saved;
            } else if index.saturating_add(1) != node.handlers.len() {
                return Err(self.syntax(clause, "default 'except:' must be last"));
            }
            self.pop_action(at)?;
            let alias = if let Some(name) = &clause.name {
                self.store_name(at, name, exc)?;
                Some((name.to_string(), self.body.region(exc)))
            } else {
                None
            };
            self.body.actions.push(Action::Slot(alias));
            self.statements(&clause.body)?;
            let Action::Slot(alias) = self.pop_action(at)? else {
                return Err(self.syntax(clause, "missing except block"));
            };
            self.pop_slot(at)?;
            if let Some((name, _)) = &alias {
                self.clear_alias(at, name)?;
            }
            self.jump(at, Op::Jump, 0, &mut end)?;
            if let Some((name, region)) = alias {
                self.handler(at, region)?;
                self.clear_alias(at, &name)?;
                self.reraise(at)?;
            }
            self.bind(at, &mut next)?;
        }
        self.reraise(pos)?;
        self.bind(pos, &mut end)?;
        self.body.next_register = mark;
        Ok(())
    }

    pub(super) fn pop_slot(&mut self, pos: TextSize) -> Lowered {
        self.emit(pos, Instruction::abc(Op::PopExc, 0, 0, 0))
    }

    fn clear_alias(&mut self, pos: TextSize, name: &str) -> Lowered {
        let mark = self.body.next_register;
        let none = self.push_register(pos)?;
        self.emit(pos, Instruction::wide(Op::LoadSpecial, none, NONE))?;
        self.store_name(pos, name, none)?;
        self.delete_name(pos, name)?;
        self.body.next_register = mark;
        Ok(())
    }

    /// Emit only actions crossed by this exit. Temporarily remove each
    /// action so its own cleanup is protected by the enclosing block.
    pub(super) fn exit(&mut self, pos: TextSize, exit: Exit) -> Lowered {
        let depth = match exit {
            Exit::Return(_) => 0,
            _ => self.body.loops.last().map_or(0, |inner| inner.action_depth),
        };
        if self.body.actions.len() > depth {
            let mut action = self.pop_action(pos)?;
            match &mut action {
                Action::Finally(_, cleanup) => {
                    let reason = match exit {
                        Exit::Return(reg) => {
                            self.emit(pos, Instruction::abc(Op::Move, cleanup.result, reg, 0))?;
                            Reason::Return
                        }
                        Exit::Break => Reason::Break,
                        Exit::Continue => Reason::Continue,
                    };
                    self.enter_cleanup(pos, cleanup, reason)?;
                }
                Action::Slot(alias) => {
                    self.pop_slot(pos)?;
                    if let Some((name, _)) = alias {
                        self.clear_alias(pos, name)?;
                    }
                    self.exit(pos, exit)?;
                }
                Action::Catch(_) => self.exit(pos, exit)?,
            }
            self.body.actions.push(action);
        } else if let Exit::Return(reg) = exit {
            self.emit(pos, Instruction::abc(Op::Return, reg, 0, 0))?;
            self.body.state = None;
        } else if let Some(mut inner) = self.body.loops.pop() {
            let label = if matches!(exit, Exit::Break) {
                &mut inner.end
            } else {
                &mut inner.next_round
            };
            self.jump(pos, Op::Jump, 0, label)?;
            self.body.loops.push(inner);
        }
        Ok(())
    }

    fn enter_cleanup(&mut self, pos: TextSize, cleanup: &mut Cleanup, path: Reason) -> Lowered {
        if self.body.state.is_none() {
            return Ok(());
        }
        if !cleanup.paths.contains(&path) {
            cleanup.paths.push(path);
        }
        self.emit(
            pos,
            Instruction::wide(Op::LoadInt, cleanup.reason, path.tag()),
        )?;
        if path != Reason::Exception {
            self.emit(pos, Instruction::abc(Op::PushNoExc, 0, 0, 0))?;
            self.jump(pos, Op::Jump, 0, &mut cleanup.entry)?;
        }
        Ok(())
    }

    pub(super) fn finish_cleanup(&mut self, pos: TextSize, cleanup: &Cleanup) -> Lowered {
        let mut end = Label::default();
        let mut paths = cleanup.paths.iter().peekable();
        while let Some(&path) = paths.next() {
            let mut next = Label::default();
            if paths.peek().is_some() {
                let mark = self.body.next_register;
                let test = self.push_register(pos)?;
                self.emit(pos, Instruction::wide(Op::LoadInt, test, path.tag()))?;
                self.emit(pos, Instruction::abc(Op::Eq, test, test, cleanup.reason))?;
                self.jump(pos, Op::JumpIfFalse, test, &mut next)?;
                self.body.next_register = mark;
            }
            if path != Reason::Exception {
                self.pop_slot(pos)?;
            }
            match path {
                Reason::Exception => self.reraise(pos)?,
                Reason::Normal => self.jump(pos, Op::Jump, 0, &mut end)?,
                Reason::Return => self.exit(pos, Exit::Return(cleanup.result))?,
                Reason::Break => self.exit(pos, Exit::Break)?,
                Reason::Continue => self.exit(pos, Exit::Continue)?,
            }
            self.bind(pos, &mut next)?;
        }
        self.bind(pos, &mut end)
    }
}
