//! Python exceptions, and how a program ends early.

use std::error::Error;
use std::fmt;
use std::{
    cell::RefCell,
    collections::HashSet,
    sync::{Arc, Weak},
};

use crate::heap::{ExceptionObject, Interrupt, Traceback, TypeId};
use crate::value::Value;
use crate::vm::Vm;

/// Keep the public kind, type ID, name and Python base together. The heap and
/// the type table expand the same list in the same order.
macro_rules! exceptions {
    ($callback:ident! { $($args:tt)* }) => {
        $callback! {
            [$($args)*]
            ArithmeticError = ARITHMETIC_ERROR : EXCEPTION,
            AssertionError = ASSERTION_ERROR : EXCEPTION,
            AttributeError = ATTRIBUTE_ERROR : EXCEPTION,
            BaseException = BASE_EXCEPTION : OBJECT,
            BrokenPipeError = BROKEN_PIPE_ERROR : CONNECTION_ERROR,
            BufferError = BUFFER_ERROR : EXCEPTION,
            ConnectionError = CONNECTION_ERROR : OS_ERROR,
            EOFError = EOF_ERROR : EXCEPTION,
            Exception = EXCEPTION : BASE_EXCEPTION,
            FloatingPointError = FLOATING_POINT_ERROR : ARITHMETIC_ERROR,
            GeneratorExit = GENERATOR_EXIT : BASE_EXCEPTION,
            ImportError = IMPORT_ERROR : EXCEPTION,
            IndentationError = INDENTATION_ERROR : SYNTAX_ERROR,
            IndexError = INDEX_ERROR : LOOKUP_ERROR,
            KeyError = KEY_ERROR : LOOKUP_ERROR,
            KeyboardInterrupt = KEYBOARD_INTERRUPT : BASE_EXCEPTION,
            LookupError = LOOKUP_ERROR : EXCEPTION,
            MemoryError = MEMORY_ERROR : EXCEPTION,
            ModuleNotFoundError = MODULE_NOT_FOUND_ERROR : IMPORT_ERROR,
            NameError = NAME_ERROR : EXCEPTION,
            NotImplementedError = NOT_IMPLEMENTED_ERROR : RUNTIME_ERROR,
            OSError = OS_ERROR : EXCEPTION,
            OverflowError = OVERFLOW_ERROR : ARITHMETIC_ERROR,
            RecursionError = RECURSION_ERROR : RUNTIME_ERROR,
            RuntimeError = RUNTIME_ERROR : EXCEPTION,
            StopAsyncIteration = STOP_ASYNC_ITERATION : EXCEPTION,
            StopIteration = STOP_ITERATION : EXCEPTION,
            SyntaxError = SYNTAX_ERROR : EXCEPTION,
            SystemExit = SYSTEM_EXIT : BASE_EXCEPTION,
            TabError = TAB_ERROR : INDENTATION_ERROR,
            TypeError = TYPE_ERROR : EXCEPTION,
            UnboundLocalError = UNBOUND_LOCAL_ERROR : NAME_ERROR,
            UnicodeDecodeError = UNICODE_DECODE_ERROR : UNICODE_ERROR,
            UnicodeEncodeError = UNICODE_ENCODE_ERROR : UNICODE_ERROR,
            UnicodeError = UNICODE_ERROR : VALUE_ERROR,
            ValueError = VALUE_ERROR : EXCEPTION,
            ZeroDivisionError = ZERO_DIVISION_ERROR : ARITHMETIC_ERROR,
        }
    };
}
pub(crate) use exceptions;

macro_rules! error_kinds {
    ([] $($name:ident = $id:ident : $parent:ident,)+) => {
        /// Built-in exception types known to Kringel.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorKind { $($name,)+ }

        impl ErrorKind {
            pub(crate) const ALL: &[Self] = &[$(Self::$name,)+];

            #[must_use]
            pub const fn class_name(self) -> &'static str {
                match self { $(Self::$name => stringify!($name),)+ }
            }

            pub(crate) const fn type_id(self) -> TypeId {
                match self { $(Self::$name => TypeId::$id,)+ }
            }

            pub(crate) const fn from_type(id: TypeId) -> Option<Self> {
                match id { $(TypeId::$id => Some(Self::$name),)+ _ => None }
            }
        }
    };
}
exceptions!(error_kinds! {});

/// A resource bound set by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The engine cannot retain another distinct program.
    Programs,
    /// A host entry used all its execution steps.
    Steps,
    /// A reservation would exceed the storage budget of this engine.
    Memory,
}

