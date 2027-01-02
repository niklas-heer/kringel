//! The walk through the source that finds every name.

use std::borrow::Cow;
use std::collections::HashMap;

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_pattern, walk_stmt};
use ruff_python_ast::{
    Alias, Comprehension, ExceptHandler, Expr, ExprContext, ExprName, ExprNamed, Identifier,
    Parameters, Pattern, Stmt, StmtAnnAssign, StmtClassDef, StmtFunctionDef, TypeParams,
};
use ruff_text_size::{Ranged, TextSize};

use super::{
    ANNOTATED, ASSIGNED, BOUND, CLASS, FIRST_ITERATOR, GLOBAL, IMPORTED, ITERATION, LATE,
    NAMESPACE, NONLOCAL, PARAMETER, Place, READ, Scope, ScopeId, ScopeKind, Scopes, Signature,
    Symbol,
};
use crate::{CompileError, Source};

/// Collects the names of all scopes. Only their places are still missing.
pub fn collect<'ast>(
    source: &'ast Source<'ast>,
    body: &'ast [Stmt],
) -> Result<Scopes<'ast>, CompileError> {
    let mut collector = Collector {
        source,
        scopes: Scopes {
            module: Scope::new(ScopeKind::Module, "<module>", TextSize::new(0)),
            others: Vec::new(),
            nodes: HashMap::new(),
        },
        current: ScopeId::MODULE,
        is_in_iterable: false,
        iteration_target: None,
        error: None,
    };
    collector.visit_body(body);
    if let Some(error) = collector.error {
        return Err(error);
    }
    let mut scopes = collector.scopes;
    for scope in scopes.iter_mut() {
        // `else` comes before `except` in the walk.
        scope.deletions.sort_by_key(|&(position, _)| position);
    }
    Ok(scopes)
}

/// Walks through a file and notes what each scope does with its names.
///
/// It also visits code that Kringel does not support. `lower` rejects that.
struct Collector<'ast> {
    source: &'ast Source<'ast>,
    scopes: Scopes<'ast>,
    current: ScopeId,
    /// If this is somewhere in the iterable of a comprehension.
    is_in_iterable: bool,
    /// The comprehension whose target this is in.
    iteration_target: Option<ScopeId>,
    /// The first error.
    error: Option<CompileError>,
}

