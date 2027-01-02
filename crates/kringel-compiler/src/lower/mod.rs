//! Turns the syntax tree into a program.
//!
//! The first registers of a function hold its locals. Cells of variables from other
//! functions follow. The registers after them are a stack of temporary values.

mod classes;
mod comprehensions;
mod exceptions;
mod expressions;
mod f_strings;
mod functions;
mod generators;
mod imports;
mod patterns;
mod statements;
#[cfg(test)]
mod tests;
mod with;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use kringel_bytecode::{
    Constant, Function, Instruction, LineEntry, Op, Program, is_missing_built_in,
};
use ruff_python_ast::visitor::{Visitor, walk_expr};
use ruff_python_ast::{Expr, ExprContext, Mod, Stmt, StmtExpr};
use ruff_text_size::{Ranged, TextRange, TextSize};

use crate::literals::{Literal, NONE, TRUE, special_constant};
use crate::scope::{Place, Preparation, ScopeId, ScopeKind, Scopes, too_many_registers};
use crate::{CompileError, CompileErrorKind, Source};
use statements::Loop;

pub fn lower(source: &Source<'_>, syntax: Mod, dynamic: bool) -> Result<Program, CompileError> {
    // Scope analysis and assignment tracking both walk a suite. Give them the
    // original expression at its original offsets, then return it instead of
    // discarding it as an expression statement.
    let statement;
    let (body, result) = match syntax {
        Mod::Module(ref module) => (module.body.as_slice(), None),
        Mod::Expression(expression) => {
            statement = Stmt::Expr(StmtExpr {
                node_index: expression.node_index,
                range: expression.range,
                value: expression.body,
            });
            (std::slice::from_ref(&statement), statement.as_expr_stmt())
        }
    };
    let scopes = Scopes::new(source, body)?;
    let mut lowering = Lowering::new(source, &scopes, body);
    lowering.dynamic = dynamic;
    if let Some(node) = result {
        lowering.return_value(node.value.start(), Some(&node.value))?;
    } else {
        lowering.create_annotations(TextSize::new(0), body)?;
        if let Some(doc) = functions::doc_string(body) {
            if dynamic {
                lowering.store_text(doc.start(), "__doc__", doc.value.to_str())?;
            } else {
                lowering.body.doc = Some(doc.value.to_str().to_owned());
            }
        }
        lowering.statements(body)?;
    }
    let end = body.last().map_or(TextSize::new(0), Ranged::start);
    let main = lowering.finish_scope(end)?;
    let mut module = lowering.module;
    // A caller can supply any name through the two mappings.
    if !dynamic {
        module.check_built_ins()?;
    }
    let mut functions = vec![main];
    functions.append(&mut module.functions);
    Ok(Program {
        file_name: source.file_name.to_owned(),
        globals: module.globals.names,
        names: module.names.names,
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

/// Every place in a file where a statement or `:=` assigns a name, in order.
///
/// An operand can stay in the register of a local only if nothing assigns that local
/// before the operand is used.
#[derive(Default)]
struct Assignments<'ast>(Vec<(TextSize, &'ast str)>);

impl<'ast> Assignments<'ast> {
    fn new(body: &'ast [Stmt]) -> Self {
        let mut assignments = Self::default();
        assignments.visit_body(body);
        assignments.0.sort_unstable();
        assignments
    }

    /// Returns the names that something in the range assigns, as they are in the source.
    fn within(&self, range: TextRange) -> impl Iterator<Item = &'ast str> {
        let first = self
            .0
            .partition_point(|&(position, _)| position < range.start());
        let later = self.0.iter().skip(first);
        later
            .take_while(move |(position, _)| *position < range.end())
            .map(|&(_, name)| name)
    }
}

impl<'ast> Visitor<'ast> for Assignments<'ast> {
    fn visit_expr(&mut self, expression: &'ast Expr) {
        if let Expr::Name(name) = expression
            && name.ctx == ExprContext::Store
        {
            self.0.push((name.start(), &name.id));
        }
        walk_expr(self, expression);
    }
}

/// What the functions of a program share.
struct Module<'source> {
    source: &'source Source<'source>,
    scopes: &'source Scopes<'source>,
    assignments: Assignments<'source>,
    globals: Table,
    /// The names of attributes and of variables in class bodies.
    names: Table,
    stored_globals: HashSet<String>,
    /// The names that each class body stores in its namespace.
    stored_in_classes: HashSet<(ScopeId, String)>,
    missing_built_ins: Vec<MissingBuiltIn>,
    constant_indexes: HashMap<Constant, usize>,
    constants: Vec<Constant>,
    /// Without the module body, which becomes the first function.
    functions: Vec<Function>,
}

