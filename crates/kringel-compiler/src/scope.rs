//! Finds out what every name in a file means, before anything is compiled.
//!
//! This follows `symtable.c` of `CPython`. A first walk collects what each scope
//! does with its names. Only then is it known which functions share a variable.
//! The walk visits the parts of a statement in the order of `CPython`, because
//! that decides which of two errors is reported.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_pattern, walk_stmt};
use ruff_python_ast::{
    Alias, Comprehension, ExceptHandler, Expr, ExprContext, ExprName, ExprNamed, Identifier,
    Parameters, Pattern, Stmt, StmtAnnAssign, StmtClassDef, StmtFunctionDef, TypeParams,
};
use ruff_text_size::{Ranged, TextRange, TextSize};

use crate::{CompileError, Source};

/// The parameter of a class body.
const NAMESPACE: &str = ".namespace";
/// The parameter of a generator expression.
const FIRST_ITERATOR: &str = ".0";
/// The variable through which `super()` finds the class around a method.
const CLASS: &str = "__class__";

/// Where the value of a name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In this register.
    Local(u16),
    /// In the cell in this register, because several functions use the variable.
    Cell(u16),
    Global,
    /// In the namespace of the class body. Reading it falls back to the global.
    ClassLocal,
    /// In the cell in this register, for a variable of a function around the class
    /// body. Reading it looks into the namespace of the class body first.
    ClassFree(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Module,
    /// A function or a `lambda`.
    Function,
    Class,
    /// A generator expression, which is a function too.
    Generator,
    /// A list, set or dictionary comprehension. It runs inside the function around
    /// it and keeps its variables in registers of that function.
    Comprehension,
}

/// What to do with a register before a function or comprehension starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preparation {
    /// Put an empty cell into it.
    NewCell(u16),
    /// Put its value, which is a parameter, into a cell.
    WrapParameter(u16),
    /// Unset it. Otherwise a comprehension could read the value from the last time
    /// that it ran.
    Unset(u16),
}

/// How many parameters of each kind a function has.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signature {
    pub positional_only: usize,
    /// Includes the positional-only parameters.
    pub positional: usize,
    pub keyword_only: usize,
    pub has_rest: bool,
    pub has_keywords: bool,
}

impl Signature {
    /// For functions that are not written as such and get one argument.
    const ONE_ARGUMENT: Self = Self {
        positional_only: 1,
        positional: 1,
        keyword_only: 0,
        has_rest: false,
        has_keywords: false,
    };

    fn new(parameters: &Parameters) -> Self {
        let positional_only = parameters.posonlyargs.len();
        Self {
            positional_only,
            positional: positional_only.saturating_add(parameters.args.len()),
            keyword_only: parameters.kwonlyargs.len(),
            has_rest: parameters.vararg.is_some(),
            has_keywords: parameters.kwarg.is_some(),
        }
    }