impl<'ast> Collector<'ast> {
    fn fail(&mut self, position: TextSize, message: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(self.source.syntax(position, message));
        }
    }

    /// Visits code in a new scope.
    fn enter(
        &mut self,
        kind: ScopeKind,
        name: &'ast str,
        node: &impl Ranged,
        visit: impl FnOnce(&mut Self),
    ) {
        let parent = self.current;
        let id = ScopeId(self.scopes.others.len().saturating_add(1));
        let mut scope = Scope::new(kind, name, node.start());
        scope.parent = parent;
        scope.function = id;
        scope.class = self.scopes.get(parent).class;
        match kind {
            ScopeKind::Class => {
                scope.class = Some(name);
                scope.signature = Signature::ONE_ARGUMENT;
                scope.locals.push(Cow::Borrowed(NAMESPACE));
            }
            ScopeKind::Generator => scope.signature = Signature::ONE_ARGUMENT,
            ScopeKind::Comprehension => scope.function = self.scopes.get(parent).function,
            ScopeKind::Module | ScopeKind::Function => {}
        }
        self.scopes.others.push(scope);
        self.scopes.nodes.insert(node.range(), id);
        self.current = id;
        visit(self);
        self.current = parent;
    }

    /// Notes that the current scope does something with a name.
    fn add(&mut self, name: &'ast str, position: TextSize, flags: u16) {
        self.add_to(self.current, name, position, flags);
    }

    fn add_to(&mut self, id: ScopeId, name: &'ast str, position: TextSize, mut flags: u16) {
        // The other scope can be outside of the class.
        let mangled = self.scopes.mangle(self.current, name);
        let scope = self.scopes.get_mut(id);
        let index = *scope.indexes.entry(mangled.clone()).or_insert_with(|| {
            scope.symbols.push(Symbol {
                name: mangled.clone(),
                flags: 0,
                declaration: None,
                place: Place::Global,
            });
            scope.symbols.len().saturating_sub(1)
        });
        let Some(symbol) = scope.symbols.get_mut(index) else {
            return;
        };
        let old = symbol.flags;
        let is_target = self.iteration_target == Some(id);
        if is_target {
            flags |= ITERATION;
        }
        symbol.flags |= flags;
        if flags & (GLOBAL | NONLOCAL) != 0 && id == self.current {
            symbol.declaration.get_or_insert(position);
        }
        let is_rebound = is_target && symbol.flags & (GLOBAL | NONLOCAL) != 0;
        if flags & BOUND != 0 && old & BOUND == 0 {
            scope.bound.push(mangled);
        }
        if flags & old & PARAMETER != 0 {
            let message = format!("duplicate argument '{name}' in function definition");
            self.fail(position, message);
        } else if is_rebound {
            let message = format!(
                "comprehension inner loop cannot rebind assignment expression target '{name}'"
            );
            self.fail(position, message);
        }
    }

    /// Notes that the current scope unsets a name.
    fn delete(&mut self, name: &'ast str, position: TextSize) {
        let name = self.scopes.mangle(self.current, name);
        let scope = self.scopes.get_mut(self.current);
        scope.deletions.push((position, name));
    }

    fn flags(&self, name: &str) -> u16 {
        let scope = self.scopes.get(self.current);
        scope.flags(&self.scopes.mangle(self.current, name))
    }

    /// Handles a `global` or `nonlocal` statement.
    fn declare(&mut self, statement: &Stmt, names: &'ast [Identifier], flag: u16) {
        let word = if flag == GLOBAL { "global" } else { "nonlocal" };
        for name in names {
            let flags = self.flags(name);
            // CPython checks these in the same order.
            let problem = if flags & PARAMETER != 0 {
                Some(format!("name '{name}' is parameter and {word}"))
            } else if flags & READ != 0 {
                Some(format!("name '{name}' is used prior to {word} declaration"))
            } else if flags & ANNOTATED != 0 {
                Some(format!("annotated name '{name}' can't be {word}"))
            } else if flags & ASSIGNED != 0 {
                Some(format!(
                    "name '{name}' is assigned to before {word} declaration"
                ))
            } else {
                None
            };
            if let Some(problem) = problem {
                self.fail(statement.start(), problem);
            }
            if flag == GLOBAL {
                self.declare_global(name, statement.start());
            } else {
                self.add(name, statement.start(), NONLOCAL);
            }
        }
    }

    /// Notes that a name is global in the current scope.
    fn declare_global(&mut self, name: &'ast str, position: TextSize) {
        self.add(name, position, GLOBAL);
        // CPython also calls the name global in the module then. That changes the
        // message for a wrong `nonlocal` there.
        self.add_to(ScopeId::MODULE, name, position, GLOBAL);
    }

    fn function(&mut self, function: &'ast StmtFunctionDef) {
        self.add(&function.name, function.start(), ASSIGNED);
        self.defaults(&function.parameters);
        for decorator in &function.decorator_list {
            self.visit_expr(&decorator.expression);
        }
        self.annotations(&function.parameters);
        if let Some(annotation) = &function.returns {
            self.visit_expr(annotation);
        }
        self.enter(ScopeKind::Function, &function.name, function, |inner| {
            inner.scopes.get_mut(inner.current).coroutine = function.is_async;
            inner.parameters(&function.parameters);
            inner.visit_body(&function.body);
        });
    }

    fn class(&mut self, class: &'ast StmtClassDef) {
        self.add(&class.name, class.start(), ASSIGNED);
        for decorator in &class.decorator_list {
            self.visit_expr(&decorator.expression);
        }
        if let Some(arguments) = &class.arguments {
            self.visit_arguments(arguments);
        }
        self.enter(ScopeKind::Class, &class.name, class, |inner| {
            inner.visit_body(&class.body);
        });
    }

    fn defaults(&mut self, parameters: &'ast Parameters) {
        let positional = parameters.posonlyargs.iter().chain(&parameters.args);
        for parameter in positional.chain(&parameters.kwonlyargs) {
            if let Some(default) = &parameter.default {
                self.visit_expr(default);
            }
        }
    }

    fn annotations(&mut self, parameters: &'ast Parameters) {
        let positional = parameters.posonlyargs.iter().chain(&parameters.args);
        let annotations = positional
            .map(|node| &node.parameter)
            .chain(parameters.vararg.as_deref())
            .chain(parameters.kwarg.as_deref())
            .chain(parameters.kwonlyargs.iter().map(|node| &node.parameter))
            .filter_map(|parameter| parameter.annotation.as_deref());
        for annotation in annotations {
            self.visit_expr(annotation);
        }
    }

    /// Adds the parameters in the order that calls need.
    fn parameters(&mut self, parameters: &'ast Parameters) {
        self.scopes.get_mut(self.current).signature = Signature::new(parameters);
        let positional = parameters.posonlyargs.iter().chain(&parameters.args);
        let names = positional
            .chain(&parameters.kwonlyargs)
            .map(|node| &node.parameter)
            .chain(parameters.vararg.as_deref())
            .chain(parameters.kwarg.as_deref());
        for parameter in names {
            self.add(&parameter.name, parameter.start(), PARAMETER);
        }
    }

    /// Visits a comprehension or generator expression. The elements are in the order
    /// in which `CPython` visits them.
    fn comprehension(
        &mut self,
        node: &impl Ranged,
        kind: ScopeKind,
        name: &'ast str,
        generators: &'ast [Comprehension],
        elements: [Option<&'ast Expr>; 2],
    ) {
        // This one belongs to the scope outside.
        if let Some(first) = generators.first() {
            self.iterable(&first.iter);
        }
        self.enter(kind, name, node, |inner| {
            if kind == ScopeKind::Generator {
                inner.add(FIRST_ITERATOR, node.start(), PARAMETER);
            }
            for (index, generator) in generators.iter().enumerate() {
                let earlier = inner.scopes.get(inner.current).bound.len();
                inner.iteration_target(&generator.target);
                if index > 0 {
                    inner.iterable(&generator.iter);
                }
                inner.mark_late(earlier);
                generator.ifs.iter().for_each(|test| inner.visit_expr(test));
            }
            for element in elements.into_iter().flatten() {
                inner.visit_expr(element);
            }
        });
    }

    fn iterable(&mut self, iterable: &'ast Expr) {
        let outside = std::mem::replace(&mut self.is_in_iterable, true);
        self.visit_expr(iterable);
        self.is_in_iterable = outside;
    }

    fn iteration_target(&mut self, target: &'ast Expr) {
        let outside = self.iteration_target.replace(self.current);
        self.visit_expr(target);
        self.iteration_target = outside;
    }

    /// Marks the variables that the last `for` of a comprehension has bound, if the
    /// code so far could read them. Without the mark, that would be an old value.
    ///
    /// The code so far is everything that runs before the variables have a value, and
    /// the target itself. The first `earlier` names were bound before.
    fn mark_late(&mut self, earlier: usize) {
        let id = self.current;
        // A comprehension in this one can read them too. Its names are in its own
        // scope, so this does not look which ones it reads.
        let has_inner_scope = self.scopes.others.len() > id.index();
        let scope = self.scopes.get_mut(id);
        for name in scope.bound.iter().skip(earlier) {
            if let Some(&index) = scope.indexes.get(name)
                && let Some(symbol) = scope.symbols.get_mut(index)
                && (has_inner_scope || scope.has_call || symbol.flags & READ != 0)
            {
                symbol.flags |= LATE;
            }
        }
    }

    /// Visits `x := value`.
    fn named_expression(&mut self, named: &'ast ExprNamed) {
        if self.is_in_iterable {
            let message =
                "assignment expression cannot be used in a comprehension iterable expression";
            self.fail(named.start(), message);
        }
        if let Expr::Name(target) = &*named.target {
            self.assign_outside_comprehensions(target);
        }
        self.visit_expr(&named.value);
        self.visit_expr(&named.target);
    }

    /// In a comprehension, `:=` assigns a variable of the function around it.
    fn assign_outside_comprehensions(&mut self, target: &'ast ExprName) {
        let name = &target.id;
        let position = target.start();
        let mut id = self.current;
        loop {
            let scope = self.scopes.get(id);
            let flags = scope.flags(&self.scopes.mangle(id, name));
            match scope.kind {
                ScopeKind::Comprehension | ScopeKind::Generator => {
                    if flags & ITERATION != 0 && flags & ASSIGNED != 0 {
                        let message = format!(
                            "assignment expression cannot rebind comprehension iteration \
                             variable '{name}'"
                        );
                        return self.fail(position, message);
                    }
                    id = scope.parent;
                }
                // The usual rules are enough outside of a comprehension.
                _ if id == self.current => return,
                ScopeKind::Function => {
                    let is_global = flags & GLOBAL != 0;
                    let declaration = if is_global { GLOBAL } else { NONLOCAL };
                    self.add(name, position, declaration);
                    return self.add_to(id, name, position, ASSIGNED);
                }
                ScopeKind::Module => return self.declare_global(name, position),
                ScopeKind::Class => {
                    let message = "assignment expression within a comprehension cannot be \
                                   used in a class body";
                    return self.fail(position, message);
                }
            }
        }
    }

    fn annotated_assignment(&mut self, assign: &'ast StmtAnnAssign) {
        match &*assign.target {
            Expr::Name(target) => {
                let name = &target.id;
                let declared = self.flags(name) & (GLOBAL | NONLOCAL);
                if declared != 0 && assign.simple && self.current != ScopeId::MODULE {
                    let word = if declared & GLOBAL != 0 {
                        "global"
                    } else {
                        "nonlocal"
                    };
                    let message = format!("annotated name '{name}' can't be {word}");
                    self.fail(assign.start(), message);
                }
                if assign.simple {
                    self.add(name, target.start(), ANNOTATED | ASSIGNED);
                } else if assign.value.is_some() {
                    self.add(name, target.start(), ASSIGNED);
                }
            }
            target => self.visit_expr(target),
        }
        self.visit_expr(&assign.annotation);
        if let Some(value) = &assign.value {
            self.visit_expr(value);
        }
    }
}

