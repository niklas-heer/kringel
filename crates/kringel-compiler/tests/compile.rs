//! Compares compiled programs with `CPython` 3.12 and checks their instructions.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;

use std::fmt::Write as _;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use kringel_bytecode::{Constant, Function, Op, Program};
use kringel_compiler::{CompileErrorKind, compile};
use kringel_vm::{Engine, RunError};

use common::{describe, error, python};

const FIB: &str = include_str!("../../../evidence/benchmarks/fib.py");
const LOOP: &str = include_str!("../../../evidence/benchmarks/loop.py");

fn program(source: &str) -> Program {
    compile(source, "app.py").unwrap().program().clone()
}

/// Shows the instructions of a function, one per line.
fn listing(function: &Function) -> String {
    let mut text = String::new();
    for instruction in &function.instructions {
        let (op, a, b, c) = (instruction.op, instruction.a, instruction.b, instruction.c);
        let value = instruction.value();
        match op {
            Op::Jump => writeln!(text, "{op:?} {value}"),
            Op::LoadConst
            | Op::LoadInt
            | Op::LoadSpecial
            | Op::LoadGlobal
            | Op::StoreGlobal
            | Op::MakeFunction
            | Op::JumpIfFalse
            | Op::JumpIfTrue => writeln!(text, "{op:?} {a} {value}"),
            Op::CheckLocal | Op::Return => writeln!(text, "{op:?} {a}"),
            Op::Move | Op::Neg | Op::Not => writeln!(text, "{op:?} {a} {b}"),
            _ => writeln!(text, "{op:?} {a} {b} {c}"),
        }
        .unwrap();
    }
    text
}

/// Checks the instructions of the first function in the source.
fn assert_instructions(source: &str, expected: &[&str]) {
    let program = program(source);
    let actual = listing(program.functions.get(1).unwrap());
    let actual: Vec<_> = actual.lines().collect();
    assert_eq!(actual, expected, "{source}");
}

