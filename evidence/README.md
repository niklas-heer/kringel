# Measurements

Two scripts compare Python engines, one for features and one for speed:

```sh
python3.12 evidence/features.py ./engine
python3.12 evidence/benchmark.py one=./engine two=./other
```

`benchmark.py` has three options:

- `--programs hello,fib` measures only the named programs.
- `--json` prints one JSON object with unrounded numbers instead of the table.
- `--require-idle` refuses to run if the load average is above half the number of cores. It checks again at the end, with a limit that is 1 higher.

A program that needs more than 10 seconds counts as failed. The slowest one needs 0.13 seconds in PocketPy on a busy Mac.

The limit at the end is higher because the benchmark itself adds load. It runs one program at a time, so it adds at most 1. The load average covers about the last minute, and a run is shorter than that. So a short burst of other work can still go unnoticed.

## Memory between runs

On Linux, build the compiler and the [host example](../crates/kringel-runner/examples/retention.rs) separately. This keeps the parser out of the measured process.

```sh
cargo build --locked --release -p kringel-cli
cargo build --locked --release -p kringel-runner --example retention
python3.12 evidence/retention.py
```

[The script](retention.py) starts a fresh process for each workload. It runs one verified program 10,000 times, loads 4,096 independent copies, holds 10,000 handles and tests four short bursts of allocations. Each process collects garbage, then runs a small program 1,000 times unless it has used all its program slots.

The columns show resident memory, peak resident memory and anonymous resident memory in KiB from Linux `/proc/self/status`. These counters are approximate. They include pages the allocator keeps for reuse. Closing the engine can free objects without reducing the reported total.

## Calls from Rust

Build the [Rust host](../crates/kringel-runner/examples/host_calls.rs) separately from the compiler. Run it on a quiet machine.

```sh
cargo build --locked --release -p kringel-cli
cargo build --locked --release -p kringel-runner --example host_calls
target/release/kringel compile evidence/host_calls.py target/host_calls.kr
target/release/examples/host_calls target/host_calls.kr
```

The example checks the results before timing. Each workload gets one warm-up call. Divide total nanoseconds by the iteration count to get the mean per operation. The first two workloads call the same Python function by name and by handle. The third copies an existing list of 1,000 nested tuples into Rust and drops it each time. The next two measure explicit collection with one live handle and with 10,000 more handles to the same function.

The host then runs the same program in the `tools` module. The last three workloads call a Python wrapper by handle. It calls a function in the main namespace, a function in `tools` or a Rust callback in `tools`. Both Python functions read their own global `offset`. The module timings include the attribute lookup.

## Comparing Kringel with PocketPy

[measure.py](measure.py) decides whether a build of Kringel meets its limits:

```sh
mise run build-pocketpy
mise run measure
```

The first command needs a C compiler, but only for PocketPy. The second measures all seven programs on a quiet machine and waits up to nine minutes for one. A run that ends on a busy machine does not count. The same build must pass three runs in a row within five.

Three optional programs measure control flow. They run only when named. Each engine runs once to warm up, then the engines alternate for seven timed runs. The benchmark checks each result against CPython. These times do not affect the seven required programs.

- `exceptions` raises and catches 50,000 instances of `ValueError` and sums their arguments.
- `generators` sums 100,000 integers from a generator.
- `with` enters a context manager 50,000 times and counts its exits. The exit method has default arguments because PocketPy calls it without the three values that CPython passes.

```sh
python3.12 evidence/benchmark.py --require-idle --programs exceptions,generators,with \
  pocketpy=evidence/build/pocketpy \
  'kringel=target/release/kringel-run|target/release/kringel compile {source} {output}'
mise run measure -- --instructions --programs exceptions,generators,with
```

| | Limit |
|---|---|
| Size of `kringel-run` | 1,500,000 bytes |
| Time of `hello` | 1 ms longer than PocketPy |
| Time of `fib` | 1.05 times PocketPy's |
| Time of the other five programs | 1.5 times PocketPy's each |
| Peak memory of each program | 1.5 times PocketPy's |

Every run is kept in `evidence/build/runs.json`. If the programs and the benchmark files are still the same, a later call continues with the saved runs. Delete that file to measure the same build again.

During development, count instructions instead. This works on a busy Mac, takes seconds and decides nothing:

```sh
mise run measure --instructions
```

It starts each program three times with `/usr/bin/time -l`. It prints the median number of instructions and the highest peak memory.

The [step 1 result](step-1-results.md) and its [runs](step-1-runs.json) come from an earlier version of this script, `step1.py`. It measured only `hello`, `fib` and `loop`, had no memory limit and allowed 1,000,000 bytes. PocketPy was built without `-DNDEBUG` then.

### PocketPy for the comparison

[build_pocketpy.sh](build_pocketpy.sh) builds PocketPy 2.2.1 with `cc -O2 -DNDEBUG -std=c11` and strips it. `-DNDEBUG` turns off its internal checks (C assertions), which makes it faster. Built on 2026-12-31 with Apple clang 21.0.0 (clang-2100.5.3.3), it has 748,168 bytes and this SHA-256:

```text
c4590f6679b68409ccbc37a014185f711e9ebec2cfc777e328eb605482989165
```

The script also writes `pocketpy.build` next to the program, with the flags and the SHA-256 of the sources and of the program. `measure.py` decides nothing if this file is missing or does not match. With `--instructions` it only prints a warning.

Another compiler version may give another program. These are the numbers of this build, counted with `--instructions`:

| | Million instructions | Peak memory in MB |
|---|---:|---:|
| `hello` | 18.5 | 4.3 |
| `fib` | 436.0 | 4.3 |
| `loop` | 569.3 | 4.3 |
| `containers` | 871.2 | 15.8 |
| `methods` | 336.9 | 4.3 |
| `strings` | 286.4 | 17.0 |
| `churn` | 631.1 | 31.1 |

## Results for five engines

Measured on 2026-12-31 on an Apple Silicon Mac. Each cell shows median time in milliseconds, including process startup, then peak memory in MB. The Mac was busy (load average 43 on 12 cores), so compare the columns with each other. The times are higher than on an idle machine.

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

- The PocketPy in these tables was built without `-DNDEBUG`, so its internal checks were on. A build with `-O3 -DNDEBUG` needs [2 to 8% fewer instructions](step-1-results.md#how-pocketpy-was-built).
- Monty and RustPython were built for size (`opt-level="z"`). A build for speed would be faster and larger.
- MicroPython needs more memory than its default for `containers` and `strings`. The larger heap may slow it down.
- Results vary with load. In three runs, `fib` took between 2.6 and 5.8 times as long on the Rust engines as on PocketPy.
- The features are small probes. A pass means one example works. It does not mean the whole feature matches CPython.
- `import threading` is one of the 25 features. RustPython was built without threads here.

## Ruff parser and nested code

Version 0.0.23 without its `stacker` feature uses Rust recursion. On the main thread's 8 MB stack, a release build parsed 1,000 nested parentheses and crashed at 5,000. It parsed 5,000 repetitions of `not`, `**1`, `lambda:` and `1 if 1 else`, and crashed at 20,000. A chain of 200,000 `+1` parsed, then crashed while the syntax tree was dropped.

With the target set to Python 3.12, parsing `t'x'` still succeeds. The problem appears only in `unsupported_syntax_errors()`.