/// A built-in name that the program reads and Kringel does not have.
struct MissingBuiltIn {
    name: String,
    position: TextSize,
    /// The class body that looks for the name in its namespace first.
    class: Option<ScopeId>,
}

impl Module<'_> {
    fn constant(&mut self, constant: Constant) -> usize {
        if let Some(&index) = self.constant_indexes.get(&constant) {
            return index;
        }
        let index = self.constants.len();
        self.constant_indexes.insert(constant.clone(), index);
        self.constants.push(constant);
        index
    }

    /// Adds a value that is part of a constant tuple, or that has no instruction of
    /// its own.
    fn literal(&mut self, literal: Literal) -> Result<usize, TooManyConstants> {
        let constant = match literal {
            Literal::Special(value) => special_constant(value),
            Literal::Small(value) => {
                let sign = if value < 0 { "-" } else { "" };
                Constant::Int(format!("{sign}{:x}", value.unsigned_abs()))
            }
            Literal::Large(constant) => constant,
            Literal::Tuple(entries) => {
                let mut indexes = Vec::with_capacity(entries.len());
                for entry in entries {
                    let index = self.literal(entry)?;
                    indexes.push(u32::try_from(index).map_err(|_| TooManyConstants)?);
                }
                Constant::Tuple(indexes)
            }
        };
        Ok(self.constant(constant))
    }

    /// Without this check, the program would fail with a misleading `NameError`.
    fn check_built_ins(&self) -> Lowered {
        let is_missing = |missing: &&MissingBuiltIn| {
            let is_in_class = missing.class.is_some_and(|class| {
                let name = (class, missing.name.clone());
                self.stored_in_classes.contains(&name)
            });
            !is_in_class && !self.stored_globals.contains(&missing.name)
        };
        let missing = self.missing_built_ins.iter().find(is_missing);
        missing.map_or(Ok(()), |missing| {
            let feature = format!("the built-in name '{}'", missing.name);
            Err(self.source.unsupported(missing.position, &feature))
        })
    }
}

/// The index of a constant does not fit into 32 bits.
struct TooManyConstants;

/// A place in the instructions that jumps can go to.
#[derive(Default)]
struct Label {
    position: Option<usize>,
    /// Jumps that wait for the position.
    jumps: Vec<usize>,
    /// The state after these jumps.
    state: State,
}

/// The locals that certainly have a value here. `None` means that the program never
/// gets here.
type State = Option<Locals>;

/// A set of locals, with one bit for each.
///
/// Every conditional jump copies or combines such sets, so a function with many locals
/// needs small ones.
#[derive(Clone)]
struct Locals(Vec<u64>);

impl Locals {
    /// Creates a set with the first locals of a function.
    fn first(count: usize, locals: usize) -> Self {
        let mut set = Self(vec![0; locals.div_ceil(64)]);
        for local in 0..count {
            if let Ok(local) = u16::try_from(local) {
                set.set(local, true);
            }
        }
        set
    }

    fn contains(&self, local: u16) -> bool {
        let (word, bit) = Self::place(local);
        self.0.get(word).is_some_and(|word| word & bit != 0)
    }

    fn set(&mut self, local: u16, is_in_set: bool) {
        let (word, bit) = Self::place(local);
        if let Some(word) = self.0.get_mut(word) {
            *word = if is_in_set { *word | bit } else { *word & !bit };
        }
    }

    /// Removes the locals that are not in the other set.
    fn keep_common(&mut self, other: &Self) {
        for (word, other) in self.0.iter_mut().zip(&other.0) {
            *word &= other;
        }
    }

    fn place(local: u16) -> (usize, u64) {
        let bit = 1_u64.rotate_left(u32::from(local % 64));
        (usize::from(local / 64), bit)
    }
}

/// Combines a state with the one of another way to the same place.
fn join(state: &mut State, other: State) {
    match (state, other) {
        (Some(state), Some(other)) => state.keep_common(&other),
        (state @ None, other) => *state = other,
        (_, None) => {}
    }
}

