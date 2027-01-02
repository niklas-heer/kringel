# Kringel prototype design

Status: approved by Niklas on 2026-12-31, including the limits and the later cleanup. [Step 1](../plans/2026-12-31-step-1-speed.md) passed on 2026-12-31, and its [results](../../../evidence/step-1-results.md) have the numbers. [Step 2](../plans/2026-12-31-step-2-objects.md) passed on 2027-01-01, with these [results](../../../evidence/step-2-results.md). [Step 3](../plans/2027-01-01-step-3-control-flow.md) passed on 2027-01-02. Its [final measurements](../../../evidence/step-3-results.md#final-measurements) cover the review fixes.

## Summary

Kringel would be a small Python engine that Rust programs add as a normal dependency. The prototype answers one question: can a Rust engine be as small and fast as PocketPy while supporting far more of Python?

I expect speed to be the hard part, so the prototype tests it first. If the first step misses its limits, the work stops there.

## Why

Kipferl turns Python command-line scripts into single executables. Its goal is small binaries that run fast. It uses PocketPy, a small Python engine written in C.

PocketPy is small and fast, but it lacks common language features such as generator expressions, keyword-only arguments and multiple inheritance. It passes 6 of our 25 feature checks. It also prints `0` for `2**100` without an error.

Rust developers who want to embed Python have a similar problem. RustPython and Monty both work from Rust, but each adds more than 10 MB. PocketPy and MicroPython are small, but both are C.

The [measurements](../../../evidence/README.md) show three things:

- **Size looks reachable.** python-rs, a hobby engine in Rust, is 0.9 MB, though it supports very little Python.
- **Startup looks reachable.** Monty and python-rs start about as fast as PocketPy.
- **Speed is the main risk.** Every Rust engine we measured takes between 2.6 and 5.8 times as long as PocketPy on function calls.

## Goals

1. Meet the limits under [Pass or stop](#pass-or-stop).
2. Offer Rust programs a safe API to run Python, call into it, and expose Rust functions to it.
3. Run compiled Python without including the parser.
4. Leave a codebase that can grow into Kipferl's engine if the prototype passes.

## Non-goals

These stay out for good:

- **CPython extension modules**, such as NumPy. They need CPython's C interface.
- **A sandbox for untrusted Python.** Monty already does this. Kringel must not corrupt memory, but it does not promise to contain hostile code.
- **A just-in-time compiler.** It would add size and startup time.
- **CPython internals**, such as its bytecode, `ctypes` and reference counts.

These wait until the prototype passes:

- the standard library, reading files, and importing `.py` files
- threads and an `asyncio` event loop
- replacing PocketPy in Kipferl
- publishing to crates.io

The prototype fails even if it works when it gets fast by skipping Python's rules, or small by leaving out error messages with line numbers.

## Approaches

| Approach | For | Against |
|---|---|---|
| **New Rust engine with an existing parser** (chosen) | Fits size, startup and embedding. We control the language. | Most work. Speed is unproven. |
| Cut down Monty or RustPython | Much of Python already works. | Both start above 10 MB. Their value and memory designs would need replacing to reach PocketPy's speed. |
| Wrap MicroPython in a Rust API | 0.7 MB, fast, 20 of 25 features today. | Needs a C compiler. Its state is global, so one program cannot easily run two engines. |
| Keep patching PocketPy | Kipferl already uses it. | Many missing features are in the engine, so fixing the parser is not enough. |

Niklas chose the first on 2026-12-31. MicroPython is the fallback for Kipferl if the prototype fails. It would not give Rust developers a pure Rust library.

## How it works

```text
app.py ──> compiler ──> app.kringel ──> engine ──> output
           (Ruff parser)  (bytecode)   (no parser)
```

### Crates

| Crate | Purpose |
|---|---|
| `kringel-bytecode` | Bytecode format, reader, writer and checks. Shared by the other two. |
| `kringel-compiler` | Turns Python source into bytecode. |
| `kringel-vm` | Values, memory, the interpreter loop and built-in types. |
| `kringel` | The public API. The `compiler` feature adds the compiler. |
| `kringel-cli` | Development tool with `compile` and `run`. Not published. |

### Compiler

Use `ruff_python_parser` with its Python 3.12 setting, because Kipferl compares itself with CPython 3.12. The parser adds about 1.3 MB, so only programs that compile Python while running should include it. Kipferl would compile during `kipferl build`.

Leave the parser's `stacker` feature off, because it needs a C compiler. The compiler must reject very deep nesting with an error before it exhausts the stack.

`eval`, `exec` and `compile` work only with the `compiler` feature. Without it, they raise `RuntimeError` with a message that says why.

### Bytecode

Files start with a format version. Kringel refuses other versions and asks the user to rebuild. There is no compatibility promise between versions yet.

The engine checks a file once while loading it: instructions, jump targets, table indexes and stack depth. A damaged file must produce a Rust error and must never cause invalid memory access. After that check, the interpreter loop can skip repeated bounds checks. It must still check the type of every value, and unset variables must hold a marker that is safe to read.

Bytecode includes line numbers for error messages.

### Values and memory

Small integers, floats, booleans and `None` live directly in the value. Other objects live on a heap owned by one engine. Integers grow past 64 bits automatically, so `2**100` is correct.

Start with a mark-and-sweep garbage collector. Reference counting adds work to every copied value, and calls are where we need speed.

This makes cleanup later than in CPython in two cases:

- **Abandoned generators.** After `for x in items(): break`, CPython runs the generator's `finally` block immediately. Kringel schedules cleanup at the next collection or during orderly shutdown. The host can interrupt Python cleanup during [`Engine::close`](../plans/2027-01-01-step-3-control-flow.md#collection-and-shutdown). Dropping the engine or stopping a run skips pending Python cleanup.
- **Unreachable files.** They stay open until the next collection. `with` still closes them immediately. When Kringel gains files, it must also flush them at shutdown.

PocketPy also collects later, so Kipferl scripts already live with this for files. `__del__` is not supported.

Keep `unsafe` code in the heap and the interpreter loop. Each block needs a comment that explains why it is safe. Test it with Miri, Rust's checker for invalid memory use.

### Calls and generators

Python frames live on the engine's own stack, and Python-to-Python calls do not use Rust recursion. Generators and coroutines keep their frame while paused. Endless recursion raises `RecursionError`, including when it passes through Rust functions.

### Rust API

This shows the intended shape. Names can change.

```rust
use kringel::{Engine, Module};

let mut tools = Module::new("tools");
tools.function("shout", |text: String| text.to_uppercase());

let mut engine = Engine::builder().module(tools).build();
let code = kringel::compile(
    "import tools\ndef greet(name): return tools.shout(name)",
    "greet.py",
)?;

engine.run(&code)?;
let reply: String = engine.call("greet", ("Ada",))?;
```

The API follows these rules:

- One program can create several engines. They share no Python state.
- An engine can move to another thread, but only one thread can use it at a time. Registered Rust functions must therefore be `Send`.
- Rust code can keep a Python object through a handle. The object stays alive until the handle is dropped. Using it with another engine returns an error.
- Python exceptions become Rust errors with the type, message and line numbers.
- A Rust function can return an error, which Python sees as an exception.
- Rust code can stop a running script from another thread. The engine checks for this on loops and calls.
- Conversions cover integers, floats, booleans, strings, bytes, lists, tuples, dictionaries and `None`. An integer too large for the Rust type is an error.

## Python support

Kringel follows CPython 3.12 for everything it accepts, except for the later cleanup described above. Unsupported code must fail with a clear error. It must never return a wrong result silently.

The prototype includes:

- functions with every kind of argument, closures, decorators and lambdas
- classes with multiple inheritance, properties, descriptors, metaclasses and `super()`
- subclasses of built-in types
- exceptions with causes and context, `with`, and `finally`
- generators, comprehensions, `async def` and `await`
- `match`, unpacking, slicing and f-strings
- `int`, `float`, `bool`, `str`, `bytes`, `list`, `tuple`, `dict`, `set`, `frozenset` and `range`
- the built-in functions those types and the checks need
- importing modules that the Rust program registered

Built-in types need these methods:

- **`list`, `tuple`, `dict`, `set`, `frozenset`, `range`:** all public methods
- **`str`:** searching, splitting, joining, replacing, stripping, padding, changing case, the `is...` tests and `encode`. Leave out `translate`, `maketrans`, `format_map` and `casefold`.
- **`bytes`:** `decode`, `find`, `split`, `join`, `replace`, `startswith`, `endswith`, `strip`, `hex` and `fromhex`
- **`int` and `float`:** `bit_length`, `to_bytes`, `from_bytes` and `is_integer`
- **Formatting:** f-strings, `format` and `%`, with the standard options for text and numbers

Text encoding covers UTF-8, ASCII and Latin-1.

It leaves out complex numbers, exception groups, `type` statements, generic type parameters and `async for`. They can come later. The compiler reports each one as unsupported.

## Build order

### Step 1: speed

Build only integers, booleans, functions, `if`, `while`, `print` and the bytecode file. Then measure `hello`, `fib` and `loop`.

A toy could pass this step by avoiding work that real Python needs. These parts must therefore exist before measuring:

- integers that grow past 64 bits
- global names that can change while the program runs
- frames that a generator could keep later
- exceptions with line numbers
- the check for a stop request
- the garbage collector and the recursion limit
- the path that finds operators on user-defined classes, even though classes come later
- bytecode checks on loading

**Continue only if** the program is at most 1.0 MB and meets the startup, `fib` and `loop` limits below. Allow three optimization attempts. An attempt is one change with a written reason and one measurement. Record each result, including failures. If the limits are still missed, stop and write down what was learned.

### Step 2: objects

Add strings, collections, classes and attribute lookup. Measure `containers`, `methods`, `strings` and `churn`.

### Step 3: control flow

Add exceptions, generators, coroutines, `with` and `match`. Run all 25 feature checks.

### Step 4: embedding

Finish the Rust API, write the example programs and run the full measurement.

Repeat the measurements after every step. A step that breaks an earlier limit must fix it before the next one starts.

## Pass or stop

All limits apply to one program, called the runner. It loads a compiled file, runs it and contains no parser. Building once for size and again for speed does not count. The engine crate may use `opt-level=3` while other crates use `"z"`.

| Check | Limit |
|---|---|
| Size | At most 1.5 MB (1,500,000 bytes), stripped, on Apple Silicon |
| Startup | `hello` takes at most 1 ms longer than PocketPy 2.2.1 |
| Calls | `fib` takes no longer than PocketPy, with 5% allowed for noise |
| Other speed | `loop`, `containers`, `methods`, `strings` and `churn` each take at most 1.5 times as long as PocketPy |
| Memory | Peak memory is at most 1.5 times PocketPy's for each program |
| Features | At least 24 of 25. Only `import threading` may fail. |
| Matching CPython | Every item under [Python support](#python-support) has a normal, an edge and an error test. All pass. |
| Embedding | An example runs two engines in one program, calls in both directions, and handles an exception. |
| Rust only | With the `compiler` feature on, no dependency uses `cc`, `cmake` or `bindgen`. The example also builds with `CC` and `CXX` set to a command that fails. The system linker is allowed. |
| Memory safety | The Rust tests in `kringel-vm` and `kringel-bytecode` pass under Miri, including small stored bytecode programs. |
| Damaged files | Two fuzzers run for 10 minutes each. One feeds random bytes to the loader. The other changes valid programs and runs those that load, with step and memory limits. No panic, abort or invalid memory access is allowed. |

Measure speed with `evidence/benchmark.py --require-idle`, which refuses to run on a busy machine. It compiles the programs first, outside the measured time, and takes turns between PocketPy and Kringel. The same build must pass three runs in a row, within five runs.

Report these results without a limit:

- size with the compiler included, which I expect to be about 3 MB
- size, speed and features on 64-bit ARM Linux with musl, which Kipferl ships
- lines of Rust, excluding tests
- results for MicroPython in the same runs, as a comparison with the fallback

## Tests

Each feature gets small Python programs that run on both Kringel and CPython 3.12. The output and exception type must match. The 25 checks are too few to serve as the test suite.

Kipferl's 1,725 compatibility checks mostly cover standard library modules, so they come later.

## Risks

- **Speed.** Step 1 exists to find this out cheaply.
- **Scope.** Python has many small rules. Monty has about 178,000 lines of Rust in its core crate. The plan called for a review at 30,000 lines. On 2027-01-01 Niklas approved steps 3 and 4 after [step 2](../../../evidence/step-2-results.md#other-numbers) reached 43,583 lines of Rust excluding tests.
- **Parser changes.** Ruff's parser is at version 0.0.23 and may change often. Pin the exact version and use it only in `kringel-compiler`.
- **Moving Kipferl.** Only about 1,700 of the 15,900 lines in Kipferl's Rust modules are separate from PocketPy today. The rest must be adapted, so a passing prototype is the start of that work.

## After the prototype

If it passes, write a separate design for moving Kipferl. Start with Kipferl's `core` build and its compatibility checks.

If it fails, keep the report and try MicroPython in Kipferl.

## Left to the builder

- instruction set, and whether it uses a stack or registers
- how values are packed into memory
- how attribute and global lookups are cached
- which big-integer library to use, or whether to write one
- changing the garbage collector, if measurements justify it
- internal names and file layout

Parts of Monty may be reused if their license notices are kept.
