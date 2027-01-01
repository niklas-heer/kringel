//! Functions with their parameters, decorators and closures, and `lambda`.

use std::borrow::Cow;

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{
    Decorator, Expr, ExprLambda, ExprStringLiteral, Identifier, Parameters, Stmt, StmtFunctionDef,
};
use ruff_text_size::{Ranged, TextSize};

use super::{Lowered, Lowering};
use crate::CompileError;
use crate::scope::ScopeId;

/// An instruction that adds something to a function, and the register with it.
type Addition = (Op, u16);

/// A decorator that waits for its call: its position and the register with its value.
type Waiting = (TextSize, u16);

impl Lowering<'_> {
    pub fn function(&mut self, function: &StmtFunctionDef) -> Lowered {
        let position = self.keyword_position("def", &function.name);
        if let Some(parameters) = &function.type_params {
            return Err(self.unsupported(&**parameters, "a type parameter"));
        }
        self.check_parameters(&function.parameters)?;
        let mark = self.body.next_register;
        let decorators = self.decorators(&function.decorator_list)?;
        let target = self.definition_target(position, &function.name, &decorators)?;
        let returns = function.returns.as_deref();
        let additions = self.additions(position, &function.parameters, returns)?;

        let scope = self.scope_of(function)?;
        // An exception thrown before the first resume points to the first
        // decorator. Errors while defining the function still point to def.
        let info = self.module.scopes.get(scope);
        let entry = if info.generator || info.coroutine {
            function
                .decorator_list
                .first()
                .map_or(position, Ranged::start)
        } else {
            position
        };
        self.enter_scope(entry, scope)?;
        self.body.doc = doc_string(&function.body).map(|doc| doc.value.to_str().to_owned());
        self.statements(&function.body)?;
        // Check the body first so an illegal yield from gets its syntax error.
        if function.is_async && self.module.scopes.get(scope).generator {
            return Err(self
                .module
                .source
                .unsupported(position, "an asynchronous generator"));
        }
        let end = function.body.last().map_or(position, Ranged::start);
        let index = self.leave_scope(end)?;

        self.make_function(position, target, index, scope, &additions)?;
        let value = self.decorate(&decorators, target)?;
        self.body.next_register = mark;
        self.store_name(position, &function.name, value)
    }

    pub fn lambda(&mut self, lambda: &ExprLambda, target: u16) -> Lowered {
        let position = lambda.start();
        let mark = self.body.next_register;
        if usize::from(target) == mark {
            // The values below must not use the register of the target.
            self.push_register(position)?;
        }
        let additions = match &lambda.parameters {
            Some(parameters) => {
                self.check_parameters(parameters)?;
                self.additions(position, parameters, None)?
            }
            None => Vec::new(),
        };

        let scope = self.scope_of(lambda)?;
        self.enter_scope(position, scope)?;
        let end = lambda.body.start();
        self.return_value(end, Some(&lambda.body))?;
        let index = self.leave_scope(end)?;

        self.make_function(position, target, index, scope, &additions)?;
        self.body.next_register = mark;
        Ok(())
    }

    /// Returns where `def` or `class` is. A statement starts with its first decorator,
    /// but `CPython` reports the line of the keyword.
    pub fn keyword_position(&self, keyword: &str, name: &Identifier) -> TextSize {
        // Between the keyword and the name are only spaces and backslashes.
        let before = self.module.source.text.get(..name.start().to_usize());
        before
            .and_then(|text| text.rfind(keyword))
            .and_then(|position| TextSize::try_from(position).ok())
            .unwrap_or_else(|| name.start())
    }

    /// `CPython` checks the names of all parameters before it compiles anything else of
    /// the function.
    fn check_parameters(&self, parameters: &Parameters) -> Lowered {
        parameters
            .iter()
            .try_for_each(|parameter| self.check_assignable(parameter.start(), parameter.name()))
    }

    /// Evaluates decorators from top to bottom, for [`Lowering::decorate`].
    ///
    /// The register after the last one is for the function or class.
    pub fn decorators(&mut self, decorators: &[Decorator]) -> Result<Vec<Waiting>, CompileError> {
        decorators
            .iter()
            .map(|decorator| {
                let register = self.push(&decorator.expression)?;
                Ok((decorator.expression.start(), register))
            })
            .collect()
    }

    /// Returns the register for a new function or class: that of its variable if
    /// possible, or else a new one.
    pub fn definition_target(
        &mut self,
        position: TextSize,
        name: &str,
        decorators: &[Waiting],
    ) -> Result<u16, CompileError> {
        match self.local(name) {
            // A decorator can fail, and the variable must keep its old value then.
            Some(local) if decorators.is_empty() => Ok(local),
            _ => self.push_register(position),
        }
    }

    /// Calls decorators from bottom to top. Returns the register with the result.
    pub fn decorate(
        &mut self,
        decorators: &[Waiting],
        mut value: u16,
    ) -> Result<u16, CompileError> {
        for &(position, decorator) in decorators.iter().rev() {
            // The value is always in the register after the decorator, as an argument.
            self.emit(
                position,
                Instruction::abc(Op::Call, decorator, decorator, 1),
            )?;
            value = decorator;
        }
        Ok(value)
    }

    /// Evaluates default values and annotations.
    fn additions(
        &mut self,
        position: TextSize,
        parameters: &Parameters,
        returns: Option<&Expr>,
    ) -> Result<Vec<Addition>, CompileError> {
        let mut additions = Vec::new();

        let positional = parameters.posonlyargs.iter().chain(&parameters.args);
        let defaults: Vec<_> = positional
            .filter_map(|parameter| parameter.default.as_deref())
            .collect();
        if !defaults.is_empty() {
            let first = self.body.next_register;
            for default in &defaults {
                self.push(default)?;
            }
            let tuple = self.build(position, Op::BuildTuple, first, defaults.len())?;
            additions.push((Op::SetDefaults, tuple));
        }

        let keyword_only = parameters.kwonlyargs.iter();
        let defaults: Vec<_> = keyword_only
            .filter_map(|node| Some((self.mangle(node.name()), node.default.as_deref()?)))
            .collect();
        if !defaults.is_empty() {
            let dictionary = self.named_values(position, defaults)?;
            additions.push((Op::SetKeywordDefaults, dictionary));
        }

        // This strange order is that of CPython.
        let plain = parameters.args.iter().chain(&parameters.posonlyargs);
        let annotations: Vec<_> = plain
            .map(|node| &node.parameter)
            .chain(parameters.vararg.as_deref())
            .chain(parameters.kwonlyargs.iter().map(|node| &node.parameter))
            .chain(parameters.kwarg.as_deref())
            .filter_map(|node| Some((self.mangle(&node.name), node.annotation.as_deref()?)))
            .chain(returns.map(|annotation| (Cow::Borrowed("return"), annotation)))
            .collect();
        if !annotations.is_empty() {
            let dictionary = self.named_values(position, annotations)?;
            additions.push((Op::SetAnnotations, dictionary));
        }
        Ok(additions)
    }

    /// Creates a function with everything that belongs to it.
    pub fn make_function(
        &mut self,
        position: TextSize,
        target: u16,
        index: usize,
        scope: ScopeId,
        additions: &[Addition],
    ) -> Lowered {
        self.emit_index(position, Op::MakeFunction, target, index)?;
        for &(op, value) in additions {
            self.emit(position, Instruction::abc(op, target, value, 0))?;
        }
        let cells = self.closure(scope);
        let Some(&first) = cells.first() else {
            return Ok(());
        };
        let count = self.register(cells.len(), position)?;
        let are_neighbours = cells.iter().copied().eq((first..).take(cells.len()));
        let mark = self.body.next_register;
        let row = if are_neighbours {
            first
        } else {
            let row = self.register(mark, position)?;
            for &cell in cells {
                let copy = self.push_register(position)?;
                self.emit(position, Instruction::abc(Op::Move, copy, cell, 0))?;
            }
            row
        };
        self.body.next_register = mark;
        self.emit(
            position,
            Instruction::abc(Op::SetClosure, target, row, count),
        )
    }
}