    /// Returns the number of all parameters.
    pub fn count(self) -> usize {
        self.positional
            .saturating_add(self.keyword_only)
            .saturating_add(self.has_rest.into())
            .saturating_add(self.has_keywords.into())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ScopeId(usize);

impl ScopeId {
    pub const MODULE: Self = Self(0);

    /// Returns the position in [`Scopes::iter`].
    pub const fn index(self) -> usize {
        self.0
    }
}

// What a scope does with a name.
const READ: u16 = 1;
const ASSIGNED: u16 = 1 << 1;
const PARAMETER: u16 = 1 << 2;
/// Not the same as `ASSIGNED`, because `CPython` allows `global x` after `import x`.
const IMPORTED: u16 = 1 << 3;
const ANNOTATED: u16 = 1 << 4;
const GLOBAL: u16 = 1 << 5;
const NONLOCAL: u16 = 1 << 6;
/// Part of the target of a `for` in a comprehension.
const ITERATION: u16 = 1 << 7;
/// A comprehension could read this variable before it assigns it.
const LATE: u16 = 1 << 8;

/// The scope has a variable with this name, unless it is `GLOBAL` or `NONLOCAL`.
const BOUND: u16 = ASSIGNED | PARAMETER | IMPORTED;

struct Symbol<'ast> {
    name: Cow<'ast, str>,
    flags: u16,
    /// Where this scope first makes the name global or nonlocal.
    declaration: Option<TextSize>,
    place: Place,
}

/// The names of the module, a function, a class body or a comprehension.
///
/// All names are mangled, so `__x` in a class `C` is `_C__x`.
pub struct Scope<'ast> {
    pub kind: ScopeKind,
    pub name: &'ast str,
    pub signature: Signature,
    /// The scope around this one. The module is its own parent.
    pub parent: ScopeId,
    /// The scope whose registers this one uses. It is a different one only for
    /// comprehensions.
    pub function: ScopeId,
    /// The names of the first registers. A comprehension adds its variables to those
    /// of its function.
    pub locals: Vec<Cow<'ast, str>>,
    /// Variables of functions around this one. Their cells come after the locals.
    pub free: BTreeSet<Cow<'ast, str>>,
    /// For each free variable, the register in the function around this one that has
    /// its cell.
    pub closure: Vec<u16>,
    pub preparations: Vec<Preparation>,
    /// What `del` and the end of `except E as x` unset, and where.
    pub deletions: Vec<(TextSize, Cow<'ast, str>)>,

    position: TextSize,
    /// The class that private names in this scope belong to.
    class: Option<&'ast str>,
    /// In the order in which the names appear.
    symbols: Vec<Symbol<'ast>>,
    indexes: HashMap<Cow<'ast, str>, usize>,
    /// The bound names, in the order in which they are bound.
    bound: Vec<Cow<'ast, str>>,
    /// Variables of this scope that inner functions use.
    captured: HashSet<Cow<'ast, str>>,
    /// The registers of the variables of this scope.
    registers: HashMap<Cow<'ast, str>, u16>,
    /// The registers with the cells of the free variables.
    free_registers: HashMap<Cow<'ast, str>, u16>,
}

impl<'ast> Scope<'ast> {
    fn new(kind: ScopeKind, name: &'ast str, position: TextSize) -> Self {
        Self {
            kind,
            name,
            signature: Signature::default(),
            parent: ScopeId::MODULE,
            function: ScopeId::MODULE,
            locals: Vec::new(),
            free: BTreeSet::new(),
            closure: Vec::new(),
            preparations: Vec::new(),
            deletions: Vec::new(),
            position,
            class: None,
            symbols: Vec::new(),
            indexes: HashMap::new(),
            bound: Vec::new(),
            captured: HashSet::new(),
            registers: HashMap::new(),
            free_registers: HashMap::new(),
        }
    }

    /// Returns the names in the source and their places, in the order in which they
    /// appear.
    pub fn places(&self) -> impl Iterator<Item = (&str, Place)> {
        let symbols = self.symbols.iter();
        symbols.map(|symbol| (&*symbol.name, symbol.place))
    }

    fn symbol(&self, name: &str) -> Option<&Symbol<'ast>> {
        let &index = self.indexes.get(name)?;
        self.symbols.get(index)
    }

    fn flags(&self, name: &str) -> u16 {
        self.symbol(name).map_or(0, |symbol| symbol.flags)
    }

    /// Returns true if inner functions can use a variable of this scope through the
    /// name.
    fn has_variable(&self, name: &str) -> bool {
        match self.kind {
            ScopeKind::Module => false,
            // Nothing else in a class body is visible in its methods.
            ScopeKind::Class => name == CLASS,
            ScopeKind::Function | ScopeKind::Generator | ScopeKind::Comprehension => {
                let flags = self.flags(name);
                flags & BOUND != 0 && flags & (GLOBAL | NONLOCAL) == 0
            }
        }
    }

    /// Returns the variables that need a register.
    fn variables(&self) -> Vec<Cow<'ast, str>> {
        if self.kind == ScopeKind::Class {
            return self.captured.iter().cloned().collect();
        }
        let bound = self.bound.iter();
        bound
            .filter(|name| self.has_variable(name))
            .cloned()
            .collect()
    }

    fn preparation(&self, variable: &str, register: u16) -> Option<Preparation> {
        let flags = self.flags(variable);
        if self.captured.contains(variable) {
            Some(if flags & PARAMETER != 0 {
                Preparation::WrapParameter(register)
            } else {
                Preparation::NewCell(register)
            })
        } else {
            (flags & LATE != 0).then_some(Preparation::Unset(register))
        }
    }

    /// Returns the place of a name that is not a variable of any function.
    const fn place_without_variable(&self) -> Place {
        match self.kind {
            ScopeKind::Class => Place::ClassLocal,
            _ => Place::Global,
        }
    }
}

