//! Functions and their parameters.

use std::collections::HashMap;

use kringel_bytecode::Op;
use ruff_python_ast::{Parameters, StmtFunctionDef};
use ruff_text_size::Ranged;

use super::{Lowered, Lowering};
use crate::scope::{check_assignable, local_names};

impl Lowering<'_, '_> {
    pub fn function(&mut self, function: &StmtFunctionDef) -> Lowered {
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
