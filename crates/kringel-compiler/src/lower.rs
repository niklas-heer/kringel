//! Turns the syntax tree into a program.
//!
//! The first registers of a function hold its locals. The registers after them
//! are a stack of temporary values.

use std::collections::{HashMap, HashSet};

use kringel_bytecode::{Constant, Function, Instruction, LineEntry, Op, Program};
use num_bigint::BigUint;
use ruff_python_ast::{
    BoolOp, CmpOp, Expr, ExprBinOp, ExprBoolOp, ExprCall, ExprCompare, ExprIf, ExprNumberLiteral,
    ExprStringLiteral, ExprUnaryOp, Int, Number, Operator, Parameters, Stmt, StmtAssign,
    StmtAugAssign, StmtFunctionDef, StmtIf, StmtWhile, UnaryOp,
};
use ruff_text_size::{Ranged, TextSize};

use crate::scope::{check_assignable, check_module, is_missing_built_in, local_names};
use crate::{CompileError, Source};

/// The limit of `CPython` for decimal numbers.
const MAX_DECIMAL_DIGITS: usize = 4300;
/// The limit of `CPython`.
const MAX_NESTED_LOOPS: usize = 21;

// The operands of `Op::LoadSpecial`.
const NONE: i32 = 0;
const FALSE: i32 = 1;
const TRUE: i32 = 2;

pub fn lower(source: &Source<'_>, body: &[Stmt]) -> Result<Program, CompileError> {
    check_module(source, body)?;
    let mut module = Module {
        source,
        globals: Table::default(),
        stored_globals: HashSet::new(),
        missing_built_ins: Vec::new(),
        strings: HashMap::new(),
        integers: HashMap::new(),
        constants: Vec::new(),
        functions: Vec::new(),
    };
    let start = TextSize::new(0);
    let main = Lowering::new(&mut module, None).finish("<module>", 0, body, start)?;
    module.check_built_ins()?;
    let mut functions = vec![main];
    functions.append(&mut module.functions);
    Ok(Program {
        file_name: source.file_name.to_owned(),
        globals: module.globals.names,
        constants: module.constants,
        functions,
    })
}

type Lowered = Result<(), CompileError>;

/// Names and their indexes.
#[derive(Default)]
struct Table {
    names: Vec<String>,
    indexes: HashMap<String, usize>,
}

impl Table {
    fn index(&mut self, name: &str) -> usize {
        if let Some(&index) = self.indexes.get(name) {
            return index;
        }
        let index = self.names.len();
        self.names.push(name.to_owned());
        self.indexes.insert(name.to_owned(), index);
        index
    }
}

/// What the functions of a program share.
struct Module<'source> {
    source: &'source Source<'source>,
    globals: Table,
    stored_globals: HashSet<String>,
    /// Built-in names that the program reads and Kringel does not have.
    missing_built_ins: Vec<(String, TextSize)>,
    strings: HashMap<String, usize>,
    integers: HashMap<String, usize>,
    constants: Vec<Constant>,
    /// Without the module body, which becomes the first function.
    functions: Vec<Function>,
}

impl Module<'_> {
    fn constant(&mut self, constant: Constant) -> usize {
        let (indexes, text) = match &constant {
            Constant::Str(text) => (&mut self.strings, text),
            Constant::Int(digits) => (&mut self.integers, digits),
        };
        if let Some(&index) = indexes.get(text) {
            return index;
        }
        let index = self.constants.len();
        indexes.insert(text.clone(), index);
        self.constants.push(constant);
        index
    }

    /// Without this check, the program would fail with a misleading `NameError`.
    fn check_built_ins(&self) -> Lowered {
        self.missing_built_ins
            .iter()
            .find(|(name, _)| !self.stored_globals.contains(name))
            .map_or(Ok(()), |(name, position)| {
                Err(self
                    .source
                    .unsupported(*position, &format!("the built-in name '{name}'")))
            })
    }
}

