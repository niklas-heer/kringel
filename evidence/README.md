# Measurements

Measured on 2026-12-31 on an Apple Silicon Mac. Two scripts produce the feature and speed results:

```sh
python3.12 evidence/features.py ./engine
python3.12 evidence/benchmark.py one=./engine two=./other
```

`benchmark.py` has three options:

- `--programs hello,fib` measures only the named programs.
- `--json` prints one JSON object with unrounded numbers instead of the table.
- `--require-idle` refuses to run if the load average is above half the number of cores.

`step1.py` uses all three to compare Kringel with PocketPy. The [step 1 result](step-1-results.md) has its numbers and the decision, and [step-1-runs.json](step-1-runs.json) has every run with unrounded numbers.

## Results

Each cell shows median time in milliseconds, including process startup, then peak memory in MB. The Mac was busy (load average 43 on 12 cores), so compare the columns with each other. The times are higher than on an idle machine.

| | PocketPy | MicroPython | Monty | RustPython | python-rs |
|---|---:|---:|---:|---:|---:|
| Size in bytes | 715,496 | 685,224 | 10,311,904 | 13,235,760 | 889,608 |
| Features, of 25 | 6 | 20 | 22 | 24 | 4 |
| `hello` | 9.4 / 4.3 | 9.2 / 3.2 | 10.2 / 4.2 | 35.8 / 15.8 | 9.0 / 2.3 |
| `fib` | 55.7 / 4.2 | 71.5 / 3.2 | 244.0 / 4.3 | 321.2 / 15.8 | 200.0 / 2.4 |
| `loop` | 92.1 / 4.3 | 98.8 / 3.2 | 358.2 / 4.3 | 616.2 / 15.7 | 155.9 / 2.3 |
| `containers` | 127.7 / 15.8 | 71.4 / 5.3 | 300.0 / 11.9 | 450.0 / 30.0 | failed |
| `methods` | 52.2 / 4.3 | 57.1 / 3.2 | 419.5 / 4.6 | 275.3 / 15.7 | 222.0 / 49.3 |
| `strings` | 49.1 / 17.7 | 223.9 / 25.5 | 146.8 / 9.7 | 144.8 / 40.7 | failed |
| `churn` | 83.4 / 32.2 | 104.4 / 28.8 | 720.8 / 29.1 | 749.1 / 18.4 | 185.9 / 106.5 |

Kipferl 0.7.2's released `core` runtime uses PocketPy 2.1.3. It is 1,147,024 bytes and passes 4 of 25 features.

An earlier run on a quieter machine gave these times:

| | PocketPy | MicroPython | Monty | RustPython |
|---|---:|---:|---:|---:|
| `hello` | 3.5 | 3.3 | 3.7 | 15.1 |
| `fib` | 35.3 | 38.6 | 144.2 | 179.3 |

Two small Rust programs, built for size, show what the parser costs:

| Program | Bytes |
|---|---:|
| Prints one line | 392,128 |
| Parses a file with `ruff_python_parser` 0.0.23 | 1,711,008 |

## Versions and builds

| Engine | Version | Build |
|---|---|---|
| PocketPy | 2.2.1 | `cc -O2 -std=c11`, stripped, with [this host program](embedders/pocketpy.c) |
| MicroPython | commit `8901e00` | Unix port, `standard` variant, run with `-X heapsize=64m` for speed |
| Monty | commit `14ddf4b` | Rust 1.100.1, built for size, with [this host program](embedders/monty.rs) |
| RustPython | tag `2026-12-28-main-114` | Rust 1.100.1, built for size, no standard library, with [this host program](embedders/rustpython.rs) |
| python-rs | 0.2.0 | Rust 1.100.1, `opt-level=3` |

## Limits

- PocketPy was built without `-DNDEBUG`, so its internal checks (C assertions) were on. A build with `-O3 -DNDEBUG` needs [2 to 8% fewer instructions](step-1-results.md#how-pocketpy-was-built).
- Monty and RustPython were built for size (`opt-level="z"`). A build for speed would be faster and larger.
- MicroPython needs more memory than its default for `containers` and `strings`. The larger heap may slow it down.
- Results vary with load. In three runs, `fib` took between 2.6 and 5.8 times as long on the Rust engines as on PocketPy.
- The features are small probes. A pass means one example works. It does not mean the whole feature matches CPython.
- `import threading` is one of the 25 features. RustPython was built without threads here.

## Ruff parser and nested code

Version 0.0.23 without its `stacker` feature uses Rust recursion. On the main thread's 8 MB stack, a release build parsed 1,000 nested parentheses and crashed at 5,000. It parsed 5,000 repetitions of `not`, `**1`, `lambda:` and `1 if 1 else`, and crashed at 20,000. A chain of 200,000 `+1` parsed, then crashed while the syntax tree was dropped.

With the target set to Python 3.12, parsing `t'x'` still succeeds. The problem appears only in `unsupported_syntax_errors()`.
