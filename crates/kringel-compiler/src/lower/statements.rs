//! Statements, loops and assignment targets.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{Expr, Stmt, StmtAssign, StmtAugAssign, StmtIf, StmtWhile};
use ruff_text_size::{Ranged, TextSize};

use super::expressions::arithmetic;
use super::{Label, Lowered, Lowering};
use crate::CompileError;
use crate::literals::{NONE, is_always_true, literal};

/// The limit of `CPython`.
const MAX_NESTED_LOOPS: usize = 21;
/// How many targets can be before or after one with a star. Both counts share an
/// operand of [`Op::UnpackRest`].
const MAX_TARGETS_BESIDE_STAR: usize = 255;

/// Where `break` and `continue` go.
#[derive(Default)]
pub struct Loop {
    end: Label,
    next_round: Label,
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
            Stmt::FunctionDef(function) => return self.function(function),
            Stmt::ClassDef(class) => return self.class(class),
            Stmt::Return(node) => {
                if !self.is_function() {
                    return Err(self.syntax(node, "'return' outside function"));
                }
                return self.return_value(node.start(), node.value.as_deref());
            }
            Stmt::Break(node) => {
                return self.leave_round(node, "'break' outside loop", |inner| &mut inner.end);
            }
            Stmt::Continue(node) => {
                return self.leave_round(node, "'continue' not properly in loop", |inner| {
                    &mut inner.next_round
                });
            }
            // `scope.rs` has already used these.
            Stmt::Global(_) | Stmt::Nonlocal(_) | Stmt::Pass(_) => return Ok(()),
            Stmt::Delete(_) => "del",
            Stmt::TypeAlias(_) => "a type alias",
            Stmt::AnnAssign(_) => "a type annotation",
            Stmt::For(node) if node.is_async => "async for",
            Stmt::For(_) => "for",
            Stmt::With(node) if node.is_async => "async with",
            Stmt::With(_) => "with",
            Stmt::Match(_) => "match",
            Stmt::Raise(_) => "raise",
            Stmt::Try(_) => "try",
            Stmt::Assert(_) => "assert",
            Stmt::Import(_) | Stmt::ImportFrom(_) => "import",
            Stmt::IpyEscapeCommand(_) => "an IPython command",
        };
        Err(self.unsupported(statement, feature))
    }

    /// Runs an expression without using its value.
    fn discard(&mut self, expression: &Expr) -> Lowered {
        if literal(self.module.source, expression)?.is_some() {
            return Ok(());
        }
        let mark = self.body.next_register;
        self.operand(expression)?;
        self.body.next_register = mark;
        Ok(())
    }

    fn assign(&mut self, assign: &StmtAssign) -> Lowered {
        let [target] = assign.targets.as_slice() else {
            return Err(self.unsupported(assign, "an assignment with several targets"));
        };
        let name = self.target(target)?;
        let mark = self.body.next_register;
        let value = if let Some(local) = self.local(name) {
            self.evaluate(&assign.value, local)?;
            local
        } else {
            self.operand(&assign.value)?
        };
        self.body.next_register = mark;
        self.store_name(target.start(), name, value)
    }

    /// Assigns the value in a register to a target.
    ///
    /// The register must not belong to a local that the target changes before it uses
    /// the value.
    #[expect(dead_code, reason = "Tasks 7 and 8 use this")]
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
        let first = self.register(self.body.next_register, position)?;
        let count = self.register(targets.len(), position)?;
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
        for (item, target) in (first..).zip(targets) {
            let target = match target {
                Expr::Starred(starred) => &starred.value,
                _ => target,
            };
            self.assign_target(target, item)?;
        }
        Ok(())
    }

    fn augmented_assign(&mut self, assign: &StmtAugAssign) -> Lowered {
        let name = self.target(&assign.target)?;
        let Some(op) = arithmetic(assign.op) else {
            let feature = format!("the operator '{}='", assign.op);
            return Err(self.unsupported(assign, &feature));
        };
        let position = assign.start();
        let mark = self.body.next_register;
        // Python reads the target before it runs the right side.
        let old = self.read_name(assign.target.start(), name)?;
        let value = self.operand(&assign.value)?;
        self.body.next_register = mark;
        // `old` is the register of the local, or a temporary copy.
        self.emit(position, Instruction::abc(op, old, old, value))?;
        self.store_name(position, name, old)
    }

    /// Returns the name that an assignment changes.
    fn target<'ast>(&self, target: &'ast Expr) -> Result<&'ast str, CompileError> {
        let Expr::Name(name) = target else {
            return Err(self.unsupported(target, "an assignment to anything but a name"));
        };
        Ok(&name.id)
    }

    fn if_statement(&mut self, branch: &StmtIf) -> Lowered {
        let position = branch.start();
        let mut end = Label::default();
        let mut next = Label::default();
        self.jump_if(&branch.test, false, &mut next)?;
        self.statements(&branch.body)?;
        for clause in &branch.elif_else_clauses {
            self.jump(position, Op::Jump, 0, &mut end)?;
            self.bind(position, &mut next)?;
            next = Label::default();
            if let Some(test) = &clause.test {
                self.jump_if(test, false, &mut next)?;
            }
            self.statements(&clause.body)?;
        }
        self.bind(position, &mut next)?;
        self.bind(position, &mut end)
    }

    fn while_statement(&mut self, repeat: &StmtWhile) -> Lowered {
        let position = repeat.start();
        if self.body.loops.len() >= MAX_NESTED_LOOPS {
            return Err(self.syntax(repeat, "too many statically nested blocks"));
        }
        let mut body = Label::default();
        let mut otherwise = Label::default();
        let mut inner = if is_always_true(&repeat.test) {
            self.bind_loop(repeat.range(), &mut body)?;
            let mut inner = self.loop_body(repeat, body)?;
            self.jump(position, Op::Jump, 0, &mut inner.next_round)?;
            inner
        } else {
            // The test comes before and after the body, so that each round takes
            // only one jump.
            self.jump_if(&repeat.test, false, &mut otherwise)?;
            self.bind_loop(repeat.range(), &mut body)?;
            let mut inner = self.loop_body(repeat, Label::default())?;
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

    /// Compiles the body of a loop and returns the labels that it used.
    fn loop_body(&mut self, repeat: &StmtWhile, next_round: Label) -> Result<Loop, CompileError> {
        self.body.loops.push(Loop {
            end: Label::default(),
            next_round,
        });
        self.statements(&repeat.body)?;
        Ok(self.body.loops.pop().unwrap_or_default())
    }

    /// Jumps to a label of the innermost loop.
    fn leave_round(
        &mut self,
        node: &impl Ranged,
        message: &str,
        label: impl FnOnce(&mut Loop) -> &mut Label,
    ) -> Lowered {
        let Some(mut inner) = self.body.loops.pop() else {
            return Err(self.syntax(node, message));
        };
        self.jump(node.start(), Op::Jump, 0, label(&mut inner))?;
        self.body.loops.push(inner);
        Ok(())
    }

    fn return_value(&mut self, position: TextSize, value: Option<&Expr>) -> Lowered {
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
            self.operand(value)?
        } else {
            let none = self.push_register(position)?;
            self.emit(position, Instruction::wide(Op::LoadSpecial, none, NONE))?;
            none
        };
        self.body.next_register = mark;
        self.emit(position, Instruction::abc(Op::Return, register, 0, 0))?;
        self.body.state = None;
        Ok(())
    }
}