/// Why a program did not run to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The program raised an exception and did not handle it.
    Python(PythonError),
    /// A [`StopHandle`](crate::StopHandle) stopped the program.
    Stopped,
    /// The engine reached a host limit.
    Limit(Limit),
}

impl fmt::Display for RunError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Python(error) => error.fmt(formatter),
            Self::Stopped => write!(formatter, "the program was stopped"),
            Self::Limit(Limit::Memory) => {
                formatter.write_str("the engine reached its memory limit")
            }
            Self::Limit(Limit::Steps) => formatter.write_str("the engine reached its step limit"),
            Self::Limit(Limit::Programs) => {
                formatter.write_str("the engine reached its program limit")
            }
        }
    }
}

impl Error for RunError {}

/// A Python exception that a program did not handle.
///
/// It displays like in `CPython`, without the source lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonError {
    pub type_name: String,
    /// Only exact built-in exceptions have a kind.
    pub kind: Option<ErrorKind>,
    pub message: String,
    /// The calls that led to the error. The outermost one comes first.
    pub traceback: Vec<TraceEntry>,
    /// Visible predecessors, starting with the immediate cause or context.
    pub chain: Vec<ChainedError>,
}

/// How an earlier error led to the one that followed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainLink {
    Cause,
    Context,
}

/// An earlier exception in an uncaught error's visible chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainedError {
    pub link: ChainLink,
    pub type_name: String,
    pub kind: Option<ErrorKind>,
    pub message: String,
    pub traceback: Vec<TraceEntry>,
}

/// One running function in a traceback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEntry {
    pub file: String,
    pub line: u32,
    pub function: String,
}

/// Equal lines after this many are only counted.
const MAX_EQUAL_LINES: usize = 3;

impl fmt::Display for PythonError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for error in self.chain.iter().rev() {
            display_error(
                formatter,
                &error.type_name,
                &error.message,
                &error.traceback,
            )?;
            let explanation = match error.link {
                ChainLink::Cause => {
                    "The above exception was the direct cause of the following exception:"
                }
                ChainLink::Context => {
                    "During handling of the above exception, another exception occurred:"
                }
            };
            write!(formatter, "\n\n{explanation}\n\n")?;
        }
        display_error(formatter, &self.type_name, &self.message, &self.traceback)
    }
}

fn display_error(
    formatter: &mut fmt::Formatter<'_>,
    name: &str,
    message: &str,
    traceback: &[TraceEntry],
) -> fmt::Result {
    writeln!(formatter, "Traceback (most recent call last):")?;
    for equal in traceback.chunk_by(|left, right| left == right) {
        for entry in equal.iter().take(MAX_EQUAL_LINES) {
            writeln!(formatter, "{entry}")?;
        }
        let more = equal.len().saturating_sub(MAX_EQUAL_LINES);
        if more > 0 {
            let times = if more == 1 { "time" } else { "times" };
            writeln!(formatter, "  [Previous line repeated {more} more {times}]")?;
        }
    }
    formatter.write_str(name)?;
    if !message.is_empty() {
        write!(formatter, ": {message}")?;
    }
    Ok(())
}

impl Error for PythonError {}

impl fmt::Display for TraceEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            file,
            line,
            function,
        } = self;
        write!(formatter, "  File \"{file}\", line {line}, in {function}")
    }
}

/// Why Rust code ends early. It passes through built-in code like any error.
///
/// Built-in code creates errors with the functions below and asks with [`Vm::is_error`].
/// It does not need to look inside.
//
// The box makes a `Result<Value, Raised>` fit into two processor registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Raised {
    /// A Python exception on its way to the code that handles it. The traceback includes
    /// the frame that caught it.
    Error(Box<Failure>),
    /// Somebody wants to stop the program. Never treat this like an exception that the
    /// program can handle.
    Stopped,
}

impl Raised {
    #[cold]
    #[inline(never)]
    fn error(kind: ErrorKind, message: String) -> Self {
        Self::Error(Box::new(Failure::Native(kind, message)))
    }

