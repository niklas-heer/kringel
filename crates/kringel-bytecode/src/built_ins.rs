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
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "BaseException",
    "BaseExceptionGroup",
    "BlockingIOError",
    "BrokenPipeError",
    "BufferError",
    "BytesWarning",
    "ChildProcessError",
    "ConnectionAbortedError",
    "ConnectionError",
    "ConnectionRefusedError",
    "ConnectionResetError",
    "DeprecationWarning",
    "EOFError",
    "EncodingWarning",
    "EnvironmentError",
    "Exception",
    "ExceptionGroup",
    "FileExistsError",
    "FileNotFoundError",
    "FloatingPointError",
    "FutureWarning",
    "GeneratorExit",
    "IOError",
    "ImportError",
    "ImportWarning",
    "IndentationError",
    "IndexError",
    "InterruptedError",
    "IsADirectoryError",
    "KeyError",
    "KeyboardInterrupt",
    "LookupError",
    "MemoryError",
    "ModuleNotFoundError",
    "NameError",
    "NotADirectoryError",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "PendingDeprecationWarning",
    "PermissionError",
    "ProcessLookupError",
    "RecursionError",
    "ReferenceError",
    "ResourceWarning",
    "RuntimeError",
    "RuntimeWarning",
    "StopAsyncIteration",
    "StopIteration",
    "SyntaxError",
    "SyntaxWarning",
    "SystemError",
    "SystemExit",
    "TabError",
    "TimeoutError",
    "TypeError",
    "UnboundLocalError",
    "UnicodeDecodeError",
    "UnicodeEncodeError",
    "UnicodeError",
    "UnicodeTranslateError",
    "UnicodeWarning",
    "UserWarning",
    "ValueError",
    "Warning",
    "ZeroDivisionError",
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
    "abs",
    "aiter",
    "all",
    "anext",
    "any",
    "ascii",
    "bin",
    "breakpoint",
    "bytearray",
    "chr",
    "compile",
    "complex",
    "copyright",
    "credits",
    "delattr",
    "dir",
    "divmod",
    "eval",
    "exec",
    "exit",
    "format",
    "getattr",
    "globals",
    "hasattr",
    "help",
    "hex",
    "id",
    "input",
    "issubclass",
    "license",
    "locals",
    "max",
    "memoryview",
    "min",
    "oct",
    "open",
    "ord",
    "pow",
    "quit",
    "round",
    "setattr",
    "sum",
    "vars",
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
    Ellipsis NotImplemented bool bytes callable classmethod dict enumerate filter float
    frozenset hash int isinstance iter len list map next object print property range repr
    reversed set slice sorted staticmethod str super tuple type zip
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
