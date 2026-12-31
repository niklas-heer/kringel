//! Deeply nested source must give an error and never crash the process.

#![allow(
    clippy::unwrap_used,
    reason = "clippy.toml allows this in test functions, but not in their helpers"
)]

use std::fmt::Write;
use std::thread;

use kringel_compiler::{CompileError, CompileErrorKind, compile};

/// Compiles on a thread with a small stack.
fn error(source: &str) -> Option<CompileError> {
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn_scoped(scope, || compile(source, "app.py").err())
            .unwrap()
            .join()
            .unwrap()
    })
}

fn assert_too_deep(source: &str) {
    let error = error(source).unwrap();
    assert_eq!(
        (error.kind, error.message.as_str()),
        (
            CompileErrorKind::Unsupported,
            "expression is too deeply nested"
        )
    );
}

fn nested_ifs(depth: usize) -> String {
    let mut source = String::new();
    for indent in 0..depth {
        writeln!(source, "{:indent$}if 1:", "").unwrap();
    }
    writeln!(source, "{:depth$}pass", "").unwrap();
    source
}

#[test]
fn deep_nesting_is_an_error() {
    for part in [
        "(",
        "not ",
        "+1",
        "**1",
        "lambda:",
        "lambda a,b:",
        "1 if 1 else ",
        ".a",
    ] {
        let repeated = part.repeat(200_000);
        for source in [format!("{repeated}1"), format!("x{repeated}")] {
            assert!(error(&source).is_some(), "{part}");
        }
    }
}

#[test]
fn brackets_have_the_limit_of_cpython() {
    let brackets = |depth| format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
    assert_eq!(error(&brackets(150)), None);
    assert_eq!(error(&brackets(200)), None);
    let error = error(&format!("\n{}", brackets(201))).unwrap();
    assert_eq!(
        error.to_string(),
        "  File \"app.py\", line 2\nSyntaxError: too many nested parentheses"
    );
}

#[test]
fn indentation_has_the_limit_of_cpython() {
    assert_eq!(error(&nested_ifs(99)), None);
    for depth in [100, 101] {
        let error = error(&nested_ifs(depth)).unwrap();
        assert_eq!(
            error.to_string(),
            "  File \"app.py\", line 101\nIndentationError: too many levels of indentation"
        );
    }
}

#[test]
fn long_flat_code_is_not_nested() {
    let arguments = "-1,".repeat(10_000);
    assert_eq!(error(&format!("print({arguments})")), None);
    assert_eq!(error(&"x = 1 + 1; y = -1\n".repeat(10_000)), None);
    assert_eq!(
        error(&format!("if 1: pass\n{}", "elif 1: pass\n".repeat(10_000))),
        None
    );
    let lines = "-1,\n# comment\n\n".repeat(10_000);
    assert_eq!(error(&format!("print({lines})")), None);
}

#[test]
fn nesting_adds_up_over_brackets() {
    let part = format!("{}(", "-".repeat(90));
    let source = |depth: usize| format!("{}1{}", part.repeat(depth), ")".repeat(depth));
    assert_eq!(error(&source(10)), None);
    assert_too_deep(&source(11));
}

#[test]
fn a_line_end_in_brackets_does_not_hide_nesting() {
    assert_too_deep(&format!("({}1)", "1 +\n".repeat(200_000)));
}

/// `yield` takes everything after it, including commas.
#[test]
fn a_comma_does_not_hide_nesting() {
    assert_too_deep(&"lambda a, b: ".repeat(200_000));
    assert_too_deep(&"yield 1, ".repeat(200_000));
}

/// Ruff looks for the colon of a `lambda` in the next statements.
#[test]
fn a_lambda_without_a_colon_is_an_error() {
    for end in [";", "\n"] {
        let error = error(&format!("lambda {end}").repeat(200_000)).unwrap();
        assert_eq!(
            error.to_string(),
            "  File \"app.py\", line 1\nSyntaxError: invalid syntax"
        );
    }
}

/// After an error in brackets, Ruff reads the next lines like normal code. It
/// then finds blocks where the nesting check saw only a long expression.
#[test]
fn error_recovery_cannot_reach_deep_blocks() {
    let mut source = "f(\n".to_owned();
    for indent in 1..5_000 {
        writeln!(source, "{:indent$}for a, in b:", "").unwrap();
    }
    assert_too_deep(&source);
}

/// These come close to every limit at once and must fit into the stack.
#[test]
fn the_deepest_accepted_source_fits_into_the_stack() {
    let blocks = nested_ifs(99);
    let indent = " ".repeat(99);
    for start in ["-", "not ", "2 ** ", "1 if 1 else ", "1 + "] {
        let source = format!("{blocks}{indent}{}1\n", start.repeat(490));
        assert_eq!(error(&source), None, "{start}");
    }
    let brackets = format!("{indent}{}1{}", "1+1*-(".repeat(200), ")".repeat(200));
    assert_eq!(error(&format!("{blocks}{brackets}\n")), None);

    let mut source = "f(\n".to_owned();
    for indent in 1..=1_000 {
        writeln!(source, "{:indent$}for a, in b:", "").unwrap();
    }
    source.push_str(&" ".repeat(1_000));
    source.push_str(&"-(".repeat(190));
    assert_eq!(error(&source).unwrap().kind, CompileErrorKind::Syntax);
}

/// Ruff reads the last quotes as the end of the f-string and then finds the
/// brackets after them.
#[test]
fn an_open_string_cannot_hide_nesting() {
    for quotes in ["\"\"\"", "'''"] {
        let source = format!("f{quotes}{{{quotes}\n{}", "(".repeat(200_000));
        let error = error(&source).unwrap();
        assert_eq!(
            error.to_string(),
            "  File \"app.py\", line 1\nSyntaxError: unterminated triple-quoted string literal \
             (detected at line 2)"
        );
    }
}