/// The function, class body or module whose instructions are being created.
#[derive(Default)]
struct Body {
    /// The scope for names. In a comprehension, this is not the one of the function.
    scope: ScopeId,
    /// Comprehension targets acquire their instruction ranges as we emit the loops.
    locals: Vec<String>,
    qualified_name: String,
    /// The one who compiles a function or class sets this.
    doc: Option<String>,
    /// For each attribute instruction, the index of its name.
    sites: Vec<u32>,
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
    actions: Vec<exceptions::Action>,
    handlers: Vec<kringel_bytecode::ExceptionHandler>,
    /// If [`Lowering::create_annotations`] has made sure that `__annotations__` exists.
    has_annotations: bool,
}

/// Creates the instructions of a program.
struct Lowering<'source> {
    dynamic: bool,
    module: Module<'source>,
    body: Body,
    /// The functions around the current one. The innermost comes last.
    outer: Vec<Body>,
}

impl<'source> Lowering<'source> {
    /// Starts with the module body.
    fn new(
        source: &'source Source<'source>,
        scopes: &'source Scopes<'source>,
        body: &'source [Stmt],
    ) -> Self {
        let name = scopes.get(ScopeId::MODULE).name;
        Self {
            dynamic: false,
            module: Module {
                source,
                scopes,
                assignments: Assignments::new(body),
                globals: Table::default(),
                names: Table::default(),
                stored_globals: HashSet::new(),
                stored_in_classes: HashSet::new(),
                missing_built_ins: Vec::new(),
                constant_indexes: HashMap::new(),
                constants: Vec::new(),
                functions: Vec::new(),
            },
            body: Body::new(scopes, ScopeId::MODULE, name.to_owned()),
            outer: Vec::new(),
        }
    }

    fn unsupported(&self, node: &impl Ranged, feature: &str) -> CompileError {
        self.module.source.unsupported(node.start(), feature)
    }

    fn syntax(&self, node: &impl Ranged, message: &str) -> CompileError {
        self.module.source.syntax_range(node.range(), message)
    }
}

impl Body {
    fn new(scopes: &Scopes<'_>, scope: ScopeId, qualified_name: String) -> Self {
        let names = scopes.get(scope);
        let state = Locals::first(names.signature.count(), names.locals.len());
        let registers = names.locals.len().saturating_add(names.free.len());
        Self {
            scope,
            locals: to_strings(&names.locals),
            qualified_name,
            next_register: registers,
            registers,
            state: Some(state),
            ..Self::default()
        }
    }

    fn set_assigned(&mut self, local: u16, is_assigned: bool) {
        if let Some(state) = &mut self.state {
            state.set(local, is_assigned);
        }
    }
}

/// Scopes.
impl<'source> Lowering<'source> {
    /// Returns the scope that a function, class, `lambda` or comprehension creates.
    fn scope_of(&self, node: &impl Ranged) -> Result<ScopeId, CompileError> {
        let Module { source, scopes, .. } = &self.module;
        scopes.of(node).ok_or_else(|| {
            let message = "the compiler does not know this scope; this is a bug in Kringel";
            source.error(node.start(), CompileErrorKind::Unsupported, message)
        })
    }

    /// Starts to create the instructions of a function, `lambda`, generator expression
    /// or class body, until [`Lowering::leave_scope`].
    ///
    /// The registers of the parameters come first. Captured variables get their cells
    /// here.
    fn enter_scope(&mut self, position: TextSize, scope: ScopeId) -> Lowered {
        let name = self.qualified_name(scope);
        let body = Body::new(self.module.scopes, scope, name);
        self.outer.push(std::mem::replace(&mut self.body, body));
        self.prepare(position, scope)?;
        let info = self.module.scopes.get(scope);
        if (info.generator || info.coroutine) && self.body.instructions.is_empty() {
            // A throw before first resume needs the definition line. Initial
            // MakeCell instructions already carry it and must stay first for super().
            self.emit(position, Instruction::wide(Op::Jump, 0, 0))?;
        }
        Ok(())
    }

    /// Ends the function and returns its index for [`Op::MakeFunction`].
    ///
    /// The function returns `None` if it gets to its end. The position is used for
    /// that.
    fn leave_scope(&mut self, position: TextSize) -> Result<usize, CompileError> {
        let function = self.finish_scope(position)?;
        self.module.functions.push(function);
        // The module body comes before these functions.
        Ok(self.module.functions.len())
    }