/// A place in the instructions that jumps can go to.
#[derive(Default)]
struct Label {
    position: Option<usize>,
    /// Jumps that wait for the position.
    jumps: Vec<usize>,
    /// The state after these jumps.
    state: State,
}

/// For each local, if it certainly has a value here. `None` means that the
/// program never gets here.
type State = Option<Vec<bool>>;

/// Combines the states of two ways to the same place.
fn join(left: State, right: State) -> State {
    match (left, right) {
        (Some(left), Some(right)) => Some(
            left.into_iter()
                .zip(right)
                .map(|(left, right)| left && right)
                .collect(),
        ),
        (left, right) => left.or(right),
    }
}

/// Where `break` and `continue` go.
#[derive(Default)]
struct Loop {
    end: Label,
    next_round: Label,
}

/// A value that is known when compiling.
enum Literal {
    Special(i32),
    Small(i32),
    Large(Constant),
}

/// Creates the instructions of one function.
struct Lowering<'module, 'source> {
    module: &'module mut Module<'source>,
    /// The registers of the locals. The module body has none.
    locals: Option<HashMap<String, u16>>,
    instructions: Vec<Instruction>,
    lines: Vec<LineEntry>,
    /// The first register that is not in use.
    next_register: usize,
    /// How many registers the function needs.
    registers: usize,
    /// The state after the last instruction.
    state: State,
    /// The innermost loop comes last.
    loops: Vec<Loop>,
}

impl<'module, 'source> Lowering<'module, 'source> {
    fn new(module: &'module mut Module<'source>, locals: Option<HashMap<String, u16>>) -> Self {
        let count = locals.as_ref().map_or(0, HashMap::len);
        Self {
            module,
            locals,
            instructions: Vec::new(),
            lines: Vec::new(),
            next_register: count,
            registers: count,
            state: Some(vec![false; count]),
            loops: Vec::new(),
        }
    }

    /// Compiles the body and returns the function without the names of its locals.
    fn finish(
        mut self,
        name: &str,
        parameters: u16,
        body: &[Stmt],
        start: TextSize,
    ) -> Result<Function, CompileError> {
        if let Some(state) = &mut self.state {
            state
                .iter_mut()
                .take(parameters.into())
                .for_each(|is_set| *is_set = true);
        }
        self.statements(body)?;
        if self.state.is_some() {
            let end = body.last().map_or(start, Ranged::start);
            let none = self.push_register(end)?;
            self.emit(end, Instruction::wide(Op::LoadSpecial, none, NONE))?;
            self.emit(end, Instruction::abc(Op::Return, none, 0, 0))?;
        }
        Ok(Function {
            name: name.to_owned(),
            parameters,
            registers: self.register(self.registers, start)?,
            locals: Vec::new(),
            instructions: self.instructions,
            lines: self.lines,
        })
    }

    fn unsupported(&self, node: &impl Ranged, feature: &str) -> CompileError {
        self.module.source.unsupported(node.start(), feature)
    }

    fn syntax(&self, node: &impl Ranged, message: &str) -> CompileError {
        self.module.source.syntax(node.start(), message)
    }
}

/// Registers, instructions and jumps.
impl Lowering<'_, '_> {
    fn register(&self, register: usize, position: TextSize) -> Result<u16, CompileError> {
        u16::try_from(register).map_err(|_| {
            self.module
                .source
                .unsupported(position, "a function that needs more than 65,535 registers")
        })
    }

    /// Takes the next register.
    fn push_register(&mut self, position: TextSize) -> Result<u16, CompileError> {
        let register = self.register(self.next_register, position)?;
        self.next_register = self.next_register.saturating_add(1);
        self.registers = self.registers.max(self.next_register);
        // The number of registers must fit into 16 bits too.
        self.register(self.registers, position)?;
        Ok(register)
    }

