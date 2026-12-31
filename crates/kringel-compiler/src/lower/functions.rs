//! Functions and their parameters, `lambda` and comprehensions.

use kringel_bytecode::Op;
use ruff_python_ast::{Expr, ExprLambda, Parameters, StmtFunctionDef};
use ruff_text_size::Ranged;

use super::{Lowered, Lowering};
use crate::scope::ScopeId;

impl Lowering<'_> {
    pub fn function(&mut self, function: &StmtFunctionDef) -> Lowered {
        let position = function.start();
        if let Some(decorator) = function.decorator_list.first() {
            return Err(self.unsupported(decorator, "a decorator"));
        }
        if function.is_async {
            return Err(self.unsupported(function, "async def"));
        }
        if self.body.scope != ScopeId::MODULE {
            return Err(self.unsupported(function, "a function inside a function"));
        }
        if let Some(parameters) = &function.type_params {
            return Err(self.unsupported(&**parameters, "a type parameter"));
        }
        for parameter in &*function.parameters {
            self.check_assignable(parameter.start(), parameter.name())?;
        }
        self.check_parameters(&function.parameters)?;
        if let Some(annotation) = &function.returns {
            return Err(self.unsupported(&**annotation, "a type annotation"));
        }

        self.enter_scope(position, self.scope_of(function)?)?;
        self.statements(&function.body)?;
        let end = function.body.last().map_or(position, Ranged::start);
        let index = self.leave_scope(end)?;

        let mark = self.body.next_register;
        let register = self.push_register(position)?;
        self.body.next_register = mark;
        self.emit_index(position, Op::MakeFunction, register, index)?;
        self.store_name(position, &function.name, register)
    }

    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "Task 8 creates instructions here"
    )]
    pub fn lambda(&mut self, lambda: &ExprLambda, _target: u16) -> Lowered {
        Err(self.unsupported(lambda, "lambda"))
    }

    /// Compiles a list, set or dictionary comprehension.
    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "Task 8 creates instructions here"
    )]
    pub fn comprehension(&mut self, expression: &Expr, _target: u16) -> Lowered {
        let feature = match expression {
            Expr::ListComp(_) => "a list comprehension",
            Expr::SetComp(_) => "a set comprehension",
            _ => "a dictionary comprehension",
        };
        Err(self.unsupported(expression, feature))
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
