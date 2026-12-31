//! Tests for what `tests/scopes.rs` cannot see or does not cover.

use super::{Preparation, ScopeKind, Scopes};
use crate::{Source, check_and_parse};

fn with_scopes<T>(source: &str, check: impl FnOnce(&Scopes<'_>) -> T) -> T {
    let source = Source::new(source, "app.py");
    let module = check_and_parse(&source).unwrap();
    check(&Scopes::new(&source, module.suite()).unwrap())
}

/// The walk visits `else` before `except`. The start of a loop searches the list by
/// position.
#[test]
fn deletions_are_sorted_by_position() {
    let source = "\
def f():
    try: del a
    except 1 as b: del c
    except 2 as d: pass
    else: del e
    finally: del g
";
    with_scopes(source, |scopes| {
        let deletions = &scopes.iter().nth(1).unwrap().deletions;
        assert!(deletions.is_sorted_by_key(|(position, _)| *position));
        let names: Vec<_> = deletions.iter().map(|(_, name)| &**name).collect();
        assert_eq!(names, ["a", "b", "c", "d", "e", "g"]);
    });
}

/// Without this, a comprehension could read a value from the last time that it ran.
#[test]
fn a_variable_is_unset_only_if_a_comprehension_could_read_it_too_early() {
    // Each source has one comprehension around all others.
    let cases: &[(&str, &[&str])] = &[
        ("[x for r in a for x in r]", &[]),
        ("[x for r in a if r for s in r if s for x in s if x]", &[]),
        ("[x for r, (s, t) in a for x, *y in r]", &[]),
        ("[x for r in a for x in r for x in x]", &[]),
        ("[x for r in a if x for x in r]", &["x"]),
        ("[x for r in a for s in x for x in r]", &["x"]),
        ("[x for r in a for x in x]", &["x"]),
        ("[x for r in a for r[x] in r for x in r]", &["x"]),
        ("[x for r in a for r[x], x in r]", &["x"]),
        ("[x for r[x], x in a]", &["x"]),
        // Comprehensions inside use the same registers.
        ("[x for r in a if [x for s in r] for x in r]", &["x"]),
        ("[x for r in a for x in [x for s in r]]", &["x"]),
        (
            "[x for r in a if [[x for t in s] for s in r] for x in r]",
            &["x"],
        ),
        // The value comes after all `for`.
        ("[[x for s in x] for r in a for x in r]", &[]),
        ("{x: y for r in a for x, y in r}", &[]),
    ];
    for (comprehension, expected) in cases {
        with_scopes(&format!("def f(a): {comprehension}"), |scopes| {
            let function = scopes.iter().nth(1).unwrap();
            let outer = scopes
                .iter()
                .find(|scope| scope.kind == ScopeKind::Comprehension)
                .unwrap();
            let unset: Vec<_> = outer
                .preparations
                .iter()
                .map(|preparation| match preparation {
                    Preparation::Unset(register) => &*function.locals[usize::from(*register)],
                    other => panic!("{other:?}"),
                })
                .collect();
            assert_eq!(unset, *expected, "{comprehension}");
        });
    }
}