/// The names of a whole file.
pub struct Scopes<'ast> {
    module: Scope<'ast>,
    /// Each scope comes after the one around it.
    others: Vec<Scope<'ast>>,
    /// The scopes that the nodes with these ranges create. No two of them have the
    /// same range, because each has a keyword or bracket outside of all inner ones.
    nodes: HashMap<TextRange, ScopeId>,
}

impl<'ast> Scopes<'ast> {
    /// Finds out what the names of a file mean.
    ///
    /// Returns the error of `CPython` if the file uses a name in a wrong way.
    pub fn new(source: &'ast Source<'ast>, body: &'ast [Stmt]) -> Result<Self, CompileError> {
        let mut collector = Collector {
            source,
            scopes: Self {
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
        let owners = scopes.find_owners(source)?;
        scopes.assign_registers(source)?;
        scopes.set_places(&owners);
        Ok(scopes)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Scope<'ast>> {
        std::iter::once(&self.module).chain(&self.others)
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Scope<'ast>> {
        std::iter::once(&mut self.module).chain(&mut self.others)
    }

    fn ids(&self) -> impl Iterator<Item = ScopeId> + use<> {
        (0..=self.others.len()).map(ScopeId)
    }

    pub fn get(&self, id: ScopeId) -> &Scope<'ast> {
        let other = id.0.checked_sub(1).and_then(|index| self.others.get(index));
        other.unwrap_or(&self.module)
    }

    fn get_mut(&mut self, id: ScopeId) -> &mut Scope<'ast> {
        let index = id.0.checked_sub(1);
        let other = index.and_then(|index| self.others.get_mut(index));
        other.unwrap_or(&mut self.module)
    }

    /// Returns the scope that a function, class, `lambda` or comprehension creates.
    pub fn of(&self, node: &impl Ranged) -> Option<ScopeId> {
        self.nodes.get(&node.range()).copied()
    }

    /// Returns where a name in this scope has its value.
    pub fn place(&self, id: ScopeId, name: &str) -> Place {
        let scope = self.get(id);
        // Class statements also use names that are not in the source.
        scope
            .symbol(&self.mangle(id, name))
            .map_or_else(|| scope.place_without_variable(), |symbol| symbol.place)
    }

    /// Returns true if this scope has a `global` statement for the name.
    pub fn is_declared_global(&self, id: ScopeId, name: &str) -> bool {
        self.get(id).flags(&self.mangle(id, name)) & GLOBAL != 0
    }

    /// Returns `_C__x` for the name `__x` in the class `C`, and other names as they are.
    pub fn mangle<'name>(&self, id: ScopeId, name: &'name str) -> Cow<'name, str> {
        let class = self.get(id).class.unwrap_or_default();
        let class = class.trim_start_matches('_');
        if class.is_empty() || !name.starts_with("__") || name.ends_with("__") {
            return Cow::Borrowed(name);
        }
        Cow::Owned(format!("_{class}{name}"))
    }
}

/// The steps after the first walk.
impl<'ast> Scopes<'ast> {
    /// Finds the scope with the variable for every name of every scope. Names without
    /// one are global or belong to the namespace of a class body.
    ///
    /// This also marks the variables that functions share.
    fn find_owners(&mut self, source: &Source<'_>) -> Result<Vec<Option<ScopeId>>, CompileError> {
        let mut owners = Vec::new();
        let mut uses = Vec::new();
        for id in self.ids() {
            for symbol in &self.get(id).symbols {
                let owner = self.find_owner(source, id, symbol)?;
                owners.push(owner);
                if let Some(owner) = owner {
                    uses.push((id, owner, symbol.name.clone()));
                }
            }
        }
        self.capture(uses);
        Ok(owners)
    }

