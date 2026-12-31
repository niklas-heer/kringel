//! Compares the syntax errors for expressions and targets with `CPython` 3.12.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;

use common::{describe, error, python};
use kringel_compiler::{CompileErrorKind, compile};

/// Prints the `SyntaxError` for each source.
const ERRORS: &str = r#"
import sys, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    try:
        compile(source, "app.py", "exec")
        results.append("no error")
    except SyntaxError as error:
        results.append(f"line {error.lineno}: {type(error).__name__}: {error.msg}")
sys.stdout.buffer.write("\0".join(results).encode())
"#;

/// What stands at the place of a target.
const TARGETS: &[&str] = &[
    "f()",
    "1",
    "1.5",
    "'s'",
    "b's'",
    "...",
    "None",
    "True",
    "x + 1",
    "x ** 2",
    "-x",
    "not x",
    "x and y",
    "x < y",
    "x if y else z",
    "lambda: 1",
    "[x for x in y]",
    "{x for x in y}",
    "{x: 1 for x in y}",
    "(x for x in y)",
    "{}",
    "{1}",
    "{1: 2}",
    "f'{x}'",
    "f'a'",
    "(yield)",
    "(x := 1)",
    "*a",
    "*f()",
    "(a, 1)",
    "[a, f()]",
    "(a, *f())",
    "a, 1",
    "()",
    "[]",
    "(a, b)",
    "[a]",
    "a, b",
    "a.b",
    "a[1]",
    "(a, (b, 1))",
    "__debug__",
    "a.__debug__",
    "(*a, *b)",
    "(*a)",
    "*a, *b",
    "*a,",
];

/// Where a target can be. `@` stands for it.
const PLACES: &[&str] = &[
    "\n@ = 1",
    "@ = y = 1",
    "y = @ = 1",
    "@ += 1",
    "@: int = 1",
    "@: int",
    "for @ in z: pass",
    "del @",
    "(@ := 1)",
    "del a, @",
    "print(@ = 1)",
];

/// Only the texts differ here. `CPython` says `invalid syntax` for all of these.
const OTHER_TEXTS: &[&str] = &[
    "y = x and y = 1",
    "y = x < y = 1",
    "y = x if y else z = 1",
    "y = a, 1 = 1",
    "for x < y in z: pass",
    "(*a := 1)",
    "(*f() := 1)",
    "(*a, *b := 1)",
    "(*a, := 1)",
    "print(*a, = 1)",
];

fn assert_same_as_cpython(sources: &[&str]) {
    let mut differences = Vec::new();
    for (source, expected) in sources.iter().zip(python(ERRORS, sources)) {
        let actual = match compile(source, "app.py") {
            Ok(_) => "no error".to_owned(),
            // The file is right, so the error must not blame it.
            Err(error) if error.kind == CompileErrorKind::Unsupported => {
                assert_eq!(expected, "no error", "{source}");
                continue;
            }
            Err(error) => describe(&error),
        };
        let has_other_text = OTHER_TEXTS.contains(source);
        assert!(
            !has_other_text || actual != expected,
            "this is the same now: {source}"
        );
        let line = |text: &str| text.split(": ").take(2).collect::<Vec<_>>().join(": ");
        if actual != expected && !(has_other_text && line(&actual) == line(&expected)) {
            differences.push(format!(
                "{source}\n  kringel: {actual}\n  python:  {expected}\n"
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn wrong_targets_are_described_like_in_cpython() {
    let mut sources = Vec::new();
    for place in PLACES {
        sources.extend(TARGETS.iter().map(|target| place.replace('@', target)));
    }
    let sources: Vec<_> = sources.iter().map(String::as_str).collect();
    for text in OTHER_TEXTS {
        assert!(sources.contains(text), "{text}");
    }
    assert_same_as_cpython(&sources);
}

#[test]
fn the_line_of_a_wrong_target_is_that_of_cpython() {
    assert_same_as_cpython(&[
        "(a,\n 1) = 2",
        "for x in (\n1): pass\nfor (x,\n1) in y: pass",
        "f(\n*a\n) = 1",
        "\n(a,\n b) += 1",
        "\na,\\\n b += 1",
        "if 1:\n a, b //= 1",
        "1, 2\na += 1",
        "del (a,\n b,\n c())",
    ]);
}

#[test]
fn stars_have_the_rules_of_cpython() {
    assert_same_as_cpython(&[
        "*a",
        "(*a)",
        "x = *a",
        "x = (*a)",
        "x = *a,",
        "a, *b, *c = 1",
        "[*a, *b] = 1",
        "*a, *b = c = 1",
        "del *a",
        "del (*a,)",
        "a[*b]",
        "a[*b] = 1",
        "a[*b]: int",
        "for a in *b: pass",
        "for a in *b, 1: pass",
        "(a, *b)[0]",
        "a: int = *b",
        "f'{*a}'",
        "f'{*a,}'",
    ]);
}

#[test]
fn wrong_arguments_have_the_messages_of_cpython() {
    assert_same_as_cpython(&[
        "f(a=1,\nb=2,\na=3)",
        "f(a=1, b=2, b=3, a=4)",
        "f(*a, x=1, x=2)",
        "f(x=1, **a, x=2)",
        "a.f(x=1, x=2)",
        "f(__debug__=1)",
        "f(a=1, 2)",
        "f(**a, 2)",
        "f(**a, *b)",
        "f(a=1, *b)",
        "f(None=1)",
        "f(\nTrue=1)",
        "f(g()\n=1)",
        "f(a, *b=1)",
        "f(x, 1=2, 3)",
        "x = 1, *a, *b",
    ]);
}

#[test]
fn f_strings_have_the_depth_of_cpython() {
    assert_same_as_cpython(&[
        "f'{1:{2}}'",
        "f'{1:{2:{3}}}'",
        "f'{1:{2:{3:{4}}}}'",
        "f'{ {1: {2: {3: 4}}} }'",
        "f'{f\"{1:{2:{3}}}\":{2:{3}}}'",
        "f'{1:{2:{f\"{1:{2}}\"}}}'",
        "f'\\\n{1:\\\n{2:{3:{4}}}}'",
        "f'{(lambda x: 1)}'",
        "f'{1=!r:x}'",
    ]);
}

#[test]
fn strings_and_bytes_cannot_be_mixed() {
    assert_same_as_cpython(&[
        "'a' b'b'",
        "f'a' b'b'",
        "b'a' f'{x}'",
        "\nb'a' 'b'",
        "b'\u{e9}'",
    ]);
}

/// `CPython` allows more targets after a star, but Kringel says so.
#[test]
fn a_star_has_at_most_255_targets_on_each_side() {
    let targets = |before, after| format!("\n{}*a,{} = 1", "a,".repeat(before), "a,".repeat(after));
    let too_many = targets(256, 0);
    assert_same_as_cpython(&[&targets(255, 255), &too_many]);
    assert_eq!(
        describe(&error(&targets(0, 256))),
        "line 2: Unsupported: a starred target with more than 255 targets after it is not \
         supported yet"
    );
}

#[test]
fn numbers_with_too_many_digits_are_found_everywhere() {
    let digits = "1".repeat(4301);
    let sources: Vec<_> = [
        "(1, @)",
        "-@",
        "f'{@}'",
        "f'{1:{@}}'",
        "\n(\n@,\n*a)",
        "a[@]",
    ]
    .iter()
    .map(|source| source.replace('@', &digits))
    .collect();
    let sources: Vec<_> = sources.iter().map(String::as_str).collect();
    assert_same_as_cpython(&sources);
}