impl<'ast> Visitor<'ast> for Collector<'ast> {
    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        match statement {
            Stmt::FunctionDef(function) => self.function(function),
            Stmt::ClassDef(class) => self.class(class),
            Stmt::Global(global) => self.declare(statement, &global.names, GLOBAL),
            Stmt::Nonlocal(nonlocal) => self.declare(statement, &nonlocal.names, NONLOCAL),
            Stmt::AnnAssign(assign) => self.annotated_assignment(assign),
            // Ruff visits the parts of these in another order.
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    self.visit_expr(target);
                }
                self.visit_expr(&assign.value);
            }
            Stmt::AugAssign(assign) => {
                self.visit_expr(&assign.target);
                self.visit_expr(&assign.value);
            }
            Stmt::For(repeat) => {
                self.visit_expr(&repeat.target);
                self.visit_expr(&repeat.iter);
                self.visit_body(&repeat.body);
                self.visit_body(&repeat.orelse);
            }
            Stmt::Try(node) => {
                self.visit_body(&node.body);
                self.visit_body(&node.orelse);
                for handler in &node.handlers {
                    self.visit_except_handler(handler);
                }
                self.visit_body(&node.finalbody);
            }
            _ => walk_stmt(self, statement),
        }
    }

    fn visit_expr(&mut self, expression: &'ast Expr) {
        match expression {
            Expr::Call(_) => {
                self.scopes.get_mut(self.current).has_call = true;
                walk_expr(self, expression);
            }
            Expr::Name(name) => match name.ctx {
                ExprContext::Load => {
                    self.add(&name.id, name.start(), READ);
                    let kind = self.scopes.get(self.current).kind;
                    if name.id == "super" && !matches!(kind, ScopeKind::Module | ScopeKind::Class) {
                        self.add(CLASS, name.start(), READ);
                    }
                }
                ExprContext::Store => self.add(&name.id, name.start(), ASSIGNED),
                ExprContext::Del => {
                    self.add(&name.id, name.start(), ASSIGNED);
                    self.delete(&name.id, name.start());
                }
                ExprContext::Invalid => {}
            },
            Expr::Yield(_) | Expr::YieldFrom(_) => {
                let scope = self.scopes.get_mut(self.current);
                match scope.kind {
                    ScopeKind::Function => scope.generator = true,
                    ScopeKind::Class | ScopeKind::Module => {
                        let message = if matches!(expression, Expr::YieldFrom(_)) {
                            "'yield from' outside function"
                        } else {
                            "'yield' outside function"
                        };
                        self.fail(expression.start(), message);
                    }
                    ScopeKind::Comprehension | ScopeKind::Generator => {
                        let name = match scope.name {
                            "<listcomp>" => "list comprehension",
                            "<dictcomp>" => "dict comprehension",
                            "<setcomp>" => "set comprehension",
                            _ => "generator expression",
                        };
                        self.fail(expression.start(), format!("'yield' inside {name}"));
                    }
                }
                walk_expr(self, expression);
            }
            Expr::Named(named) => self.named_expression(named),
            Expr::Lambda(lambda) => {
                if let Some(parameters) = &lambda.parameters {
                    self.defaults(parameters);
                }
                self.enter(ScopeKind::Function, "<lambda>", lambda, |inner| {
                    if let Some(parameters) = &lambda.parameters {
                        inner.parameters(parameters);
                    }
                    inner.visit_expr(&lambda.body);
                });
            }
            Expr::ListComp(node) => {
                let kind = ScopeKind::Comprehension;
                let elements = [Some(&*node.elt), None];
                self.comprehension(node, kind, "<listcomp>", &node.generators, elements);
            }
            Expr::SetComp(node) => {
                let kind = ScopeKind::Comprehension;
                let elements = [Some(&*node.elt), None];
                self.comprehension(node, kind, "<setcomp>", &node.generators, elements);
            }
            Expr::DictComp(node) => {
                let kind = ScopeKind::Comprehension;
                let elements = [Some(&*node.value), node.key.as_deref()];
                self.comprehension(node, kind, "<dictcomp>", &node.generators, elements);
            }
            Expr::Generator(node) => {
                let kind = ScopeKind::Generator;
                let elements = [Some(&*node.elt), None];
                self.comprehension(node, kind, "<genexpr>", &node.generators, elements);
            }
            // CPython visits all keys before the values.
            Expr::Dict(dict) => {
                for key in dict.items.iter().filter_map(|item| item.key.as_ref()) {
                    self.visit_expr(key);
                }
                for item in &dict.items {
                    self.visit_expr(&item.value);
                }
            }
            _ => walk_expr(self, expression),
        }
    }

    fn visit_except_handler(&mut self, handler: &'ast ExceptHandler) {
        let ExceptHandler::ExceptHandler(node) = handler;
        if let Some(class) = &node.type_ {
            self.visit_expr(class);
        }
        if let Some(name) = &node.name {
            self.add(name, handler.start(), ASSIGNED);
            self.delete(name, handler.start());
        }
        self.visit_body(&node.body);
    }

    fn visit_pattern(&mut self, pattern: &'ast Pattern) {
        walk_pattern(self, pattern);
        if let Some(name) = capture(pattern) {
            self.add(name, name.start(), ASSIGNED);
        }
    }

    fn visit_alias(&mut self, alias: &'ast Alias) {
        if &*alias.name == "*" {
            if self.current != ScopeId::MODULE {
                self.fail(alias.start(), "import * only allowed at module level");
            }
            return;
        }
        // `import a.b` assigns `a`.
        let name = alias.asname.as_ref().unwrap_or(&alias.name);
        let name = name.split('.').next().unwrap_or_default();
        self.add(name, alias.start(), IMPORTED);
    }

    /// `lower` rejects these, so their names do not matter.
    fn visit_type_params(&mut self, _: &'ast TypeParams) {}
}

/// The name a pattern binds after its children succeed.
pub const fn capture(pattern: &Pattern) -> Option<&Identifier> {
    match pattern {
        Pattern::MatchStar(node) => node.name.as_ref(),
        Pattern::MatchAs(node) => node.name.as_ref(),
        Pattern::MatchMapping(node) => node.rest.as_ref(),
        _ => None,
    }
}
