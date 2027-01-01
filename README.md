# Kringel

Kringel is a Python engine for Rust programs. It should be small, start fast, and need no C compiler or installed Python.

This early prototype runs seven small programs faster than PocketPy, a small Python engine in C. In the [latest measurements](evidence/step-3-results.md), the runner was 1.23 MB and passed 23 of 25 Python feature checks. Kringel also ran the generator and `with` benchmarks faster. PocketPy caught exceptions faster.

The [prototype design](docs/superpowers/specs/2026-12-31-kringel-prototype-design.md) sets the limits. The [initial measurements](evidence/README.md), [step 1](evidence/step-1-results.md) and [step 2](evidence/step-2-results.md) show how we chose and tested them.

Its first user would be [Kipferl](https://github.com/niklas-heer/kipferl), which turns Python command-line scripts into single executables. A *Kringel* is a ring-shaped pastry in German, and also a coil or squiggle.

## Try it

With [rustup](https://rustup.rs) installed, build both programs, one after the other:

```sh
cargo build --release -p kringel-cli
cargo build --release -p kringel-runner
```

Then run a Python file directly, or compile it first. `kringel-run` is the small program without a parser and runs only compiled files.

```sh
target/release/kringel run evidence/benchmarks/fib.py
target/release/kringel compile evidence/benchmarks/fib.py target/fib.kringel
target/release/kringel-run target/fib.kringel
```

The runner reads format 3. If you compiled a file with an earlier version, compile it again from the Python source.

Today Kringel runs functions, classes, comprehensions and all built-in types that the [design](docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#python-support) asks for, with their methods and the built-in functions. The [case programs](tests/cases/README.md) show what works.

Python programs can use `try`, `except`, `else` and `finally`, raise exceptions with a cause and define their own exception classes. Type hints such as `list[int]` and `int | None` also work as ordinary expressions.

Generators can receive values with `send`, handle errors from `throw` and run cleanup on `close`. Generator expressions such as `sum(x for x in numbers)` work too. A generator can suspend inside a `with` block or a `match` guard.

In Rust, call `Engine::close` to run any remaining generator cleanup. Dropping the engine only frees its storage. Both command-line programs call `close` before flushing output.

Rust callers can inspect an uncaught error through `PythonError`. Its `type_name` names the Python class. Its `kind` is `Some(ErrorKind)` for a built-in exception and `None` for a user-defined class. The traceback and the chain of earlier errors remain available after the engine is dropped.

Kringel still lacks support for

- `yield from`, `async`, `await` and imports
- exception groups and `except*`, generic type parameters, `type` statements and unpacking generic aliases

Kringel stops there with the message "... is not supported yet".

The result of a program should be the same as in CPython 3.12, the usual Python. The [known differences](docs/differences.md) are mostly rare cases, but the order of a `set` is one of them.

## License

[MIT](LICENSE)