    #[cold]
    #[inline(never)]
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self::error(kind, message.into())
    }

    #[cold]
    #[inline(never)]
    pub fn type_error(message: impl Into<String>) -> Self {
        Self::error(ErrorKind::TypeError, message.into())
    }

    #[cold]
    #[inline(never)]
    pub fn value_error(message: impl Into<String>) -> Self {
        Self::error(ErrorKind::ValueError, message.into())
    }

    #[cold]
    #[inline(never)]
    pub fn attribute_error(message: impl Into<String>) -> Self {
        Self::error(ErrorKind::AttributeError, message.into())
    }

    #[cold]
    pub(crate) fn key_error(vm: &Vm, key: Value) -> Self {
        vm.structured_error(ErrorKind::KeyError, &[key], |_| {})
    }

    /// `CPython` gives this error no message either.
    #[cold]
    #[inline(never)]
    pub fn memory_error() -> Self {
        Self::error(ErrorKind::MemoryError, String::new())
    }

    #[cold]
    #[inline(never)]
    pub fn recursion_error() -> Self {
        Self::recursion_error_in("")
    }

    /// Like [`Raised::recursion_error`], with a `CPython` suffix such as `" in comparison"`.
    #[cold]
    #[inline(never)]
    pub fn recursion_error_in(context: &str) -> Self {
        let mut message = String::from("maximum recursion depth exceeded");
        message.push_str(context);
        Self::error(ErrorKind::RecursionError, message)
    }

    /// The error for something that Python has and Kringel does not have yet.
    #[cold]
    #[inline(never)]
    pub fn not_supported(feature: &str) -> Self {
        Self::error(
            ErrorKind::NotImplementedError,
            format!("{feature} is not supported yet"),
        )
    }

    /// The error for a register that was never set. The compiler never creates a program
    /// that leads to it, but a damaged file can.
    #[cold]
    #[inline(never)]
    pub fn unset() -> Self {
        Self::type_error("a value of type 'unset' cannot be used")
    }
}

/// A live error has a strong token. Only the owning engine can turn it back
/// into a value, even if a different heap later reuses the same address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootedException {
    token: Arc<()>,
    value: Value,
}

#[derive(Default)]
pub struct ErrorRoots(RefCell<Vec<(Weak<()>, Value)>>);

impl ErrorRoots {
    const TOKEN_BYTES: usize = size_of::<[usize; 2]>();

    fn insert(&self, account: &Interrupt, value: Value) -> Result<RootedException, Raised> {
        Self::register(&mut self.0.borrow_mut(), account, value)
    }

    fn register(
        roots: &mut Vec<(Weak<()>, Value)>,
        account: &Interrupt,
        value: Value,
    ) -> Result<RootedException, Raised> {
        if roots.len() == roots.capacity() {
            Self::discard_dead(roots, Some(account));
            account.reserve_storage(roots, 1)?;
        }
        account.charge_memory(Self::TOKEN_BYTES)?;
        let token = Arc::new(());
        roots.push((Arc::downgrade(&token), value));
        Ok(RootedException { token, value })
    }

    fn discard_dead(roots: &mut Vec<(Weak<()>, Value)>, account: Option<&Interrupt>) {
        let before = roots.len();
        roots.retain(|(weak, _)| weak.strong_count() != 0);
        if let Some(account) = account {
            account.release_memory(
                before
                    .saturating_sub(roots.len())
                    .saturating_mul(Self::TOKEN_BYTES),
            );
        }
    }

    pub(crate) fn reclaim(&mut self, account: Option<&Interrupt>) {
        Self::discard_dead(self.0.get_mut(), account);
    }

    fn contains(&self, root: &RootedException) -> bool {
        self.0
            .borrow()
            .iter()
            .rev()
            .any(|(token, _)| token.as_ptr() == Arc::as_ptr(&root.token))
    }

    pub(crate) fn live(&mut self) -> impl Iterator<Item = Value> {
        self.0.get_mut().iter().map(|&(_, value)| value)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// Native errors have no context yet. Objects already received theirs at
/// the raise site. Forwarding through another Rust call must preserve it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Native(ErrorKind, String),
    Object(RootedException),
}

const _: () = assert!(size_of::<Result<Value, Raised>>() == 16);

impl Vm {
    pub fn is_error(&self, raised: &Raised, kind: ErrorKind) -> bool {
        let Raised::Error(failure) = raised else {
            return false;
        };
        let id = match &**failure {
            Failure::Native(kind, _) => kind.type_id(),
            Failure::Object(root) if self.interpreter.error_roots.contains(root) => {
                self.type_of(root.value)
            }
            Failure::Object(_) => return false,
        };
        self.is_subclass(id, kind.type_id())
    }

    /// Propagate an existing exception without assigning a new context.
    #[cold]
    pub fn raise_object(&mut self, exc: Value) -> Raised {
        if self.heap.get::<ExceptionObject>(exc).is_none() {
            return Raised::type_error("exceptions must derive from BaseException");
        }
        match ErrorRoots::register(
            self.interpreter.error_roots.0.get_mut(),
            &self.interrupt,
            exc,
        ) {
            Ok(root) => Raised::Error(Box::new(Failure::Object(root))),
            Err(error) => error,
        }
    }

