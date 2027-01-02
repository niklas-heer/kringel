# Kringel

Kringel is a Python engine for Rust programs. It should be small, start fast, and need no C compiler or installed Python.

The stripped runner is 1.37 MB on Apple Silicon. In the [latest measurements](evidence/step-4-results.md#final-mac-measurements), it passed 24 of 25 Python feature checks and ran all seven main programs faster than PocketPy, a small Python engine in C. Kringel also ran the generator and `with` benchmarks faster. PocketPy caught exceptions faster.

The [prototype design](docs/superpowers/specs/2026-12-31-kringel-prototype-design.md) sets the limits. The [initial measurements](evidence/README.md), [step 1](evidence/step-1-results.md), [step 2](evidence/step-2-results.md) and [step 3](evidence/step-3-results.md) show how we chose and tested them.

The [experimental script host](evidence/kipferl.md) runs three example scripts from [Kipferl](https://github.com/niklas-heer/kipferl), which turns Python command-line scripts into single executables. PocketPy remains Kipferl’s default.

A *Kringel* is a ring-shaped pastry in German, and also a coil or squiggle.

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

Use `with` for context managers and `match` for patterns and guards. Generators support `send`, `throw`, `close` and `yield from`. Generator expressions such as `sum(x for x in numbers)` work too.

Calling an `async def` function creates a coroutine. Python code can drive it with `send`, `throw` and `close`. It can suspend during `await` or `async with`. Kringel has no event loop.

With the `compiler` feature, Python can call `eval`, `exec` and `compile`. For example, `code = compile("price * units", "cost.py", "eval")` creates a reusable code object. Call `eval(code, {"price": 7, "units": 6})` to get 42. A function created by `exec` keeps its globals when the call returns.

The standalone runner can load the same stored program. Calling a compiler built-in there raises `RuntimeError` with instructions for enabling the compiler. To limit a stored program to one million steps and 8 MiB of engine storage, run `kringel-run --limits 1000000 8388608 program.kringel`.

Absolute imports look up modules in a private registry for each engine. The command-line programs start with an empty registry. They raise `ModuleNotFoundError` for unknown names, including standard library modules.

Kringel reports unsupported syntax for async generators, async comprehensions, `async for`, relative imports, star imports and future imports. It also excludes exception groups, `except*`, generic type parameters, `type` statements and unpacking generic aliases.

The result of a program should be the same as in CPython 3.12, the usual Python. The [known differences](docs/differences.md) are mostly rare cases, but the order of a `set` is one of them.

## Call Python from Rust

The [embedding example](crates/kringel/examples/embed/main.rs) loads [one Python program](crates/kringel/examples/embed/greet.py) into two engines. Each engine has its own counter and its own [Rust function](crates/kringel/examples/embed/tools.rs) for `tools.shout`. Run the example with the compiler enabled or give it a compiled file.

```sh
cargo run -p kringel --example embed --features compiler
target/release/kringel compile crates/kringel/examples/embed/greet.py target/greet.kringel
cargo run -p kringel --example embed --no-default-features -- target/greet.kringel
```

Use `engine.call("greet", ("Ada",))` to call a Python function by name. The Rust result type tells Kringel how to convert the return value. Use `Module::function` to expose a Rust closure to Python. Use `Module::try_function` if it needs to raise a Python exception or call back into Python through a `Context`.

Register a module with `engine.register(module)`. Pass the returned handle to `engine.run_in(&module, &program)` to define Python functions there. They continue to read and write that module's globals when another module calls them.

To run the same Python file many times, keep the value returned by `kringel::load` or `kringel::compile`. Each engine links the verified program once per module and executes its body on every run. Clones share a slot. Loading the same bytes again takes another slot. An engine keeps up to 4,096 program and module pairs by default. Change this with `EngineBuilder::program_limit`. At the limit, a new pair returns `RunError::Limit(Limit::Programs)`. Previously linked pairs still work.

In Rust, `engine.get("name")` returns a handle to the current object. The object stays alive while the engine and at least one handle exist, even if Python reassigns the name. Use `handle.belongs_to(&engine)` to check which engine owns it.

Call `engine.collect()` to reclaim unreachable objects and run pending generator cleanup. Use `engine.flush()` to flush the output writer. At shutdown, call `engine.close()` to run any remaining generator cleanup. Dropping the engine only frees its storage. Both command-line programs call `close` before flushing output.

Use `Engine::builder().step_limit(100_000).build()?` to limit how much work one call can do. Each Python instruction, transfer to an exception handler, item processed by a native loop and finalizer started costs one step. Converting a list or dictionary between Rust and Python also costs one step per entry. Python calls made inside a Rust callback share the same budget. The next call from the host starts with a fresh budget.

When the budget runs out, Kringel returns `RunError::Limit(Limit::Steps)`. Python cannot catch it. A step budget does not limit elapsed time. A Rust callback doing blocking work can check `Context::check_stop()` for a stop request from another thread.

Use `Engine::builder().memory_limit(8 * 1024 * 1024).build()?` to give the engine 8 MiB. Setup counts toward the limit. The budget covers Python objects, linked code, caches, stacks of Python frames, handles and spare capacity. When a buffer grows, the old and new buffers must both fit until the copy finishes.

The budget persists across calls. If a reservation fails, Kringel returns `RunError::Limit(Limit::Memory)`. Python cannot catch it. Earlier assignments still stand. Drop unused handles and call `engine.collect()?` to reclaim unreachable objects.

Process memory can be higher. The budget excludes allocator overhead, thread stacks, host inputs and outputs, writer buffers, Rust closure captures and temporary workspace such as the compiler's scratch space.

Rust callers can inspect an uncaught error through `PythonError`. Its `type_name` names the Python class. Its `kind` is `Some(ErrorKind)` for a built-in exception and `None` for a user-defined class. The traceback and the chain of earlier errors remain available after the engine is dropped.

## License

[MIT](LICENSE)