    fn finish_scope(&mut self, position: TextSize) -> Result<Function, CompileError> {
        // A raise or reraise terminates its path, but the file format requires
        // a final return or jump even when no path can reach it.
        if self.body.state.is_none()
            && !self
                .body
                .instructions
                .last()
                .is_some_and(|ins| matches!(ins.op, Op::Return | Op::Jump))
        {
            self.body.state = Some(Locals(Vec::new()));
        }
        if self.body.state.is_some() {
            let none = self.push_register(position)?;
            self.emit(position, Instruction::wide(Op::LoadSpecial, none, NONE))?;
            self.emit(position, Instruction::abc(Op::Return, none, 0, 0))?;
        }
        let outer = self.outer.pop().unwrap_or_default();
        let body = std::mem::replace(&mut self.body, outer);
        let scope = self.module.scopes.get(body.scope);
        let signature = scope.signature;
        Ok(Function {
            name: scope.name.to_owned(),
            qualified_name: body.qualified_name,
            doc: body.doc,
            kind: if scope.coroutine {
                kringel_bytecode::FunctionKind::Coroutine
            } else if scope.generator {
                kringel_bytecode::FunctionKind::Generator
            } else {
                kringel_bytecode::FunctionKind::Plain
            },
            handlers: body.handlers,
            positional_only: self.register(signature.positional_only, position)?,
            positional: self.register(signature.positional, position)?,
            keyword_only: self.register(signature.keyword_only, position)?,
            has_rest: signature.has_rest,
            has_keywords: signature.has_keywords,
            registers: self.register(body.registers, position)?,
            locals: body.locals,
            first_free: self.register(scope.locals.len(), position)?,
            free: to_strings(&scope.free),
            sites: body.sites,
            instructions: body.instructions,
            lines: body.lines,
        })
    }

    /// Changes to the names of a comprehension, until
    /// [`Lowering::leave_comprehension`].
    ///
    /// Call this after the first iterable, which belongs to the scope outside.
    fn enter_comprehension(&mut self, position: TextSize, scope: ScopeId) -> Lowered {
        self.mark_comprehension(position, TRUE)?;
        self.body.scope = scope;
        self.prepare(position, scope)
    }

    fn leave_comprehension(&mut self, position: TextSize) -> Lowered {
        self.body.scope = self.module.scopes.get(self.body.scope).parent;
        self.mark_comprehension(position, NONE)
    }

    /// Tells `vars()` and `dir()` whether a comprehension of this class body runs. In other
    /// scopes, also inside a comprehension, there is nothing to do.
    fn mark_comprehension(&mut self, position: TextSize, value: i32) -> Lowered {
        let Some(marker) = self.module.scopes.get(self.body.scope).marker else {
            return Ok(());
        };
        self.emit(position, Instruction::wide(Op::LoadSpecial, marker, value))
    }

    /// Prepares the registers of the variables that need it.
    fn prepare(&mut self, position: TextSize, scope: ScopeId) -> Lowered {
        for preparation in &self.module.scopes.get(scope).preparations {
            match *preparation {
                Preparation::NewCell(register) => {
                    self.emit(position, Instruction::abc(Op::MakeCell, register, 0, 0))?;
                }
                Preparation::WrapParameter(register) => {
                    self.emit(position, Instruction::abc(Op::MakeCell, register, 1, 0))?;
                }
                Preparation::Unset(register) => {
                    // `DeleteLocal` needs a value.
                    self.emit(position, Instruction::wide(Op::LoadSpecial, register, NONE))?;
                    self.emit(position, Instruction::abc(Op::DeleteLocal, register, 0, 0))?;
                    self.body.set_assigned(register, false);
                }
            }
        }
        Ok(())
    }

    /// Returns the registers with the cells for [`Op::SetClosure`], in the order of the
    /// free names of a function inside this one. Copy them to neighbouring registers.
    fn closure(&self, scope: ScopeId) -> &'source [u16] {
        let scopes = self.module.scopes;
        &scopes.get(scope).closure
    }

    /// Returns the `__qualname__` of a function or class inside this one.
    fn qualified_name(&self, scope: ScopeId) -> String {
        let scopes = self.module.scopes;
        let Body {
            scope: outer,
            qualified_name,
            ..
        } = &self.body;
        let name = scopes.get(scope).name;
        match scopes.get(scopes.get(*outer).function).kind {
            ScopeKind::Module => name.to_owned(),
            _ if scopes.is_declared_global(*outer, name) => name.to_owned(),
            ScopeKind::Class => format!("{qualified_name}.{name}"),
            _ => format!("{qualified_name}.<locals>.{name}"),
        }
    }

    fn is_coroutine(&self) -> bool {
        self.module.scopes.get(self.body.scope).coroutine
    }

    /// Returns true for the body of a function, but not of a class.
    fn is_function(&self) -> bool {
        self.module.scopes.get(self.body.scope).kind == ScopeKind::Function
    }
}