    fn root_error(&self, exc: Value) -> Raised {
        match self.interpreter.error_roots.insert(&self.interrupt, exc) {
            Ok(root) => Raised::Error(Box::new(Failure::Object(root))),
            Err(error) => error,
        }
    }

    pub(crate) fn active_error(&self) -> Value {
        self.interpreter
            .handled
            .iter()
            .rev()
            .copied()
            .find(|&v| v != Value::NONE)
            .unwrap_or(Value::NONE)
    }

    /// Attach the current context at a new explicit raise. Cut a back edge
    /// if this instance was already in the active context chain.
    pub fn attach_context(&mut self, exc: Value) {
        let active = self.active_error();
        if exc == active || active == Value::NONE {
            return;
        }
        let mut seen = HashSet::new();
        let mut cursor = active;
        while seen.insert(cursor.raw_addr()) {
            let Some(link) = self.heap.get_mut::<ExceptionObject>(cursor) else {
                break;
            };
            if link.context == exc {
                link.context = Value::NONE;
                break;
            }
            cursor = link.context;
        }
        if let Some(object) = self.heap.get_mut::<ExceptionObject>(exc) {
            object.context = active;
        }
    }

    /// The caller must put this value in a traced slot before any callback.
    #[cold]
    pub fn materialize(&mut self, error: Raised) -> Result<Value, Raised> {
        let Raised::Error(failure) = error else {
            return Err(Raised::Stopped);
        };
        match *failure {
            Failure::Native(kind, message) => {
                let args = if message.is_empty()
                    && matches!(kind, ErrorKind::StopIteration | ErrorKind::MemoryError)
                {
                    self.heap.alloc_tuple(&[])?
                } else {
                    self.heap.alloc_tuple(&[self.heap.alloc_str(&message)?])?
                };
                let mut object = ExceptionObject::new(args);
                if matches!(
                    kind,
                    ErrorKind::SyntaxError | ErrorKind::IndentationError | ErrorKind::TabError
                ) && let Some(&[message]) = self.tuple(args)
                {
                    object.value = message;
                }
                let value = self.try_alloc_as(object, kind.type_id())?;
                self.attach_context(value);
                Ok(value)
            }
            Failure::Object(root) if self.interpreter.error_roots.contains(&root) => Ok(root.value),
            Failure::Object(_) => Err(Raised::type_error("exception belongs to another engine")),
        }
    }

    /// Structured native failures already own Python arguments. These
    /// constructors can also run while borrowing immutable text from the heap.
    #[cold]
    pub fn structured_error(
        &self,
        kind: ErrorKind,
        arguments: &[Value],
        fill: impl FnOnce(&mut ExceptionObject),
    ) -> Raised {
        let args = match self.heap.alloc_tuple(arguments) {
            Ok(args) => args,
            Err(error) => return error,
        };
        let mut object = ExceptionObject::new(args);
        fill(&mut object);
        object.context = self.active_error();
        match self.try_alloc_as(object, kind.type_id()) {
            Ok(value) => self.root_error(value),
            Err(error) => error,
        }
    }

    #[cold]
    pub fn lookup_error(&self, name: &str, object: Option<Value>, message: &str) -> Raised {
        let kind = if object.is_some() {
            ErrorKind::AttributeError
        } else {
            ErrorKind::NameError
        };
        let name = match self.heap.alloc_str(name) {
            Ok(name) => name,
            Err(error) => return error,
        };
        let message = match self.heap.alloc_str(message) {
            Ok(message) => message,
            Err(error) => return error,
        };
        self.structured_error(kind, &[message], |exc| {
            exc.name = name;
            exc.obj = object.unwrap_or(Value::NONE);
            exc.has_lookup_details = true;
        })
    }

    fn stop_reason(&self) -> RunError {
        if self.idle_memory_denial() {
            RunError::Limit(Limit::Memory)
        } else {
            RunError::Stopped
        }
    }

