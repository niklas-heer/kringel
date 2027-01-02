//! Finds out what every name in a file means, before anything is compiled.
//!
//! This follows `symtable.c` of `CPython`. A first walk collects what each scope
//! does with its names. Only then is it known which functions share a variable.
//! The walk visits the parts of a statement in the order of `CPython`, because
//! that decides which of two errors is reported.

mod collect;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use ruff_python_ast::{Parameters, Stmt};
use ruff_text_size::{Ranged, TextRange, TextSize};

use crate::{CompileError, Source};
pub use collect::capture;
use collect::collect;

/// The parameter of a class body.
const NAMESPACE: &str = ".namespace";
/// What a class body sets to `True` while one of its comprehensions runs. `vars()` and
/// `dir()` see from this that the namespace does not have all variables.
const COMPREHENSION: &str = ".comprehension";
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
    pub generator: bool,
    pub coroutine: bool,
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
    /// In a class body with comprehensions, the register of [`COMPREHENSION`].
    pub marker: Option<u16>,
    /// A call before a later loop target can inspect it through an alias of eval.
    has_call: bool,
    /// What `del` and the end of `except E as x` unset, and where. Sorted by position.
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
            generator: kind == ScopeKind::Generator,
            coroutine: false,
            name,
            signature: Signature::default(),
            parent: ScopeId::MODULE,
            function: ScopeId::MODULE,
            locals: Vec::new(),
            free: BTreeSet::new(),
            closure: Vec::new(),
            preparations: Vec::new(),
            marker: None,
            has_call: false,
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

    pub fn local_registers(&self) -> impl Iterator<Item = u16> {
        self.registers.values().copied()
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
        let mut scopes = collect(source, body)?;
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
            let is_comprehension = scope.kind == ScopeKind::Comprehension;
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
            let owner = self.get(function);
            if is_comprehension && owner.kind == ScopeKind::Class && owner.marker.is_none() {
                let register = u16::try_from(owner.locals.len())
                    .map_err(|_| too_many_registers(source, owner.position))?;
                let owner = self.get_mut(function);
                owner.marker = Some(register);
                owner.locals.push(Cow::Borrowed(COMPREHENSION));
            }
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
