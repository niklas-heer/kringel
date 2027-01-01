//! The names that `CPython` always has and Kringel does not have yet.
//!
//! The compiler rejects them if a file never assigns them. Otherwise only the
//! engine knows if the assignment has already run. So both use this list.

/// Returns true for a name that every program can read in `CPython` but not in
/// Kringel yet.
#[must_use]
pub fn is_missing_built_in(name: &str) -> bool {
    MISSING_BUILT_INS.binary_search(&name).is_ok()
}

/// The names in `builtins` of `CPython` 3.12 and those that it sets in a script,
/// without the ones that Kringel has. Sorted.
const MISSING_BUILT_INS: &[&str] = &[
    "BaseExceptionGroup",
    "BlockingIOError",
    "BytesWarning",
    "ChildProcessError",
    "ConnectionAbortedError",
    "ConnectionRefusedError",
    "ConnectionResetError",
    "DeprecationWarning",
    "EncodingWarning",
    "EnvironmentError",
    "ExceptionGroup",
    "FileExistsError",
    "FileNotFoundError",
    "FutureWarning",
    "IOError",
    "ImportWarning",
    "IndentationError",
    "InterruptedError",
    "IsADirectoryError",
    "NotADirectoryError",
    "PendingDeprecationWarning",
    "PermissionError",
    "ProcessLookupError",
    "ReferenceError",
    "ResourceWarning",
    "RuntimeWarning",
    "SyntaxError",
    "SyntaxWarning",
    "SystemError",
    "TabError",
    "TimeoutError",
    "UnicodeTranslateError",
    "UnicodeWarning",
    "UserWarning",
    "Warning",
    "__annotations__",
    "__build_class__",
    "__builtins__",
    "__cached__",
    "__debug__",
    "__file__",
    "__import__",
    "__loader__",
    "__package__",
    "__spec__",
    "aiter",
    "anext",
    "breakpoint",
    "bytearray",
    "compile",
    "complex",
    "copyright",
    "credits",
    "eval",
    "exec",
    "exit",
    "globals",
    "help",
    "input",
    "license",
    "locals",
    "memoryview",
    "open",
    "quit",
];

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn the_names_are_sorted() {
        assert!(MISSING_BUILT_INS.is_sorted());
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn the_names_are_those_of_cpython() {
        const SCRIPT: &str = "
import builtins
names = set(dir(builtins)) | set(globals()) | {'__file__', '__cached__'}
here = '''
    None True False __doc__ __name__ builtins
    Ellipsis NotImplemented abs all any ascii bin bool bytes callable chr classmethod
    delattr dict dir divmod enumerate filter float format frozenset getattr hasattr hash hex
    id int isinstance issubclass iter len list map max min next object oct ord pow print
    property range repr reversed round set setattr slice sorted staticmethod str sum super
    tuple type vars zip
    ArithmeticError AssertionError AttributeError BaseException BrokenPipeError
    BufferError EOFError Exception FloatingPointError GeneratorExit
    ImportError IndexError KeyError KeyboardInterrupt LookupError
    MemoryError ModuleNotFoundError NameError NotImplementedError OSError
    OverflowError RecursionError RuntimeError StopAsyncIteration StopIteration
    SystemExit TypeError UnboundLocalError UnicodeDecodeError UnicodeEncodeError
    UnicodeError ValueError ZeroDivisionError ConnectionError
'''
print(*sorted(names - set(here.split())))
";
        let output = Command::new("python3.12")
            .args(["-I", "-c", SCRIPT])
            .output()
            .expect("this test needs python3.12");
        assert!(output.status.success());
        let names = String::from_utf8(output.stdout).unwrap();
        let names: Vec<&str> = names.split_whitespace().collect();
        assert_eq!(names, MISSING_BUILT_INS);
    }
}
