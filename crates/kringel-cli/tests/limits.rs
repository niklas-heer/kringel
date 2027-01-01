//! Programs at the limits of the engine: the largest function, and deep calls on a small
//! stack.

#![allow(
    clippy::unwrap_used,
    reason = "clippy.toml allows this in test functions, but not in their helpers"
)]

use std::fmt::Write;
use std::thread;

use kringel::{Engine, ErrorKind, RunError};

/// A function can have this many registers.
const REGISTERS: usize = 65_535;

fn run(source: &str) -> Result<(), RunError> {
    let program = kringel::compile(source, "app.py").unwrap();
    Engine::builder().build().run(&program)
}

/// The targets of an assignment can end at the last register. After it, there is no number
/// for another one.
#[test]
fn unpacking_can_fill_the_last_register() {
    // The parameter and the targets are all registers of this function.
    let count = REGISTERS - 1;
    let mut source = "def f(p):\n    ".to_owned();
    for index in 0..count {
        write!(source, "a{index}, ").unwrap();
    }
    writeln!(source, "= p\n    return a{}", count - 1).unwrap();
    // A range is no list, so the engine gets the items one after another.
    writeln!(source, "if f(range({count})) != {}: [][0]", count - 1).unwrap();
    assert_eq!(run(&source), Ok(()));
}

/// Like [`unpacking_can_fill_the_last_register`], for a target with a star.
#[test]
fn unpacking_with_a_star_can_fill_the_last_register() {
    // These targets need registers of their own, after those of the variables.
    let count = REGISTERS - 1 - 3 - 3;
    let mut source = "def f(p):\n".to_owned();
    for index in 0..count {
        writeln!(source, "    a{index} = 0").unwrap();
    }
    source += "    x, *y, z = p\n    return x + len(y) + z\n";
    source += "if f(range(10)) != 17: [][0]\n";
    assert_eq!(run(&source), Ok(()));
    // One more variable does not fit, so the one above really uses the last register.
    let source = source.replace("    a0 = ", "    a0 = b = ");
    assert!(kringel::compile(&source, "app.py").is_err());
}

/// The documentation of [`Engine::run`] promises this for 2 MB.
#[test]
fn deep_calls_on_a_stack_of_2_mb_raise_an_error() {
    let list = "x = []\nfor i in range(100000): x = [x]\n";
    let class = "class A:\n    def __init__(self, x): self.x = x\n    \
                 def __repr__(self): return repr(self.x)\n    \
                 def __eq__(self, other): return self.x == other.x\n    \
                 def __hash__(self): return hash((self.x,))\n\
                 x = None\nfor i in range(5000): x = A([x])\n";
    for (start, end) in [
        (list, "repr(x)"),
        (list, "x == [x]"),
        (class, "repr(x)"),
        (class, "str([x])"),
        (class, "x == A([x])"),
        (class, "sorted([x, x], key=repr)"),
    ] {
        let source = format!("{start}{end}\n");
        let thread = thread::Builder::new().stack_size(2 << 20);
        let result = thread.spawn(move || run(&source)).unwrap().join().unwrap();
        let Err(RunError::Python(error)) = result else {
            panic!("{end}: {result:?}");
        };
        assert_eq!(error.kind, Some(ErrorKind::RecursionError), "{end}");
    }
}