/// Runs each source in one `python3.12` process.
///
/// A result is the output and then the error: a line `LINE FUNCTION` for each
/// call, and the last line of the traceback.
fn cpython(sources: &[&str]) -> Vec<String> {
    const SCRIPT: &str = r#"
import contextlib, io, sys, traceback, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    output = io.StringIO()
    try:
        code = compile(source, "app.py", "exec")
        with contextlib.redirect_stdout(output):
            exec(code, {"__name__": "__main__"})
    except SyntaxError as error:
        output.write(f"line {error.lineno}: {type(error).__name__}: {error.msg}")
    except Exception as error:
        for frame in traceback.extract_tb(error.__traceback__)[1:]:
            output.write(f"{frame.lineno} {frame.name}\n")
        output.write(f"{type(error).__name__}: {error}")
    results.append(output.getvalue())
sys.stdout.buffer.write("\0".join(results).encode())
"#;
    python(SCRIPT, sources)
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Cuts off the message, so that the line and the class remain.
fn without_message(description: &str) -> &str {
    let (end, _) = description.match_indices(':').nth(1).unwrap();
    description.get(..end).unwrap()
}

/// Runs a source in Kringel. The result looks like one from [`cpython`].
fn kringel(source: &str) -> String {
    let program = match compile(source, "app.py") {
        Ok(program) => program,
        Err(error) => return describe(&error),
    };
    let output = Output::default();
    let result = Engine::builder()
        .output(output.clone())
        .build()
        .run(&program);
    let mut text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    if let Err(error) = result {
        let RunError::Python(error) = error else {
            panic!("{error}")
        };
        for entry in &error.traceback {
            writeln!(text, "{} {}", entry.line, entry.function).unwrap();
        }
        write!(text, "{}: {}", error.type_name, error.message).unwrap();
    }
    text
}

fn assert_same_as_cpython(sources: &[&str]) {
    for (source, expected) in sources.iter().zip(cpython(sources)) {
        assert_eq!(kringel(source), expected, "\n{source}");
    }
}

#[test]
fn fib_needs_no_more_instructions_than_by_hand() {
    assert_instructions(
        FIB,
        &[
            "LoadInt 1 2",
            "Lt 1 0 1",
            "JumpIfFalse 1 1",
            "Return 0",
            "LoadGlobal 1 0",
            "LoadInt 2 1",
            "Sub 2 0 2",
            "Call 1 1 1",
            "LoadGlobal 2 0",
            "LoadInt 3 2",
            "Sub 3 0 3",
            "Call 2 2 1",
            "Add 1 1 2",
            "Return 1",
        ],
    );
}

#[test]
fn a_loop_takes_one_jump_in_each_round() {
    assert_instructions(
        LOOP,
        &[
            "LoadInt 0 0",
            "LoadInt 1 0",
            "LoadInt 2 1000000",
            "Lt 2 1 2",
            "JumpIfFalse 2 11",
            "LoadInt 2 3",
            "Mod 2 1 2",
            "LoadInt 3 0",
            "Eq 2 2 3",
            "JumpIfFalse 2 1",
            "InPlaceAdd 0 0 1",
            "LoadInt 2 1",
            "InPlaceAdd 1 1 2",
            "LoadInt 2 1000000",
            "Lt 2 1 2",
            "JumpIfTrue 2 -11",
            "Return 0",
        ],
    );
}

#[test]
fn an_endless_loop_has_no_test() {
    for test in ["True", "1"] {
        assert_instructions(
            &format!("def f(a):\n while {test}:\n  if a: continue\n  if f: break\n return a\n"),
            &[
                "JumpIfTrue 0 -1",
                "LoadGlobal 1 0",
                "JumpIfTrue 1 1",
                "Jump -4",
                "Return 0",
            ],
        );
    }
    // Nothing after a loop without `break` runs, not even its `else`.
    assert_instructions(
        "def f():\n while True:\n  pass\n else:\n  print(1)\n print(2)\n",
        &["Jump -1"],
    );
}

#[test]
fn an_endless_loop_can_be_stopped() {
    for source in ["while True: pass", "x = 1\nwhile True:\n if x: continue"] {
        let program = compile(source, "app.py").unwrap();
        let mut engine = Engine::builder().build();
        engine.stop_handle().stop();
        assert_eq!(engine.run(&program), Err(RunError::Stopped), "{source}");
    }
}

#[test]
fn conditions_jump_without_a_bool() {
    assert_instructions(
        "def f(a, b, c):\n if not a or b and not c:\n  return 1\n",
        &[
            "JumpIfFalse 0 2",
            "JumpIfFalse 1 3",
            "JumpIfTrue 2 2",
            "LoadInt 3 1",
            "Return 3",
            "LoadSpecial 3 0",
            "Return 3",
        ],
    );
}

#[test]
fn values_go_straight_to_their_register() {
    assert_instructions(
        "def f(a):\n b = a + 1\n b = f(a, b)\n b = -b\n return b\n",
        &[
            "LoadInt 2 1",
            "Add 1 0 2",
            "LoadGlobal 2 0",
            "Move 3 0",
            "Move 4 1",
            "Call 1 2 2",
            "Neg 1 1",
            "Return 1",
        ],
    );
}

#[test]
fn constants_need_no_code_as_statements() {
    assert_instructions(
        "def f():\n 'text'\n 1\n -1\n None\n True\n pass\n",
        &["LoadSpecial 0 0", "Return 0"],
    );
}

/// Counts the checks in the first function.
fn checks(source: &str) -> usize {
    let program = program(source);
    let instructions = &program.functions.get(1).unwrap().instructions;
    instructions
        .iter()
        .filter(|instruction| instruction.op == Op::CheckLocal)
        .count()
}

#[test]
fn locals_are_checked_only_if_they_can_be_unset() {
    for (body, expected) in [
        (" x = 1\n return x", 0),
        (" return a", 0),
        (" print(x)\n x = 1", 1),
        // A local that passed one check has a value.
        (" print(x, x)\n x = x\n return x", 1),
        (" if a:\n  x = 1\n return x", 1),
        (" if a:\n  x = 1\n else:\n  x = 2\n return x", 0),
        (" if a:\n  x = 1\n else:\n  return 2\n return x", 0),
        (" if a:\n  x = 1\n elif a:\n  x = 2\n return x", 1),
        (" while a:\n  x = 1\n return x", 1),
        (" while a:\n  x = 1\n else:\n  x = 2\n return x", 0),
        (
            " while a:\n  x = 1\n  if a: break\n else:\n  x = 2\n return x",
            0,
        ),
        (
            " while a:\n  if a: break\n  x = 1\n else:\n  x = 2\n return x",
            1,
        ),
        (
            " while a:\n  if a: continue\n  x = 1\n else:\n  return x",
            1,
        ),
        (
            " x = 1\n while x:\n  x = x - 1\n  if x: continue\n  print(x)\n return x",
            0,
        ),
        (" while True:\n  x = 1\n  if a: break\n return x", 0),
        (" while 1:\n  if a: break\n  x = 1\n return x", 1),
        (
            " while 1:\n  if a: break\n  x = 1\n else:\n  x = 2\n return x",
            1,
        ),
        (" while 1:\n  if a: continue\n  print(x)\n  x = 1", 1),
        (
            " while 1:\n  x = 1\n  while 1:\n   break\n  break\n return x",
            0,
        ),
        (" while 1: pass\n print(x)\n x = 1", 0),
        (" while 0:\n  x = 1\n return x", 1),
        (" return a and x\n x = 1", 1),
        (" a and print(x)\n print(x)\n x = 1", 2),
        (" print(x) if a else x\n print(x)\n x = 1", 2),
        (" return 1\n print(x)\n x = 1", 0),
    ] {
        assert_eq!(checks(&format!("def f(a):\n{body}\n")), expected, "{body}");
    }
}

#[test]
fn integers_are_stored_as_hexadecimal_digits() {
    for (literal, digits) in [
        ("0xFFFFFFFFFFFFFFFFFFFF", "ffffffffffffffffffff"),
        ("0Xffff_ffff_ffff_ffff_ffff", "ffffffffffffffffffff"),
        ("0o7_777_777_777_777_777_777_777_777", "7ffffffffffffffffff"),
        (
            "0B1_0000000000000000000000000000000000000000000000000000000000000000",
            "10000000000000000",
        ),
        ("2147483648", "80000000"),
        ("-2147483649", "-80000001"),
        ("-18_446_744_073_709_551_616", "-10000000000000000"),
    ] {
        let constants = program(&format!("x = {literal}")).constants;
        assert_eq!(constants, [Constant::Int(digits.to_owned())], "{literal}");
    }
    for literal in ["2147483647", "-2147483648", "-5", "0x7fffffff", "00"] {
        assert_eq!(program(&format!("x = {literal}")).constants, []);
    }
}

#[test]
fn equal_constants_are_stored_once() {
    let source = "print('a', 'a', 5000000000, 5000000000, '5000000000')";
    assert_eq!(program(source).constants.len(), 3);
}

#[test]
fn programs_run_like_in_cpython() {
    assert_same_as_cpython(PROGRAMS);
    assert_same_as_cpython(&[FIB, LOOP]);
}

#[test]
fn an_augmented_assignment_fails_in_the_line_where_it_starts() {
    assert_same_as_cpython(&["x = 1\nx += (\n '')", "x = 1\nx += \\\n ''"]);
}

const PROGRAMS: &[&str] = &[
    "",
    "\n\n# comment",
    "'docstring'\nprint('hi')",
    "print()\nprint(1, 'a', None, True, -5, --5, - 0)",
    "print(__name__)\nif __name__ == '__main__':\n print('main')",
    // Operators.
    "print(7 + 2, 7 - 2, 7 * 2, 7 // 2, -7 % 3, 2 ** 100, -2 ** 2, not 1, not 0)",
    "print(1 == 1, 1 != 1, 1 < 2, 1 <= 1, 1 > 2, 1 >= 2, (1 < 2) == True)",
    "print('a' 'b', 'a\\n\\x41\\u00e9\\N{BULLET}\\101', r'\\ud800', 'a\\\nb', '''x\ny''')",
    "print(0xff, 0b11, 0o17, 1_000, 0xFFFFFFFFFFFFFFFFFFFF, -9223372036854775809, 2147483648, -2147483648)",
    // The value of `and`, `or` and a conditional expression.
    "print(0 and 1, 2 and 3, 0 or 5, 7 or 8, '' or None, 1 and 0 or 2, 1 and (0 or 3) and 4)",
    "print(1 if 0 else 2, (1 if 1 else 2) + 1, 1 if 0 else 2 if 0 else 3)",
    "print(not (1 and 0), not 1 or 5, not (0 or 0) and 'x')",
    "def f(a, b, c):\n if a and b or not c:\n  return 'yes'\n return 'no'\nprint(f(1, 1, 1), f(1, 0, 1), f(0, 1, 0), f(0, 0, 1))",
    "def f(a, b):\n if not (a or b):\n  print('none')\n while not (a and b):\n  a = 1 if 0 else 2\n  b = a\n print(a, b)\nf(0, 0)",
    // The target is also an operand.
    "def f(x, y):\n x = y and x\n print(x)\n y = 0 or y\n x = x if y else y\n x = (y or x) + x\n return x\nprint(f(3, 4), f(3, 0))",
    "def f(x):\n x = x - (x + x)\n x = f2(x, x + 1) - x\n x += x\n return x\ndef f2(a, b):\n return a * b\nprint(f(5))",
    "def f(x):\n x = 0 or x or x\n x = 1 and x and x + 1\n return x\nprint(f(5))",
    // Conditions and loops.
    "x = 3\nif x == 1:\n print(1)\nelif x == 2:\n print(2)\nelif x == 3:\n print(3)\nelse:\n print(4)",
    "i = 0\nwhile i < 5:\n i += 1\n if i == 2: continue\n if i == 4: break\n print(i)\nelse:\n print('else')\nprint('end', i)",
    "i = 0\nwhile i < 3:\n i += 1\nelse:\n print('else')\nprint(i)",
    "i = 0\nwhile 1:\n i = i + 1\n j = 0\n while j < 3:\n  j += 1\n  if j == i: break\n else:\n  break\n print(i, j)\nprint(i, j)",
    "i = 0\nwhile i < 2:\n i += 1\n while 0: pass\n else:\n  print('inner')\n  continue\n print('never')\nprint(i)",
    "i = 0\nwhile i < 3 and i != 2 or i == 0:\n i += 1\nprint(i)",
    "def f():\n while True:\n  return 1\nprint(f())",
    "def f(n):\n while n:\n  while n:\n   n -= 1\n   if n % 2: break\n   print('odd', n)\n  else:\n   return 'done'\n  print('even', n)\nprint(f(5), f(0))",
    "def f(a):\n while True:\n  a -= 1\n  if a > 3: continue\n  if a: x = a\n  if a < 2: break\n else:\n  x = 9\n return x\nprint(f(6), f(2))\nf(1)",
    "i = 0\nwhile 1:\n i += 1\n while True:\n  if i % 2: break\n  i += 1\n else:\n  print('never')\n if i < 5: continue\n print(i)\n break\nprint('end')",
    "def f():\n while 1:\n  print(x)\n  x = 1\nf()",
    "while True:\n print('once')\n zz",
    // Functions and global names.
    "def f(): pass\nprint(f())\ndef f(): return\nprint(f())\ndef f():\n return 1\n return 2\nprint(f())",
    "x = 1\ndef f():\n global x\n x += 1\n x = x * 3\n return x\nprint(f(), x)",
    "def f():\n global g, h\n g = 1\n def_ = g\n h = def_\nf()\nprint(g, h)",
    "def f():\n x = 5\n return g()\ndef g():\n return x\nx = 6\nprint(f())",
    "if 1:\n def f(a):\n  return a\nelse:\n def f(a):\n  return -a\nprint(f(1))",
    "def f(n):\n return n * f(n - 1) if n else 1\nprint(f(30))",
    "def even(n):\n if n == 0: return True\n return odd(n - 1)\ndef odd(n):\n if n == 0: return False\n return even(n - 1)\nprint(even(100), odd(7))",
    "def f(a, b, c): print(a, b, c)\nf(1, f(2, 3, 4), 5)",
    "print = print\nprint(1)",
    "len = 5\nprint(len)",
    "\u{fb01} = 1\nprint(fi)",
    "def f(\u{e9}): return \u{e9}\nprint(f(2))",
    "x = 1; y = 2; print(x, y);",
    "x = '\u{fffd}'\nprint(x)",
    // Unset names.
    "print(x)",
    "def f():\n print(x)\n x = 1\nf()",
    "def f():\n x += 1\nf()",
    "def f(a):\n if a:\n  x = 1\n return x\nprint(f(1))\nprint(f(0))",
    "def f(a):\n while a:\n  x = 1\n  a = 0\n print(x)\nf(1)\nf(0)",
    "def f(a):\n while a:\n  if a == 1: break\n  x = 1\n  a -= 1\n else:\n  x = 2\n print(x)\nf(0)\nf(2)\nf(1)",
    "def g(): print('g')\ndef f():\n x + g()\n x = 1\nf()",
    "def f():\n x\n x = 1\nf()",
    "def f():\n (x)(1)\n x = 1\nf()",
    "def f():\n x = x\nf()",
    "x\nprint(1)",
    "x += 1",
    "def f():\n global zz\n return zz\nf()",
    "f()\ndef f(): pass",
    // Lines in tracebacks.
    "\nx = (\n 1\n +\n '')",
    "\nx = (\n 1) + ''",
    "\nx = (1 +\n 2 +\n '' +\n 3)",
    "\nx = (1 *\n (2\n  + ''))",
    "x = (1\n < '')",
    "x = (-\n '')",
    "def f(a, b):\n return a + b\n\nprint(\n 1,\n f(\n  1,\n  ''\n ),\n)",
    "def f():\n return (\n  1 + ''\n )\nf(\n)",
    "(\nprint)(1)\n(\nprint)(y)",
    "\n(\n1)(\n 2)",
    "print(\n 1)(\n 2)",
    "print(1,\n zz)",
    "x = (\n zz\n if 1 else\n 2)",
    "x = (\n 1 if\n zz else 2)",
    "x = (1 and\n zz)",
    "if 0: pass\nelif (\n zz):\n pass",
    "i = 2\nwhile (\n 1 //\n i):\n i -= 1",
    "i = 1\nwhile 1 // i:\n i -= 1",
    "def f():\n if 0:\n  pass\n '' + 1\nf()",
    "def f(a): pass\nf(\n1,\n2)",
    "'a'()",
    "x = 1\r\ny = 2\r\nz",
    "x = 1\ry = 2\rz",
    "print('''a\r\nb\rc''')",
    "print('''a\n\nb'''\n 'c', y)",
];

/// The checks that Ruff does not do, and those before the parser.
#[test]
fn syntax_errors_are_the_same_as_in_cpython() {
    let digits = format!("x = 1\n\nx = {}", "1".repeat(4301));
    let digits_with_underscores = format!("x = -{}_1", "1".repeat(4300));
    let nested_loops = |depth: usize| {
        let mut source = "def f():\n".to_owned();
        for indent in 1..=depth {
            writeln!(source, "{}while 1:", " ".repeat(indent)).unwrap();
        }
        source.push_str(&" ".repeat(depth.saturating_add(1)));
        source.push_str("pass");
        source
    };
    let too_many_loops = nested_loops(22);
    let sources = vec![
        digits.as_str(),
        &digits_with_underscores,
        &too_many_loops,
        "await x",
        "class C: await x",
        "def f(): await x",
        "async def f():\n def g(): await x",
        "async with x: pass",
        "def f():\n async with x: pass",
        "async for x in y: pass",
        "async def f(): yield from y",
        "async def f():\n if False: yield from y",
        "return 1",
        "if 1:\n return",
        "break",
        "continue",
        "if 1:\n break",
        "while 1:\n def f():\n  break",
        "while 1:\n pass\nelse:\n break",
        "def f():\n continue",
        "def f():\n return\n break",
        "def f(a, a): pass",
        "def f(a,\n b,\n a): pass",
        "def f(a, *, a): pass",
        "def f(*a, a): pass",
        "def f():\n x = 1\n global x",
        "def f():\n print(x)\n global x",
        "def f(x):\n global x",
        "def f(x):\n x = 1\n global x",
        "def f():\n x = 1\n print(x)\n global x",
        "def f():\n x += 1\n global x",
        "def f():\n global x\n x = 1\n global x",
        "x = 1\nglobal x",
        "print(x)\nglobal x",
        "def x():\n pass\nglobal x",
        "if x:\n global x",
        "def f():\n while x:\n  global x",
        "def f(a):\n if a:\n  global a",
        "__debug__ = 1",
        "__debug__ += 1",
        "def __debug__(): pass",
        "def f(__debug__): pass",
        "\nx = (1",
        "x = )",
        "x = (1]",
        "x = (\n1]",
        "\nx = lambda",
        "(lambda)",
        "lambda ;",
        "\nx = 'abc",
        "x = 'abc\\'",
        "x = r'abc\\'",
        "x = '''abc",
        "x = '''abc\n",
        "x = '''abc\n\n",
        "x = '''abc\n\nd",
        "x = '",
    ];
    for (source, expected) in sources.iter().zip(cpython(&sources)) {
        assert_eq!(error(source).kind, CompileErrorKind::Syntax, "{source}");
        assert_eq!(kringel(source), expected, "\n{source}");
    }
    for accepted in [
        nested_loops(21).as_str(),
        &format!("x = {}", "1".repeat(4300)),
        &format!("x = {}", "0".repeat(5000)),
        &format!("x = 0x{}", "f".repeat(9000)),
    ] {
        assert!(!cpython(&[accepted])[0].starts_with("line"));
        assert!(compile(accepted, "app.py").is_ok());
    }
}

/// Ruff finds these with its own messages.
#[test]
fn cpython_rejects_these_too() {
    let sources = [
        "None = 1",
        "True += 1",
        "f() = 1",
        "f() += 1",
        "1 = x",
        "x + 1 = 2",
        "def None(): pass",
        "def f(None): pass",
        "1 +",
        "1 + = 2",
        "x = 5 5",
        "x = $",
        "print 1",
        "x = 1 if 1",
        "if 1:\npass",
        "def f():\npass",
        "  x = 1",
        "if 1:\n  x = 1\n y = 1",
        "if 1:\n\tx = 1\n        y = 1",
        "if 1:",
        "01",
        "1_",
        "1__0",
        "0x",
        "1a",
        "x = 1;; y = 1",
        ";",
        "not",
        "\\\n",
        "x = 1 \\",
        "x\u{feff} = 1",
        "'\\N{foo}'",
        "'\\x4'",
        "'\\U00110000'",
        "else: pass",
        "while 1",
        "def f(a b): pass",
        "global",
        "x = = 1",
        "(x) += = 1",
        "a b",
        "def f(a, b=1, c): pass",
        "f(a=1, 2)",
        "if x = 1: pass",
        "\u{20ac} = 1",
        "x ** = 2",
    ];
    for (source, expected) in sources.iter().zip(cpython(&sources)) {
        assert!(expected.starts_with("line"), "{source}");
        let class = |text: &str| without_message(text).split(": ").nth(1).map(str::to_owned);
        assert_eq!(
            class(&describe(&error(source))),
            class(&expected),
            "{source}"
        );
    }
}

#[test]
fn indentation_errors_have_the_class_and_line_of_cpython() {
    let sources = [
        "  x = 1",
        "x = 1\n  y = 2",
        "x = (\n  1)\n  y",
        "\\\n  x = 1",
        "  \\\nx = 1",
        "  x = = 1",
        "if 1: pass\n  x",
        "if 1:",
        "if 1:\nx = = 1",
        "if 1:\n pass\nelif 1:\npass",
        "if 1:\n pass\nelse:\npass",
        "while 1:\npass",
        "def f():\npass",
        "class A:\npass",
        "if 1:\n  x = 1\n y = 1",
        "if 1:\n  a\n b\nx = = 2",
        // These mix tabs and spaces. Ruff finds only some of them.
        "if 1:\n\tx = 1\n        y = 1",
        "if 1:\n        x = 1\n\ty = 1",
        "if 1:\n x = 1\n\ty = 2",
        "if 1:\n \tx = 1\n\t y = 1",
        "if 1:\n\tif 1:\n        x = 1",
        "if 1:\n        if 1:\n\t\tx = 1",
        "if 1:\n if 1:\n  if 1:\n   x = 1\n\ty = 1",
        "if 1:\n if 1:\n \tx = 1\n  y = 1",
        "if 1:\n\tx = (1,\n  2)\n\n  # comment\n        y = 1",
        "if 1:\n\tx = \"\"\"\n  \"\"\"\n        y = 1",
        "if 1:\n\tx = 1\n\t\\\n y = 1",
        // The first error counts.
        "x = = 1\nif 1:\n\tx = 1\n        y = 1",
        "x\n\ty\n        z",
        "if 1:\n\tx = 1\n        y = 1\nx = )",
        "if 1:\n\tx = 1\n        y = 1\nreturn",
    ];
    for (source, expected) in sources.iter().zip(cpython(&sources)) {
        let actual = describe(&error(source));
        assert_eq!(
            without_message(&actual),
            without_message(&expected),
            "{source}"
        );
    }
}

#[test]
fn tabs_are_allowed_as_in_cpython() {
    assert_same_as_cpython(&[
        "if 1:\n\tif 1:\n\t\tprint(1)\n\tprint(2)\nprint(3)",
        "if 1:\n  if 1:\n  \tprint(1)\n  print(2)",
        "if 1:\n\tprint(1,\n  2)\n        # comment\n  \n\tprint(3)",
        "if 1:\n \t\x0c  print(1)\n  print(2)",
        "print(1)\n\t",
    ]);
}

#[test]
fn wrong_numbers_have_the_messages_of_cpython() {
    let sources = [
        "0x", "0X_g", "0xg", "0o", "x = 0o8", "0O_9", "0o_a", "0b", "\n0b2", "0B__1", "1._5",
        "1.__a",
    ];
    for (source, expected) in sources.iter().zip(cpython(&sources)) {
        assert_eq!(describe(&error(source)), expected, "{source}");
    }
}

/// Some messages of Ruff contain names from its own source code.
#[test]
fn messages_have_no_internal_names() {
    for (source, message) in [
        ("if x f'a': pass", "Expected `:`, found f-string"),
        ("(1 f'')", "Expected `)`, found f-string"),
        ("(1 t'')", "Expected `)`, found t-string"),
        ("'\\x4'", "invalid escape sequence in a string"),
        ("'\\N{foo}'", "invalid escape sequence in a string"),
    ] {
        assert_eq!(error(source).message, message, "{source}");
    }
}

#[test]
fn unsupported_features_are_named() {
    for (source, line, feature) in [
        ("from . import x", 1, "a relative import"),
        ("from __future__ import annotations", 1, "a future import"),
        ("\nfrom os import *", 2, "a star import"),
        ("try: pass\nexcept* Exception: pass", 1, "except*"),
        ("type X = 1", 1, "a type alias"),
        ("def f[T](): pass", 1, "a type parameter"),
        ("1j", 1, "a complex number"),
        ("x = (\n1,\n-1j)", 3, "a complex number"),
        ("'\\ud800'", 1, "a string with a surrogate"),
        ("'a' '\\U0000dfff'", 1, "a string with a surrogate"),
        ("f'\\ud800'", 1, "a string with a surrogate"),
        ("f'{x:\\ud800}'", 1, "a string with a surrogate"),
        ("\nx = input('a')", 2, "the built-in name 'input'"),
        ("print(__file__)", 1, "the built-in name '__file__'"),
        ("print(__debug__)", 1, "the built-in name '__debug__'"),
        // Code that never runs is checked too.
        ("def f():\n return\n 1j", 3, "a complex number"),
        (
            "def f():\n while 0: from .os import x",
            2,
            "a relative import",
        ),
    ] {
        let error = error(source);
        assert_eq!(
            (error.line, error.kind, error.message),
            (
                line,
                CompileErrorKind::Unsupported,
                format!("{feature} is not supported yet")
            ),
            "{source}"
        );
    }
}

/// The compiler cannot know if an assignment runs before the name is read.
#[test]
fn a_missing_built_in_that_the_file_assigns_fails_when_it_is_read() {
    for (source, name) in [
        ("print(open(1, 2))\nopen = 3", "open"),
        ("if 0: input = 1\nprint(input(-1))", "input"),
        ("print(help)\nhelp = 1", "help"),
        ("print(__file__)\n__file__ = 1", "__file__"),
    ] {
        let line = if name == "input" { 2 } else { 1 };
        assert_eq!(
            kringel(source),
            format!(
                "{line} <module>\nNotImplementedError: \
                 the built-in name '{name}' is not supported yet"
            )
        );
    }
    assert_same_as_cpython(&["print(maxi)\nmaxi = 3", "max = 3\nprint(max)"]);
}

#[test]
fn syntax_after_python_3_12_is_unsupported() {
    let error = error("x = 1\nt'x'");
    assert_eq!((error.kind, error.line), (CompileErrorKind::Unsupported, 2));
}

#[test]
fn errors_look_like_in_cpython() {
    assert_eq!(
        error("x = 1\r\n\r\nfrom os import *\r\n").to_string(),
        "  File \"app.py\", line 3\nUnsupported: a star import is not supported yet"
    );
    assert_eq!(
        error("\n\nreturn").to_string(),
        "  File \"app.py\", line 3\nSyntaxError: 'return' outside function"
    );
    assert_eq!(
        error("# a\0b").to_string(),
        "  File \"app.py\", line 1\nSyntaxError: source code cannot contain null bytes"
    );
}

#[test]
fn a_byte_order_mark_is_ignored() {
    assert_eq!(kringel("\u{feff}print(1)"), "1\n");
    assert_eq!(kringel("\u{feff}if 1:\n\tprint(1)"), "1\n");
}

#[test]
fn a_function_has_a_limited_number_of_registers() {
    // One register holds the function and one more would not fit.
    let call = |arguments| format!("print({})", "1,".repeat(arguments));
    assert_eq!(program(&call(65_534)).functions[0].registers, u16::MAX);
    for source in [
        call(65_535),
        format!("def f():\n{}", {
            let mut body = String::new();
            for index in 0..65_536 {
                writeln!(body, " x{index} = 1").unwrap();
            }
            body
        }),
    ] {
        let error = error(&source);
        assert_eq!(
            (error.kind, error.message.as_str()),
            (
                CompileErrorKind::Unsupported,
                "a function that needs more than 65,535 registers is not supported yet"
            )
        );
    }
}

#[test]
fn invalid_patterns_match_cpython() {
    assert_same_as_cpython(&[
        "match x:\n case [a, a]: pass",
        "match x:\n case [a, *a]: pass",
        "match x:\n case {'a': x, **x}: pass",
        "match x:\n case C(x) as x: pass",
        "match x:\n case [a] | [b]: pass",
        "match x:\n case x: pass\n case _: pass",
        "match x:\n case 1 | _: pass\n case 2: pass",
        "match x:\n case 1 | _ | 2: pass",
        "match x:\n case [*a, *b]: pass",
        "match x:\n case C(x=a, x=b): pass",
        "match x:\n case {1: _, True: _}: pass",
        "match x:\n case {False: _, -0.0: _}: pass",
        "match x:\n case {9007199254740992.0: _, 9007199254740992: _}: pass",
        "match x:\n case {'a': _, 'a': _}: pass",
    ]);
}

#[test]
fn syntax_locations_match_cpython_in_both_grammars() {
    use kringel_compiler::{CompileMode, compile_with_mode};

    let cases = [
        ("eval", ""),
        ("eval", "1 +"),
        ("eval", "1 +\n"),
        ("eval", "name = 1"),
        ("eval", "pass"),
        ("eval", "1\n2"),
        ("eval", "  1"),
        ("eval", "(1"),
        ("exec", "x ="),
        ("exec", "x = 1\r\ncafé = \r\n"),
        ("exec", "a = 1\rif :\r"),
        ("exec", "if True"),
        ("exec", "if True:\n"),
        ("exec", "if True:\npass"),
        ("exec", "class C:\npass"),
        ("exec", "def f():\n"),
        ("exec", "    x = 1"),
        ("exec", "if 1:\n    pass\n  pass"),
        ("exec", "if 1:\n\tpass\n        pass"),
        ("exec", "a = ("),
        ("exec", "x = )\n"),
        ("exec", "x = 'hello"),
        ("exec", "return 2"),
        ("exec", "break"),
        ("exec", "if True print(1)"),
        ("exec", "if True:\n#comment\n"),
        ("exec", "if (True\n):\n"),
        ("exec", "if 1:\n    if 2:\n    pass"),
        ("exec", "def f(\n):\npass"),
        ("exec", "1 = 2"),
        ("exec", "π = ("),
        ("exec", "π = )"),
        ("exec", "bad syntax"),
        ("exec", "x = ?"),
        ("eval", "# no expression\n"),
        ("eval", "1 + * 2"),
        ("exec", "def broken(:\n"),
        ("exec", "if True:\n    pass\nelse:\npass"),
    ];
    let inputs: Vec<_> = cases
        .iter()
        .map(|(mode, text)| format!("{mode}:{text}"))
        .collect();
    let inputs: Vec<_> = inputs.iter().map(String::as_str).collect();
    let script = r#"
import sys
results = []
for case in sys.stdin.buffer.read().decode().split("\0"):
    mode, text = case.split(":", 1)
    try:
        compile(text, "app.py", mode)
    except SyntaxError as e:
        results.append(f"{type(e).__name__} {e.msg} {e.lineno} {e.offset} {e.end_lineno} {e.end_offset} {e.text}")
    else:
        results.append("no error")
sys.stdout.buffer.write("\0".join(results).encode())
"#;
    let mut differences = Vec::new();
    for ((mode, source), expected) in cases.into_iter().zip(python(script, &inputs)) {
        let grammar = if mode == "eval" {
            CompileMode::Expression
        } else {
            CompileMode::Statements
        };
        let error = compile_with_mode(source, "app.py", grammar).unwrap_err();
        let loc = error.location.unwrap();
        let actual = format!(
            "{:?}Error {} {} {} {} {} {}",
            error.kind,
            loc.message.unwrap_or(error.message),
            loc.line,
            loc.offset,
            loc.end_line,
            loc.end_offset,
            loc.text.as_deref().unwrap_or("None")
        );
        if actual != expected {
            differences.push(format!("{mode} {source:?}: {actual:?} != {expected:?}"));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
