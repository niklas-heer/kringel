//! Finds out what the names in a function or module refer to.

use std::collections::{HashMap, HashSet};

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{Expr, ExprContext, Identifier, Parameters, Stmt, StmtGlobal};
use ruff_text_size::Ranged;

use crate::{CompileError, Source};

/// Checks the `global` statements of the module body, where all names are global.
pub fn check_module(source: &Source<'_>, body: &[Stmt]) -> Result<(), CompileError> {
    Collector::new(source).collect(body)
}

/// Returns the local names of a function. The parameters come first.
pub fn local_names(
    source: &Source<'_>,
    parameters: &Parameters,
    body: &[Stmt],
) -> Result<Vec<String>, CompileError> {
    let mut collector = Collector::new(source);
    for parameter in parameters {
        let name = parameter.name();
        check_assignable(source, name, name)?;
        let usage = collector.usage(name);
        if usage.is_parameter {
            let message = format!("duplicate argument '{name}' in function definition");
            return Err(source.syntax(name.start(), message));
        }
        usage.is_parameter = true;
        collector.assign(name);
    }
    collector.collect(body)?;
    Ok(collector.locals.into_iter().map(str::to_owned).collect())
}

/// Returns an error for the one name that looks normal but cannot be assigned.
pub fn check_assignable(
    source: &Source<'_>,
    name: &str,
    node: &impl Ranged,
) -> Result<(), CompileError> {
    if name == "__debug__" {
        return Err(source.syntax(node.start(), "cannot assign to __debug__"));
    }
    Ok(())
}

/// What a function has done with a name so far.
#[derive(Default)]
struct Usage {
    is_parameter: bool,
    is_read: bool,
    is_assigned: bool,
}

/// Visits the statements of one function or module, without the functions inside.
///
/// It also visits code that Kringel does not support. `lower.rs` rejects that.
struct Collector<'ast> {
    source: &'ast Source<'ast>,
    usages: HashMap<&'ast str, Usage>,
    /// The names from `global` statements.
    globals: HashSet<&'ast str>,
    /// All other assigned names, in the order of their first assignment.
    locals: Vec<&'ast str>,
    result: Result<(), CompileError>,
}

impl<'ast> Collector<'ast> {
    fn new(source: &'ast Source<'ast>) -> Self {
        Self {
            source,
            usages: HashMap::new(),
            globals: HashSet::new(),
            locals: Vec::new(),
            result: Ok(()),
        }
    }

    fn collect(&mut self, body: &'ast [Stmt]) -> Result<(), CompileError> {
        self.visit_body(body);
        std::mem::replace(&mut self.result, Ok(()))
    }

    fn usage(&mut self, name: &'ast str) -> &mut Usage {
        self.usages.entry(name).or_default()
    }

    fn assign(&mut self, name: &'ast str) {
        let usage = self.usage(name);
        if usage.is_assigned {
            return;
        }
        usage.is_assigned = true;
        if !self.globals.contains(name) {
            self.locals.push(name);
        }
    }

    fn declare_global(&mut self, statement: &StmtGlobal, name: &'ast Identifier) {
        let usage = self.usage(name);
        // CPython checks these in the same order.
        let problem = if usage.is_parameter {
            "is parameter and global"
        } else if usage.is_read {
            "is used prior to global declaration"
        } else if usage.is_assigned {
            "is assigned to before global declaration"
        } else {
            self.globals.insert(name);
            return;
        };
        if self.result.is_ok() {
            let message = format!("name '{name}' {problem}");
            self.result = Err(self.source.syntax(statement.start(), message));
        }
    }
}

impl<'ast> Visitor<'ast> for Collector<'ast> {
    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        match statement {
            Stmt::FunctionDef(function) => self.assign(&function.name),
            Stmt::ClassDef(class) => self.assign(&class.name),
            Stmt::Global(global) => {
                for name in &global.names {
                    self.declare_global(global, name);
                }
            }
            _ => walk_stmt(self, statement),
        }
    }

    fn visit_expr(&mut self, expression: &'ast Expr) {
        match expression {
            Expr::Name(name) => match name.ctx {
                ExprContext::Load => self.usage(&name.id).is_read = true,
                ExprContext::Store | ExprContext::Del => self.assign(&name.id),
                ExprContext::Invalid => {}
            },
            // These have their own names.
            Expr::Lambda(_)
            | Expr::ListComp(_)
            | Expr::SetComp(_)
            | Expr::DictComp(_)
            | Expr::Generator(_) => {}
            _ => walk_expr(self, expression),
        }
    }
}