    /// Converts an index or a distance to an operand.
    fn operand_value(
        &self,
        value: impl TryInto<i32>,
        position: TextSize,
    ) -> Result<i32, CompileError> {
        value.try_into().map_err(|_| {
            self.module
                .source
                .unsupported(position, "a program with more than 2,147,483,647 parts")
        })
    }

    /// Adds an instruction, unless the program never gets here.
    ///
    /// The position is where the expression or statement starts. `CPython` reports
    /// that line too.
    fn emit(&mut self, position: TextSize, instruction: Instruction) -> Lowered {
        if self.state.is_none() {
            return Ok(());
        }
        let line = self.module.source.line(position);
        if self.lines.last().is_none_or(|last| last.line != line) {
            let start = self.operand_value(self.instructions.len(), position)?;
            self.lines.push(LineEntry {
                start: start.unsigned_abs(),
                line,
            });
        }
        self.instructions.push(instruction);
        Ok(())
    }

    /// Adds an instruction with an index as its operand.
    fn emit_index(&mut self, position: TextSize, op: Op, register: u16, index: usize) -> Lowered {
        let index = self.operand_value(index, position)?;
        self.emit(position, Instruction::wide(op, register, index))
    }

    /// Adds a jump. The register is only used by conditional jumps.
    fn jump(&mut self, position: TextSize, op: Op, register: u16, label: &mut Label) -> Lowered {
        if self.state.is_none() {
            return Ok(());
        }
        let jump = self.instructions.len();
        self.emit(position, Instruction::wide(op, register, 0))?;
        if let Some(target) = label.position {
            // Locals never lose their value, so the state at the start of a loop
            // also holds for later rounds. `del` will change that.
            self.set_target(position, jump, target)?;
        } else {
            label.jumps.push(jump);
            label.state = join(label.state.take(), self.state.clone());
        }
        if op == Op::Jump {
            self.state = None;
        }
        Ok(())
    }

    /// Puts a label after the last instruction.
    fn bind(&mut self, position: TextSize, label: &mut Label) -> Lowered {
        let target = self.instructions.len();
        label.position = Some(target);
        for jump in std::mem::take(&mut label.jumps) {
            self.set_target(position, jump, target)?;
        }
        self.state = join(self.state.take(), label.state.take());
        Ok(())
    }

    fn set_target(&mut self, position: TextSize, jump: usize, target: usize) -> Lowered {
        let target = self.operand_value(target, position)?;
        let next = self.operand_value(jump.saturating_add(1), position)?;
        // Neither is negative, so the difference fits.
        let distance = target.saturating_sub(next);
        if let Some(instruction) = self.instructions.get_mut(jump) {
            *instruction = Instruction::wide(instruction.op, instruction.a, distance);
        }
        Ok(())
    }
}