    #[cold]
    pub(crate) fn run_error(&mut self, error: Raised) -> RunError {
        if self.interrupt.memory_denied() {
            return self.stop_reason();
        }
        let mut value = match self.materialize(error) {
            Ok(value) => value,
            Err(Raised::Stopped) => return self.stop_reason(),
            Err(Raised::Error(failure)) => {
                // Allocation failed while constructing the exception, or a
                // caller passed a token from another engine. Do not retry.
                let Failure::Native(kind, message) = *failure else {
                    return RunError::Stopped;
                };
                return RunError::Python(PythonError {
                    type_name: kind.class_name().to_owned(),
                    kind: Some(kind),
                    message,
                    traceback: vec![],
                    chain: vec![],
                });
            }
        };
        let mut seen = HashSet::new();
        let mut chain = Vec::new();
        let mut link = ChainLink::Context;
        // A custom __str__ can remove links, replace tracebacks or invoke
        // another interpreter loop. Snapshot and root the whole visible chain first.
        let mut roots = Vec::new();
        while seen.insert(value.raw_addr()) {
            let Some(exc) = self.heap.get::<ExceptionObject>(value) else {
                break;
            };
            let Ok(root) = self.interpreter.error_roots.insert(&self.interrupt, value) else {
                return self.stop_reason();
            };
            roots.push(root);
            chain.push(ChainedError {
                link,
                type_name: self.type_name(value).to_owned(),
                kind: ErrorKind::from_type(self.type_of(value)),
                message: String::new(),
                traceback: self.trace_entries(exc.traceback),
            });
            if exc.cause != Value::NONE {
                link = ChainLink::Cause;
                value = exc.cause;
            } else if !exc.suppress_context && exc.context != Value::NONE {
                link = ChainLink::Context;
                value = exc.context;
            } else {
                break;
            }
        }
        for (detail, root) in chain.iter_mut().zip(&roots).rev() {
            if self.interrupt().is_stop_requested() {
                detail.message = self.stopped_message(root.value);
                continue;
            }
            let text = match self.str_in_registers(root.value) {
                Ok(value) => self.heap.str(value).map_or("", |s| s.as_str()),
                Err(Raised::Stopped) => return self.stop_reason(),
                Err(Raised::Error(_)) => "<exception str() failed>",
            };
            text.clone_into(&mut detail.message);
        }
        let ChainedError {
            type_name,
            kind,
            message,
            traceback,
            ..
        } = chain.remove(0);
        RunError::Python(PythonError {
            type_name,
            kind,
            message,
            traceback,
            chain,
        })
    }

    /// Preserve stored text, including failed writes, without invoking
    /// __str__ or __repr__ on the exception or any of its arguments.
    fn stopped_message(&self, value: Value) -> String {
        if let Some(exc) = self.heap.get::<ExceptionObject>(value) {
            if let Some(errno) = exc.errno.as_small_int()
                && let Some(message) = self.heap.str(exc.strerror)
            {
                return format!("[Errno {errno}] {}", message.as_str());
            }
            match self.tuple(exc.args) {
                Some([]) => return String::new(),
                Some(&[arg]) => {
                    if let Some(text) = self.heap.str(arg) {
                        return text.as_str().to_owned();
                    }
                }
                _ => {}
            }
        }
        "<exception formatting stopped>".to_owned()
    }

    fn trace_entries(&self, mut value: Value) -> Vec<TraceEntry> {
        let mut entries = Vec::new();
        while let Some(tb) = self.heap.get::<Traceback>(value) {
            entries.push(self.interpreter.trace_entry(tb));
            value = tb.next;
        }
        entries
    }
}

#[cfg(test)]
impl Raised {
    /// Low-level tests with a standalone heap have no VM to inspect objects.
    pub(crate) fn native(&self) -> (ErrorKind, &str) {
        if let Self::Error(error) = self
            && let Failure::Native(kind, message) = &**error
        {
            return (*kind, message);
        }
        panic!("expected a native error, got {self:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(lines: &[u32], message: &str) -> String {
        let entry = |&line| TraceEntry {
            file: "app.py".to_owned(),
            line,
            function: "f".to_owned(),
        };
        let error = PythonError {
            type_name: "ValueError".to_owned(),
            kind: Some(ErrorKind::ValueError),
            message: message.to_owned(),
            traceback: lines.iter().map(entry).collect(),
            chain: vec![],
        };
        error.to_string()
    }

    #[test]
    fn three_equal_lines_are_not_shortened() {
        let line = "  File \"app.py\", line 1, in f\n";
        assert_eq!(
            error(&[1, 1, 1], "text"),
            format!("Traceback (most recent call last):\n{line}{line}{line}ValueError: text")
        );
    }

    #[test]
    fn each_group_of_equal_lines_is_shortened() {
        let text = error(&[1, 1, 1, 1, 2, 1, 1, 1, 1, 1], "text");
        assert_eq!(text.matches("line 1").count(), 6);
        assert!(text.contains("[Previous line repeated 1 more time]\n  File \"app.py\", line 2"));
        assert!(text.ends_with("[Previous line repeated 2 more times]\nValueError: text"));
    }

    #[test]
    fn an_empty_message_shows_only_the_class() {
        assert_eq!(
            error(&[], ""),
            "Traceback (most recent call last):\nValueError"
        );
    }
}
