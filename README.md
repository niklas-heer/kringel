# Kringel

Kringel is a Python engine for Rust programs. It should be small, start fast, and need no C compiler or installed Python.

This is an early prototype that tests whether the engine can be fast enough. The [first result](evidence/step-1-results.md) is good: in three small programs, Kringel is faster than PocketPy, a small Python engine in C. Most of Python is still missing. The repository also holds the [prototype design](docs/superpowers/specs/2026-12-31-kringel-prototype-design.md), the [plan for step 1](docs/superpowers/plans/2026-12-31-step-1-speed.md) and the [measurements](evidence/README.md) behind it.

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

Today Kringel runs functions, `if`, `while`, integers of any size and `print`. It can print strings but not join or order them, and it stops with an error at anything else, such as lists, classes and imports.

## License

[MIT](LICENSE)