/// Statements.
impl Lowering<'_, '_> {
    fn statements(&mut self, body: &[Stmt]) -> Lowered {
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
            Stmt::Return(node) => {
                if self.locals.is_none() {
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
            Stmt::Global(_) | Stmt::Pass(_) => return Ok(()),
            Stmt::ClassDef(_) => "class",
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
            Stmt::Nonlocal(_) => "nonlocal",
            Stmt::IpyEscapeCommand(_) => "an IPython command",
        };
        Err(self.unsupported(statement, feature))
    }

    /// Runs an expression without using its value.
    fn discard(&mut self, expression: &Expr) -> Lowered {
        if self.literal(expression)?.is_some() {
            return Ok(());
        }
        let mark = self.next_register;
        self.operand(expression)?;
        self.next_register = mark;
        Ok(())
    }

    fn assign(&mut self, assign: &StmtAssign) -> Lowered {
        let [target] = assign.targets.as_slice() else {
            return Err(self.unsupported(assign, "an assignment with several targets"));
        };
        let name = self.target(target)?;
        if let Some(local) = self.local(name) {
            self.evaluate(&assign.value, local)?;
            self.set_assigned(local);
            return Ok(());
        }
        let mark = self.next_register;
        let value = self.operand(&assign.value)?;
        self.next_register = mark;
        self.store_global(target.start(), name, value)
    }

    fn augmented_assign(&mut self, assign: &StmtAugAssign) -> Lowered {
        let name = self.target(&assign.target)?;
        let Some(op) = arithmetic(assign.op) else {
            let feature = format!("the operator '{}='", assign.op);
            return Err(self.unsupported(assign, &feature));
        };
        let position = assign.start();
        let mark = self.next_register;
        // Python reads the target before it runs the right side.
        let old = self.read_name(assign.target.start(), name)?;
        let value = self.operand(&assign.value)?;
        self.next_register = mark;
        // `old` is the register of the local, or a temporary copy of the global.
        self.emit(position, Instruction::abc(op, old, old, value))?;
        if self.local(name).is_none() {
            self.store_global(position, name, old)?;
        }
        Ok(())
    }

    /// Returns the name that an assignment changes.
    fn target<'ast>(&self, target: &'ast Expr) -> Result<&'ast str, CompileError> {
        let Expr::Name(name) = target else {
            return Err(self.unsupported(target, "an assignment to anything but a name"));
        };
        check_assignable(self.module.source, &name.id, name)?;
        Ok(&name.id)
    }

    fn set_assigned(&mut self, local: u16) {
        let state = self.state.as_mut();
        if let Some(is_set) = state.and_then(|state| state.get_mut(usize::from(local))) {
            *is_set = true;
        }
    }

    fn store_global(&mut self, position: TextSize, name: &str, value: u16) -> Lowered {
        self.module.stored_globals.insert(name.to_owned());
        let index = self.module.globals.index(name);
        self.emit_index(position, Op::StoreGlobal, value, index)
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
        if self.loops.len() >= MAX_NESTED_LOOPS {
            return Err(self.syntax(repeat, "too many statically nested blocks"));
        }
        let mut body = Label::default();
        let mut otherwise = Label::default();
        let mut inner = if is_always_true(&repeat.test) {
            self.bind(position, &mut body)?;
            let mut inner = self.loop_body(repeat, body)?;
            self.jump(position, Op::Jump, 0, &mut inner.next_round)?;
            inner
        } else {
            // The test comes before and after the body, so that each round takes
            // only one jump.
            self.jump_if(&repeat.test, false, &mut otherwise)?;
            self.bind(position, &mut body)?;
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
        self.loops.push(Loop {
            end: Label::default(),
            next_round,
        });
        self.statements(&repeat.body)?;
        Ok(self.loops.pop().unwrap_or_default())
    }

    /// Jumps to a label of the innermost loop.
    fn leave_round(
        &mut self,
        node: &impl Ranged,
        message: &str,
        label: impl FnOnce(&mut Loop) -> &mut Label,
    ) -> Lowered {
        let Some(mut inner) = self.loops.pop() else {
            return Err(self.syntax(node, message));
        };
        self.jump(node.start(), Op::Jump, 0, label(&mut inner))?;
        self.loops.push(inner);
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
        let mark = self.next_register;
        let register = if let Some(value) = value {
            self.operand(value)?
        } else {
            let none = self.push_register(position)?;
            self.emit(position, Instruction::wide(Op::LoadSpecial, none, NONE))?;
            none
        };
        self.next_register = mark;
        self.emit(position, Instruction::abc(Op::Return, register, 0, 0))?;
        self.state = None;
        Ok(())
    }

    fn function(&mut self, function: &StmtFunctionDef) -> Lowered {
        let source = self.module.source;
        let position = function.start();
        if let Some(decorator) = function.decorator_list.first() {
            return Err(self.unsupported(decorator, "a decorator"));
        }
        if function.is_async {
            return Err(self.unsupported(function, "async def"));
        }
        if self.locals.is_some() {
            return Err(self.unsupported(function, "a function inside a function"));
        }
        if let Some(parameters) = &function.type_params {
            return Err(self.unsupported(&**parameters, "a type parameter"));
        }
        check_assignable(source, &function.name, &function.name)?;
        let names = local_names(source, &function.parameters, &function.body)?;
        self.check_parameters(&function.parameters)?;
        if let Some(annotation) = &function.returns {
            return Err(self.unsupported(&**annotation, "a type annotation"));
        }

        let parameters = self.register(function.parameters.args.len(), position)?;
        let mut locals = HashMap::new();
        for (register, name) in names.iter().enumerate() {
            locals.insert(name.clone(), self.register(register, position)?);
        }
        let mut lowered = Lowering::new(self.module, Some(locals)).finish(
            &function.name,
            parameters,
            &function.body,
            position,
        )?;
        lowered.locals = names;
        self.module.functions.push(lowered);
        // The module body comes before these functions.
        let index = self.module.functions.len();

        let mark = self.next_register;
        let register = self.push_register(position)?;
        self.next_register = mark;
        self.emit_index(position, Op::MakeFunction, register, index)?;
        self.store_global(position, &function.name, register)
    }

    /// Accepts only plain positional parameters.
    fn check_parameters(&self, parameters: &Parameters) -> Lowered {
        for parameter in parameters {
            if let Some(annotation) = parameter.annotation() {
                return Err(self.unsupported(annotation, "a type annotation"));
            }
            if let Some(default) = parameter.default() {
                return Err(self.unsupported(default, "a default value of a parameter"));
            }
        }
        let special = [
            (
                parameters.posonlyargs.first().map(Ranged::start),
                "'/' in parameters",
            ),
            (
                parameters.vararg.as_ref().map(|node| node.start()),
                "'*' in parameters",
            ),
            (
                parameters.kwonlyargs.first().map(Ranged::start),
                "'*' in parameters",
            ),
            (
                parameters.kwarg.as_ref().map(|node| node.start()),
                "'**' in parameters",
            ),
        ];
        for (position, feature) in special {
            if let Some(position) = position {
                return Err(self.module.source.unsupported(position, feature));
            }
        }
        Ok(())
    }
}