fn to_strings<'names>(names: impl IntoIterator<Item = &'names Cow<'names, str>>) -> Vec<String> {
    names
        .into_iter()
        .map(|name| name.clone().into_owned())
        .collect()
}

/// Registers, instructions and jumps.
impl Lowering<'_> {
    fn register(&self, register: usize, position: TextSize) -> Result<u16, CompileError> {
        u16::try_from(register).map_err(|_| too_many_registers(self.module.source, position))
    }

    /// Takes the next register.
    fn push_register(&mut self, position: TextSize) -> Result<u16, CompileError> {
        let register = self.register(self.body.next_register, position)?;
        self.body.next_register = self.body.next_register.saturating_add(1);
        self.body.registers = self.body.registers.max(self.body.next_register);
        // The number of registers must fit into 16 bits too.
        self.register(self.body.registers, position)?;
        Ok(register)
    }

    /// Adds a constant and returns its index.
    fn constant(&mut self, position: TextSize, literal: Literal) -> Result<usize, CompileError> {
        self.module.literal(literal).map_err(|TooManyConstants| {
            let feature = "a program with more than 4,294,967,295 constants";
            self.module.source.unsupported(position, feature)
        })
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
        if self.body.state.is_none() {
            return Ok(());
        }
        let line = self.module.source.line(position);
        if self.body.lines.last().is_none_or(|last| last.line != line) {
            let start = self.operand_value(self.body.instructions.len(), position)?;
            self.body.lines.push(LineEntry {
                start: start.unsigned_abs(),
                line,
            });
        }
        if !self.body.actions.is_empty() {
            let index = self.operand_value(self.body.instructions.len(), position)?;
            self.body.protect(index.unsigned_abs());
        }
        self.body.instructions.push(instruction);
        Ok(())
    }

    /// Adds an instruction with an index as its operand.
    fn emit_index(&mut self, position: TextSize, op: Op, register: u16, index: usize) -> Lowered {
        let index = self.operand_value(index, position)?;
        self.emit(position, Instruction::wide(op, register, index))
    }

    /// Adds a jump. The register is only used by conditional jumps.
    fn jump(&mut self, position: TextSize, op: Op, register: u16, label: &mut Label) -> Lowered {
        if self.body.state.is_none() {
            return Ok(());
        }
        let jump = self.body.instructions.len();
        self.emit(position, Instruction::wide(op, register, 0))?;
        if let Some(target) = label.position {
            // `bind_loop` has made sure that the state there holds for later rounds.
            self.set_target(position, jump, target)?;
        } else {
            label.jumps.push(jump);
            match (&mut label.state, &self.body.state) {
                // This is the usual case, and it needs no copy.
                (Some(state), Some(other)) => state.keep_common(other),
                (state, _) if op == Op::Jump => *state = self.body.state.take(),
                (state, other) => state.clone_from(other),
            }
        }
        if op == Op::Jump {
            self.body.state = None;
        }
        Ok(())
    }

    /// Puts a label after the last instruction.
    fn bind(&mut self, position: TextSize, label: &mut Label) -> Lowered {
        let target = self.body.instructions.len();
        label.position = Some(target);
        for jump in std::mem::take(&mut label.jumps) {
            self.set_target(position, jump, target)?;
        }
        join(&mut self.body.state, label.state.take());
        Ok(())
    }

    /// Puts the label for the start of a loop after the last instruction. The range is
    /// the whole loop.
    fn bind_loop(&mut self, loop_range: TextRange, label: &mut Label) -> Lowered {
        // A `del` in the loop can already have run in an earlier round. The only other
        // thing that unsets a local is the start of a comprehension, and it does so
        // before anything can read the variable.
        let scopes = self.module.scopes;
        let deletions = &scopes.get(self.body.scope).deletions;
        let first = deletions.partition_point(|(position, _)| *position < loop_range.start());
        let in_loop = deletions.iter().skip(first);
        for (_, name) in in_loop.take_while(|(position, _)| *position < loop_range.end()) {
            if let Place::Local(local) = self.place(name) {
                self.body.set_assigned(local, false);
            }
        }
        self.bind(loop_range.start(), label)
    }

    /// Writes the next item to a register, or jumps to `done` if there is none. Then the
    /// register keeps its value, so it can be the one of a local.
    ///
    /// Bind the start of the loop before this, and assign the item after it.
    pub fn for_iter(
        &mut self,
        position: TextSize,
        iterator: u16,
        target: u16,
        done: &mut Label,
    ) -> Lowered {
        self.emit(position, Instruction::abc(Op::ForIter, target, iterator, 0))?;
        // `ForIter` skips this jump if there is an item. So the program continues.
        let state = self.body.state.clone();
        self.jump(position, Op::Jump, 0, done)?;
        self.body.state = state;
        Ok(())
    }

    fn set_target(&mut self, position: TextSize, jump: usize, target: usize) -> Lowered {
        let target = self.operand_value(target, position)?;
        let next = self.operand_value(jump.saturating_add(1), position)?;
        // Neither is negative, so the difference fits.
        let distance = target.saturating_sub(next);
        if let Some(instruction) = self.body.instructions.get_mut(jump) {
            *instruction = Instruction::wide(instruction.op, instruction.a, distance);
        }
        Ok(())
    }
}