    fn find_owner(
        &self,
        source: &Source<'_>,
        id: ScopeId,
        symbol: &Symbol<'_>,
    ) -> Result<Option<ScopeId>, CompileError> {
        let Symbol { name, flags, .. } = symbol;
        let kind = self.get(id).kind;
        let problem = if flags & GLOBAL != 0 {
            if flags & NONLOCAL == 0 {
                return Ok(None);
            }
            format!("name '{name}' is nonlocal and global")
        } else if flags & NONLOCAL != 0 {
            if kind == ScopeKind::Module {
                "nonlocal declaration not allowed at module level".to_owned()
            } else if let Some(owner) = self.find_outside(id, name) {
                return Ok(Some(owner));
            } else {
                format!("no binding for nonlocal '{name}' found")
            }
        } else if flags & BOUND == 0 {
            return Ok(self.find_outside(id, name));
        } else {
            let is_in_register = !matches!(kind, ScopeKind::Module | ScopeKind::Class);
            return Ok(is_in_register.then_some(id));
        };
        Err(source.syntax(symbol.declaration.unwrap_or_default(), problem))
    }

    /// Looks for a variable in the scopes around a scope.
    fn find_outside(&self, user: ScopeId, name: &str) -> Option<ScopeId> {
        let user = self.get(user);
        let mut id = user.parent;
        loop {
            let scope = self.get(id);
            if scope.kind == ScopeKind::Module {
                return None;
            }
            if scope.has_variable(name) {
                // A comprehension in a class body runs before the class exists. In
                // CPython, `__class__` is an unknown name there.
                let is_too_early = scope.kind == ScopeKind::Class && user.function == id;
                return (!is_too_early).then_some(id);
            }
            if scope.kind != ScopeKind::Class && scope.flags(name) & GLOBAL != 0 {
                return None;
            }
            id = scope.parent;
        }
    }

    /// Marks the variables that belong to another function than their user. Every
    /// function between them must pass the cell on.
    ///
    /// Each use has the scope that uses the name and the one with the variable.
    fn capture(&mut self, uses: Vec<(ScopeId, ScopeId, Cow<'ast, str>)>) {
        for (user, owner, name) in uses {
            let end = self.get(owner).function;
            let mut function = self.get(user).function;
            if function != end {
                self.get_mut(owner).captured.insert(name.clone());
            }
            while function != end {
                let scope = self.get_mut(function);
                if !scope.free.insert(name.clone()) {
                    // The functions further out already have it too.
                    break;
                }
                let parent = scope.parent;
                function = self.get(parent).function;
            }
        }
    }

    /// Gives every variable its own register, and then every free variable.
    ///
    /// A comprehension comes after its function. So the parameters are always first.
    fn assign_registers(&mut self, source: &Source<'_>) -> Result<(), CompileError> {
        for id in self.ids() {
            let scope = self.get(id);
            let function = scope.function;
            let variables = scope.variables();
            let first = self.get(function).locals.len();
            let registers = registers(source, scope, first, &variables)?;
            let preparations = variables
                .iter()
                .filter_map(|name| scope.preparation(name, *registers.get(name)?))
                .collect();
            let scope = self.get_mut(id);
            scope.registers = registers;
            scope.preparations = preparations;
            self.get_mut(function).locals.extend(variables);
        }
        for id in self.ids() {
            let scope = self.get(id);
            let registers = registers(source, scope, scope.locals.len(), &scope.free)?;
            self.get_mut(id).free_registers = registers;
        }
        Ok(())
    }

    /// Sets the places of all names and the cells that functions get from outside.
    fn set_places(&mut self, owners: &[Option<ScopeId>]) {
        let symbols = self
            .iter()
            .flat_map(|scope| scope.symbols.iter().map(move |symbol| (scope, symbol)));
        let places: Vec<_> = symbols
            .zip(owners)
            .map(|((scope, symbol), &owner)| self.find_place(scope, symbol, owner))
            .collect();
        let symbols = self.iter_mut().flat_map(|scope| &mut scope.symbols);
        for (symbol, place) in symbols.zip(places) {
            symbol.place = place;
        }
        for id in self.ids() {
            let scope = self.get(id);
            let cells = scope.free.iter().map(|name| self.cell(scope.parent, name));
            self.get_mut(id).closure = cells.collect();
        }
    }

    fn find_place(&self, scope: &Scope<'_>, symbol: &Symbol<'_>, owner: Option<ScopeId>) -> Place {
        let name = &symbol.name;
        let Some(owner) = owner.map(|owner| self.get(owner)) else {
            return if symbol.flags & GLOBAL != 0 {
                Place::Global
            } else {
                scope.place_without_variable()
            };
        };
        if owner.function == scope.function {
            let register = owner.registers.get(name).copied().unwrap_or_default();
            return if owner.captured.contains(name) {
                Place::Cell(register)
            } else {
                Place::Local(register)
            };
        }
        let registers = &self.get(scope.function).free_registers;
        let register = registers.get(name).copied().unwrap_or_default();
        if scope.kind == ScopeKind::Class {
            Place::ClassFree(register)
        } else {
            Place::Cell(register)
        }
    }

    /// Returns the register with the cell of a variable that an inner function uses.
    fn cell(&self, mut id: ScopeId, name: &str) -> u16 {
        loop {
            let scope = self.get(id);
            if let Some(&register) = scope.registers.get(name) {
                return register;
            }
            if scope.function == id {
                return scope.free_registers.get(name).copied().unwrap_or_default();
            }
            id = scope.parent;
        }
    }
}

/// Numbers the names, starting with `first`.
fn registers<'names, 'ast: 'names>(
    source: &Source<'_>,
    scope: &Scope<'_>,
    first: usize,
    names: impl IntoIterator<Item = &'names Cow<'ast, str>>,
) -> Result<HashMap<Cow<'ast, str>, u16>, CompileError> {
    let mut registers = HashMap::new();
    for (index, name) in names.into_iter().enumerate() {
        let register = u16::try_from(first.saturating_add(index))
            .map_err(|_| too_many_registers(source, scope.position))?;
        registers.insert(name.clone(), register);
    }
    Ok(registers)
}