/// Expressions.
impl Lowering<'_, '_> {
    /// Returns the register of a local.
    fn local(&self, name: &str) -> Option<u16> {
        self.locals.as_ref()?.get(name).copied()
    }

    /// Returns a register with the value of an expression.
    ///
    /// For a local, this is its own register and not a copy. That is only correct
    /// because no expression can change a local while another operand is
    /// evaluated. `:=` and closures will break this: `x + (x := 1)` must add the
    /// old value.
    fn operand(&mut self, expression: &Expr) -> Result<u16, CompileError> {
        if let Expr::Name(name) = expression {
            return self.read_name(name.start(), &name.id);
        }
        self.push(expression)
    }

    /// Returns the register of a local, or a new one with the value of a global.
    fn read_name(&mut self, position: TextSize, name: &str) -> Result<u16, CompileError> {
        let Some(local) = self.local(name) else {
            let register = self.push_register(position)?;
            self.load_global(position, name, register)?;
            return Ok(register);
        };
        let is_set = self
            .state
            .as_ref()
            .and_then(|state| state.get(usize::from(local)));
        if is_set == Some(&false) {
            self.emit(position, Instruction::abc(Op::CheckLocal, local, 0, 0))?;
            // The program only continues if the local has a value.
            self.set_assigned(local);
        }
        Ok(local)
    }

    fn load_global(&mut self, position: TextSize, name: &str, target: u16) -> Lowered {
        if is_missing_built_in(name) {
            let missing = &mut self.module.missing_built_ins;
            missing.push((name.to_owned(), position));
        }
        let index = self.module.globals.index(name);
        self.emit_index(position, Op::LoadGlobal, target, index)
    }