/// Names.
///
/// All of these take names as they are in the source and mangle them.
impl Lowering<'_> {
    fn place(&self, name: &str) -> Place {
        let place = self.module.scopes.place(self.body.scope, name);
        // A dynamically executed suite looks in its local mapping first.
        // Nested functions and explicit global declarations bypass it.
        if self.dynamic
            && self.body.scope == ScopeId::MODULE
            && matches!(place, Place::Global)
            && !self.module.scopes.is_declared_global(self.body.scope, name)
        {
            return Place::ClassLocal;
        }
        place
    }

    /// Returns `_C__x` for the name `__x` in the class `C`, and other names as they are.
    fn mangle<'name>(&self, name: &'name str) -> Cow<'name, str> {
        self.module.scopes.mangle(self.body.scope, name)
    }

    /// Returns true if something in the range assigns the name. This can also be a
    /// variable of an inner scope with the same name.
    fn is_assigned_in(&self, range: TextRange, name: &str) -> bool {
        // `__x` and `_C__x` can be the same variable.
        let name = self.mangle(name);
        let mut assigned = self.module.assignments.within(range);
        assigned.any(|assigned| self.mangle(assigned) == name)
    }

    /// Returns the register of a local that is not in a cell.
    ///
    /// The value of an assignment can go straight to this register. Then call
    /// [`Lowering::store_name`] with it.
    fn local(&self, name: &str) -> Option<u16> {
        match self.place(name) {
            Place::Local(local) => Some(local),
            _ => None,
        }
    }

    /// Returns the register of a local, or a new one with the value of another name.
    fn read_name(&mut self, position: TextSize, name: &str) -> Result<u16, CompileError> {
        if let Some(local) = self.local(name) {
            self.check_local(position, local)?;
            return Ok(local);
        }
        let register = self.push_register(position)?;
        self.load_name(position, name, register)?;
        Ok(register)
    }

    /// Writes the value of a name to a register.
    fn load_name(&mut self, position: TextSize, name: &str, target: u16) -> Lowered {
        match self.place(name) {
            Place::Local(local) => {
                self.check_local(position, local)?;
                if local == target {
                    return Ok(());
                }
                self.emit(position, Instruction::abc(Op::Move, target, local, 0))
            }
            Place::Cell(cell) => {
                self.emit(position, Instruction::abc(Op::LoadCell, target, cell, 0))
            }
            Place::Global => self.load_global(position, name, target, None),
            Place::ClassLocal => {
                self.load_from_namespace(position, name, target)?;
                self.load_global(position, name, target, Some(self.body.scope))
            }
            Place::ClassFree(cell) => {
                self.load_from_namespace(position, name, target)?;
                self.emit(position, Instruction::abc(Op::LoadCell, target, cell, 0))
            }
        }
    }

    /// Skips the next instruction if the class body has set the name.
    fn load_from_namespace(&mut self, position: TextSize, name: &str, target: u16) -> Lowered {
        let index = self.name_index(name);
        self.emit_index(position, Op::LoadNamespace, target, index)?;
        self.emit(position, Instruction::wide(Op::JumpIfSet, target, 1))
    }

    fn load_global(
        &mut self,
        position: TextSize,
        name: &str,
        target: u16,
        class: Option<ScopeId>,
    ) -> Lowered {
        let name = self.mangle(name);
        if is_missing_built_in(&name) {
            self.module.missing_built_ins.push(MissingBuiltIn {
                name: name.clone().into_owned(),
                position,
                class,
            });
        }
        let index = self.module.globals.index(&name);
        self.emit_index(position, Op::LoadGlobal, target, index)
    }

    /// Assigns the value in a register to a name. For a local, this can be its own
    /// register.
    fn store_name(&mut self, position: TextSize, name: &str, value: u16) -> Lowered {
        self.check_assignable(position, name)?;
        match self.place(name) {
            Place::Local(local) => {
                if local != value {
                    self.emit(position, Instruction::abc(Op::Move, local, value, 0))?;
                }
                self.body.set_assigned(local, true);
                Ok(())
            }
            Place::Cell(cell) | Place::ClassFree(cell) => {
                self.emit(position, Instruction::abc(Op::StoreCell, cell, value, 0))
            }
            Place::Global => {
                let name = self.mangle(name);
                let index = self.module.globals.index(&name);
                self.module.stored_globals.insert(name.into_owned());
                self.emit_index(position, Op::StoreGlobal, value, index)
            }
            Place::ClassLocal => {
                let index = self.name_index(name);
                let stored = (self.body.scope, self.mangle(name).into_owned());
                self.module.stored_in_classes.insert(stored);
                self.emit_index(position, Op::StoreNamespace, value, index)
            }
        }
    }

    fn delete_name(&mut self, position: TextSize, name: &str) -> Lowered {
        if name == "__debug__" {
            let source = self.module.source;
            return Err(source.syntax(position, "cannot delete __debug__"));
        }
        match self.place(name) {
            Place::Local(local) => {
                self.emit(position, Instruction::abc(Op::DeleteLocal, local, 0, 0))?;
                self.body.set_assigned(local, false);
                Ok(())
            }
            Place::Cell(cell) | Place::ClassFree(cell) => {
                self.emit(position, Instruction::abc(Op::DeleteCell, cell, 0, 0))
            }
            Place::Global => {
                let index = self.module.globals.index(&self.mangle(name));
                self.emit_index(position, Op::DeleteGlobal, 0, index)
            }
            Place::ClassLocal => {
                let index = self.name_index(name);
                self.emit_index(position, Op::DeleteNamespace, 0, index)
            }
        }
    }

    /// Returns an error for the one name that looks normal but cannot be assigned.
    /// Attributes and keywords of calls cannot have it either. But like `CPython`, this
    /// allows `x.__debug__ += 1` and `del x.__debug__`.
    fn check_assignable(&self, position: TextSize, name: &str) -> Lowered {
        if name == "__debug__" {
            let source = self.module.source;
            return Err(source.syntax(position, "cannot assign to __debug__"));
        }
        Ok(())
    }

    /// Checks that a local has a value, unless that is certain.
    fn check_local(&mut self, position: TextSize, local: u16) -> Lowered {
        let state = self.body.state.as_ref();
        if state.is_some_and(|state| !state.contains(local)) {
            self.emit(position, Instruction::abc(Op::CheckLocal, local, 0, 0))?;
            // The program only continues if the local has a value.
            self.body.set_assigned(local, true);
        }
        Ok(())
    }

    /// Returns the index of the name of an attribute or of a variable in a class body.
    fn name_index(&mut self, name: &str) -> usize {
        let name = self.mangle(name);
        self.module.names.index(&name)
    }

    /// Returns a new site for an attribute instruction. Two instructions can never use
    /// the same one, not even for the same name.
    fn site(&mut self, position: TextSize, name: &str) -> Result<u16, CompileError> {
        let index = self.name_index(name);
        let index = self.operand_value(index, position)?.unsigned_abs();
        let site = u16::try_from(self.body.sites.len()).map_err(|_| {
            let feature = "a function that uses more than 65,536 attributes";
            self.module.source.unsupported(position, feature)
        })?;
        self.body.sites.push(index);
        Ok(site)
    }
}