/// Values in neighbouring registers.
impl Lowering<'_> {
    /// Writes a text to the next register and takes it.
    pub fn push_text(&mut self, position: TextSize, text: &str) -> Result<u16, CompileError> {
        let register = self.push_register(position)?;
        self.load_text(position, text.to_owned(), register)?;
        Ok(register)
    }

    /// Replaces the values from the register `first` on by one collection of them.
    pub(super) fn build(
        &mut self,
        position: TextSize,
        op: Op,
        first: usize,
        count: usize,
    ) -> Result<u16, CompileError> {
        self.body.next_register = first;
        let target = self.push_register(position)?;
        let count = self.register(count, position)?;
        self.emit(position, Instruction::abc(op, target, target, count))?;
        Ok(target)
    }

    /// Writes a dictionary with these names and values to the next register and takes
    /// it. The names stay as they are.
    fn named_values<'ast>(
        &mut self,
        position: TextSize,
        values: impl IntoIterator<Item = (Cow<'ast, str>, &'ast Expr)>,
    ) -> Result<u16, CompileError> {
        let first = self.body.next_register;
        let mut count: usize = 0;
        for (name, value) in values {
            self.push_text(position, &name)?;
            if let Expr::Starred(starred) = value {
                // Only an annotation can have a star, as in `*args: *Types`. It stands
                // for the only item of `Types`.
                let item = self.push(&starred.value)?;
                self.emit(position, Instruction::abc(Op::Unpack, item, item, 1))?;
            } else {
                self.push(value)?;
            }
            count = count.saturating_add(1);
        }
        self.build(position, Op::BuildDict, first, count)
    }
}

/// Returns the string at the start of a function, class body or module.
///
/// Bytes, f-strings and calculated strings do not count.
pub fn doc_string(body: &[Stmt]) -> Option<&ExprStringLiteral> {
    match body.first()? {
        Stmt::Expr(statement) => statement.value.as_string_literal_expr(),
        _ => None,
    }
}