    /// Writes the value of an expression to the next register and takes it.
    fn push(&mut self, expression: &Expr) -> Result<u16, CompileError> {
        let target = self.register(self.next_register, expression.start())?;
        self.evaluate(expression, target)?;
        self.push_register(expression.start())
    }

    /// Writes the value of an expression to a register.
    ///
    /// The target is a local or the next register. On every path, writing to a
    /// local is the last step, because the expression can still read its old value
    /// before that.
    fn evaluate(&mut self, expression: &Expr, target: u16) -> Lowered {
        let position = expression.start();
        if let Some(literal) = self.literal(expression)? {
            return self.load_literal(position, literal, target);
        }
        // Do not add a `_` arm. A new kind of expression must not be ignored.
        let feature = match expression {
            Expr::Name(name) => return self.copy_name(position, &name.id, target),
            Expr::BinOp(operation) => return self.binary(operation, target),
            Expr::UnaryOp(operation) => return self.unary(operation, target),
            Expr::Compare(comparison) => return self.compare(comparison, target),
            Expr::BoolOp(operation) => return self.and_or(operation, target),
            Expr::If(choice) => return self.choose(choice, target),
            Expr::Call(call) => return self.call(call, target),
            // `literal` has already handled these.
            Expr::StringLiteral(_)
            | Expr::NumberLiteral(_)
            | Expr::BooleanLiteral(_)
            | Expr::NoneLiteral(_) => "this literal",
            Expr::Named(_) => "the operator ':='",
            Expr::Lambda(_) => "lambda",
            Expr::Dict(_) => "a dictionary",
            Expr::Set(_) => "a set",
            Expr::ListComp(_) => "a list comprehension",
            Expr::SetComp(_) => "a set comprehension",
            Expr::DictComp(_) => "a dictionary comprehension",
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

    fn copy_name(&mut self, position: TextSize, name: &str, target: u16) -> Lowered {
        if self.local(name).is_none() {
            return self.load_global(position, name, target);
        }
        let local = self.read_name(position, name)?;
        if local == target {
            return Ok(());
        }
        self.emit(position, Instruction::abc(Op::Move, target, local, 0))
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
        let mark = self.next_register;
        let left = self.operand(left)?;
        let right = self.operand(right)?;
        self.next_register = mark;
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
        let mark = self.next_register;
        let operand = self.operand(&operation.operand)?;
        self.next_register = mark;
        self.emit(operation.start(), Instruction::abc(op, target, operand, 0))
    }

    /// `and` and `or` return the value of the operand that decides.
    fn and_or(&mut self, operation: &ExprBoolOp, target: u16) -> Lowered {
        let position = operation.start();
        let mark = self.next_register;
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
        self.next_register = mark;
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
        let mark = self.next_register;
        let callee = self.push(&call.func)?;
        for argument in &call.arguments.args {
            self.push(argument)?;
        }
        self.next_register = mark;
        let count = self.register(call.arguments.args.len(), position)?;
        self.emit(position, Instruction::abc(Op::Call, target, callee, count))
    }

    /// Jumps if the truth of an expression equals `when`.
    fn jump_if(&mut self, test: &Expr, when: bool, label: &mut Label) -> Lowered {
        match test {
            Expr::UnaryOp(operation) if operation.op == UnaryOp::Not => {
                self.jump_if(&operation.operand, !when, label)
            }
            Expr::BoolOp(operation) => self.jump_if_and_or(operation, when, label),
            _ => {
                let mark = self.next_register;
                let register = self.operand(test)?;
                self.next_register = mark;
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

/// Literals.
impl Lowering<'_, '_> {
    /// Returns the value of a literal, or of `-` before a number.
    fn literal(&self, expression: &Expr) -> Result<Option<Literal>, CompileError> {
        let literal = match expression {
            Expr::NoneLiteral(_) => Literal::Special(NONE),
            Expr::BooleanLiteral(literal) => {
                Literal::Special(if literal.value { TRUE } else { FALSE })
            }
            Expr::NumberLiteral(number) => self.number(number, false)?,
            Expr::StringLiteral(string) => self.string(string)?,
            Expr::UnaryOp(operation) if operation.op == UnaryOp::USub => {
                let Expr::NumberLiteral(number) = &*operation.operand else {
                    return Ok(None);
                };
                self.number(number, true)?
            }
            _ => return Ok(None),
        };
        Ok(Some(literal))
    }

    fn string(&self, string: &ExprStringLiteral) -> Result<Literal, CompileError> {
        for part in &string.value {
            let range = part.start().to_usize()..part.end().to_usize();
            let text = self.module.source.text.get(range).unwrap_or_default();
            // Ruff replaces these with another character.
            if !part.flags.prefix().is_raw() && has_surrogate(text) {
                return Err(self.unsupported(part, "a string with a surrogate"));
            }
        }
        Ok(Literal::Large(Constant::Str(
            string.value.to_str().to_owned(),
        )))
    }

    fn number(
        &self,
        number: &ExprNumberLiteral,
        is_negative: bool,
    ) -> Result<Literal, CompileError> {
        let digits = match &number.value {
            Number::Int(int) => self.digits(number, int)?,
            Number::Float(_) => return Err(self.unsupported(number, "a floating-point number")),
            Number::Complex { .. } => return Err(self.unsupported(number, "a complex number")),
        };
        let digits = if is_negative {
            format!("-{digits}")
        } else {
            digits
        };
        Ok(digits
            .parse()
            .map_or_else(|_| Literal::Large(Constant::Int(digits)), Literal::Small))
    }

    /// Returns the decimal digits of an integer.
    fn digits(&self, node: &impl Ranged, int: &Int) -> Result<String, CompileError> {
        // For numbers above 64 bits, this is the text from the source.
        let text = int.to_string().replace('_', "").to_ascii_lowercase();
        let radix = match text.get(..2) {
            Some("0x") => 16,
            Some("0o") => 8,
            Some("0b") => 2,
            _ => {
                if text.len() > MAX_DECIMAL_DIGITS {
                    let message = format!(
                        "Exceeds the limit ({MAX_DECIMAL_DIGITS} digits) for integer string \
                         conversion: value has {} digits; use sys.set_int_max_str_digits() to \
                         increase the limit - Consider hexadecimal for huge integer literals to \
                         avoid decimal conversion limits.",
                        text.len()
                    );
                    return Err(self.syntax(node, &message));
                }
                return Ok(text);
            }
        };
        text.get(2..)
            .and_then(|digits| BigUint::parse_bytes(digits.as_bytes(), radix))
            .map(|number| number.to_string())
            .ok_or_else(|| self.syntax(node, "invalid number"))
    }
}

/// Recognizes the test of an endless loop, which needs no instructions.
///
/// This is the only constant condition that the compiler evaluates.
fn is_always_true(test: &Expr) -> bool {
    match test {
        Expr::BooleanLiteral(literal) => literal.value,
        Expr::NumberLiteral(number) => {
            matches!(&number.value, Number::Int(int) if int.as_u64() == Some(1))
        }
        _ => false,
    }
}

/// Looks for an escape sequence between U+D800 and U+DFFF.
fn has_surrogate(text: &str) -> bool {
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            continue;
        }
        let length = match characters.next() {
            Some('u') => 4,
            Some('U') => 8,
            _ => continue,
        };
        let digits: String = characters.clone().take(length).collect();
        if u32::from_str_radix(&digits, 16).is_ok_and(|code| (0xD800..=0xDFFF).contains(&code)) {
            return true;
        }
    }
    false
}

/// Returns nothing for operators that Kringel does not have yet.
const fn arithmetic(operator: Operator) -> Option<Op> {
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
