//! Operators, calls and conditions.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{
    BoolOp, CmpOp, Expr, ExprBinOp, ExprBoolOp, ExprCall, ExprCompare, ExprIf, ExprUnaryOp,
    Operator, UnaryOp,
};
use ruff_text_size::{Ranged, TextRange, TextSize};

use super::{Label, Lowered, Lowering};
use crate::CompileError;
use crate::literals::{Literal, literal};

impl Lowering<'_> {
    /// Returns a register with the value of an expression.
    ///
    /// For a local, this is its own register and not a copy. If another expression
    /// runs before the value is used, call [`Lowering::operand_before`] instead.
    pub fn operand(&mut self, expression: &Expr) -> Result<u16, CompileError> {
        if let Expr::Name(name) = expression {
            return self.read_name(name.start(), &name.id);
        }
        self.push(expression)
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
        let name = expression.as_name_expr()?;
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
            // `literal` has already handled these.
            Expr::StringLiteral(_)
            | Expr::NumberLiteral(_)
            | Expr::BooleanLiteral(_)
            | Expr::NoneLiteral(_) => "this literal",
            Expr::Named(_) => "the operator ':='",
            Expr::Dict(_) => "a dictionary",
            Expr::Set(_) => "a set",
            Expr::Generator(_) => "a generator expression",
            Expr::Await(_) => "await",
            Expr::Yield(_) => "yield",
            Expr::YieldFrom(_) => "yield from",
            Expr::FString(_) => "an f-string",
            Expr::TString(_) => "a t-string",
            Expr::BytesLiteral(_) => "a bytes literal",
            Expr::EllipsisLiteral(_) => "'...'",
            Expr::Attribute(_) => "an attribute",
            Expr::Subscript(_) => "an index in square brackets",
            Expr::Slice(_) => "a slice",
            Expr::Starred(_) => "'*' before an expression",
            Expr::List(_) => "a list",
            Expr::Tuple(_) => "a tuple",
            Expr::IpyEscapeCommand(_) => "an IPython command",
        };
        Err(self.unsupported(expression, feature))
    }

    fn load_literal(&mut self, position: TextSize, literal: Literal, target: u16) -> Lowered {
        match literal {
            Literal::Special(value) => {
                self.emit(position, Instruction::wide(Op::LoadSpecial, target, value))
            }
            Literal::Small(value) => {
                self.emit(position, Instruction::wide(Op::LoadInt, target, value))
            }
            Literal::Large(constant) => {
                let index = self.module.constant(constant);
                self.emit_index(position, Op::LoadConst, target, index)
            }
        }
    }

    fn binary(&mut self, operation: &ExprBinOp, target: u16) -> Lowered {
        let Some(op) = arithmetic(operation.op) else {
            let feature = format!("the operator '{}'", operation.op);
            return Err(self.unsupported(operation, &feature));
        };
        self.operator(operation, op, &operation.left, &operation.right, target)
    }

    fn compare(&mut self, comparison: &ExprCompare, target: u16) -> Lowered {
        let ([op], [left, right]) = (&*comparison.ops, &*comparison.operands) else {
            return Err(self.unsupported(comparison, "a comparison with several operators"));
        };
        let op = match op {
            CmpOp::Eq => Op::Eq,
            CmpOp::NotEq => Op::Ne,
            CmpOp::Lt => Op::Lt,
            CmpOp::LtE => Op::Le,
            CmpOp::Gt => Op::Gt,
            CmpOp::GtE => Op::Ge,
            CmpOp::Is | CmpOp::IsNot | CmpOp::In | CmpOp::NotIn => {
                let feature = format!("the operator '{op}'");
                return Err(self.unsupported(comparison, &feature));
            }
        };
        self.operator(comparison, op, left, right, target)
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
            UnaryOp::UAdd | UnaryOp::Invert => {
                let feature = format!("the operator '{}' before a value", operation.op);
                return Err(self.unsupported(operation, &feature));
            }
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
        if result == target {
            return Ok(());
        }
        self.push_register(position)?;
        self.body.next_register = mark;
        self.emit(position, Instruction::abc(Op::Move, target, result, 0))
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
        if let Some(keyword) = call.arguments.keywords.first() {
            let feature = if keyword.arg.is_some() {
                "a keyword argument"
            } else {
                "'**' before an argument"
            };
            return Err(self.unsupported(keyword, feature));
        }
        let position = call.start();
        let mark = self.body.next_register;
        let callee = self.push(&call.func)?;
        for argument in &call.arguments.args {
            self.push(argument)?;
        }
        self.body.next_register = mark;
        let count = self.register(call.arguments.args.len(), position)?;
        self.emit(position, Instruction::abc(Op::Call, target, callee, count))
    }

    /// Jumps if the truth of an expression equals `when`.
    pub fn jump_if(&mut self, test: &Expr, when: bool, label: &mut Label) -> Lowered {
        match test {
            Expr::UnaryOp(operation) if operation.op == UnaryOp::Not => {
                self.jump_if(&operation.operand, !when, label)
            }
            Expr::BoolOp(operation) => self.jump_if_and_or(operation, when, label),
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

/// Returns nothing for operators that Kringel does not have yet.
pub const fn arithmetic(operator: Operator) -> Option<Op> {
    match operator {
        Operator::Add => Some(Op::Add),
        Operator::Sub => Some(Op::Sub),
        Operator::Mult => Some(Op::Mul),
        Operator::FloorDiv => Some(Op::FloorDiv),
        Operator::Mod => Some(Op::Mod),
        Operator::Pow => Some(Op::Pow),
        Operator::MatMult
        | Operator::Div
        | Operator::LShift
        | Operator::RShift
        | Operator::BitOr
        | Operator::BitXor
        | Operator::BitAnd => None,
    }
}