pub fn too_many_registers(source: &Source<'_>, position: TextSize) -> CompileError {
    source.unsupported(position, "a function that needs more than 65,535 registers")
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
    /// The comprehension whose target this is in, and the flags for its variables.
    iteration_target: Option<(ScopeId, u16)>,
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
        let target = self.iteration_target.filter(|&(target, _)| target == id);
        if let Some((_, iteration)) = target {
            flags |= iteration;
            if old & BOUND != 0 {
                // An earlier `for` of the comprehension has already set it.
                flags &= !LATE;
            }
        }
        symbol.flags |= flags;
        if flags & (GLOBAL | NONLOCAL) != 0 && id == self.current {
            symbol.declaration.get_or_insert(position);
        }
        let is_rebound = target.is_some() && symbol.flags & (GLOBAL | NONLOCAL) != 0;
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
        let Some((first, others)) = generators.split_first() else {
            return;
        };
        // This one belongs to the scope outside.
        self.iterable(&first.iter);
        self.enter(kind, name, node, |inner| {
            if kind == ScopeKind::Generator {
                inner.add(FIRST_ITERATOR, node.start(), PARAMETER);
            }
            let is_late = !assigns_only_names(&first.target);
            inner.iteration_target(&first.target, is_late);
            first.ifs.iter().for_each(|test| inner.visit_expr(test));
            for generator in others {
                inner.iteration_target(&generator.target, true);
                inner.iterable(&generator.iter);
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

    fn iteration_target(&mut self, target: &'ast Expr, is_late: bool) {
        let flags = if is_late { ITERATION | LATE } else { ITERATION };
        let outside = self.iteration_target.replace((self.current, flags));
        self.visit_expr(target);
        self.iteration_target = outside;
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

/// Returns true if nothing in the target of a `for` can read a variable.
fn assigns_only_names(target: &Expr) -> bool {
    match target {
        Expr::Tuple(tuple) => tuple.elts.iter().all(Expr::is_name_expr),
        _ => target.is_name_expr(),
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
        let name = match pattern {
            Pattern::MatchStar(node) => &node.name,
            Pattern::MatchAs(node) => &node.name,
            Pattern::MatchMapping(node) => &node.rest,
            _ => return,
        };
        if let Some(name) = name {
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
