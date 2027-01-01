# Kringel

Kringel is a Python engine for Rust programs. It should be small, start fast, and need no C compiler or installed Python.

This is an early prototype that tests whether the engine can be fast enough. The [newest result](evidence/step-2-results.md) is good: in seven small programs, Kringel is faster than PocketPy, a small Python engine in C. It uses about as much memory or less. The [first result](evidence/step-1-results.md) covered numbers and functions only. The repository also holds the [prototype design](docs/superpowers/specs/2026-12-31-kringel-prototype-design.md), the [plan for step 1](docs/superpowers/plans/2026-12-31-step-1-speed.md) and the [measurements](evidence/README.md) behind it.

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

Today Kringel runs functions, classes, comprehensions and all built-in types that the [design](docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#python-support) asks for, with their methods and the built-in functions. The [case programs](tests/cases/README.md) show what works.

These are still missing:

- `try` and `raise`, `with`, `match`, `async` and imports
- generators, also generator expressions such as `sum(x for x in numbers)`
- type hints such as `list[int]` and `int | None` (plain ones such as `int` work)

Kringel stops there with the message "... is not supported yet".

The result of a program should be the same as in CPython 3.12, the usual Python. The [known differences](docs/differences.md) are mostly rare cases, but the order of a `set` is one of them.

## License

[MIT](LICENSE)
