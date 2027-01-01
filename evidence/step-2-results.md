# Step 2 result

**Decision: continue.** Kringel met every limit of step 2 in three measured runs in a row.

Step 1 showed that an engine in Rust can be faster than PocketPy, a small Python engine in C. It knew only numbers and functions. Step 2 of the [prototype design](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md) adds strings, collections, classes and attribute lookup. The question was whether Kringel stays fast and small with them.

It does. Apart from startup, the programs run between 1.8 and 4.3 times as fast as in PocketPy. Six of the seven programs need about half of its memory or less.

## Measured runs

Measured on 2027-01-01 on an Apple M2 Pro with 12 cores and macOS 27.2. One run times each program with both engines in turn and takes the median. The times include process startup. [step-2-runs.json](step-2-runs.json) has the unrounded numbers and the SHA-256 of every file.

| | Limit | Run 1 | Run 2 | Run 3 |
|---|---:|---:|---:|---:|
| Size of `kringel-run`, bytes | 1,500,000 | 1,116,928 | 1,116,928 | 1,116,928 |
| `hello`, PocketPy, ms | | 4.3 | 9.6 | 4.9 |
| `hello`, Kringel, ms | | 3.5 | 6.1 | 4.4 |
| `hello`, difference, ms | +1.0 | -0.8 | -3.5 | -0.5 |
| `fib`, PocketPy, ms | | 35.0 | 38.2 | 49.4 |
| `fib`, Kringel, ms | | 12.2 | 12.8 | 16.4 |
| `fib`, Kringel / PocketPy | 1.05 | 0.35 | 0.33 | 0.33 |
| `loop`, PocketPy, ms | | 65.4 | 68.1 | 69.2 |
| `loop`, Kringel, ms | | 16.6 | 17.4 | 16.0 |
| `loop`, Kringel / PocketPy | 1.50 | 0.25 | 0.26 | 0.23 |
| `containers`, PocketPy, ms | | 80.7 | 81.7 | 72.5 |
| `containers`, Kringel, ms | | 24.8 | 22.2 | 19.2 |
| `containers`, Kringel / PocketPy | 1.50 | 0.31 | 0.27 | 0.26 |
| `methods`, PocketPy, ms | | 35.8 | 32.6 | 35.1 |
| `methods`, Kringel, ms | | 11.4 | 11.1 | 11.3 |
| `methods`, Kringel / PocketPy | 1.50 | 0.32 | 0.34 | 0.32 |
| `strings`, PocketPy, ms | | 32.5 | 29.9 | 31.5 |
| `strings`, Kringel, ms | | 17.9 | 15.7 | 17.9 |
| `strings`, Kringel / PocketPy | 1.50 | 0.55 | 0.53 | 0.57 |
| `churn`, PocketPy, ms | | 55.3 | 58.6 | 71.1 |
| `churn`, Kringel, ms | | 20.8 | 21.7 | 24.4 |
| `churn`, Kringel / PocketPy | 1.50 | 0.38 | 0.37 | 0.34 |

The load average at the start of the runs was 6.0, 5.9, 5.7. The script measures only up to 6. The Mac was only just quiet enough, so the times differ between the runs, most of all in `hello`. The ratios differ much less, because both engines take turns.

PocketPy was built with `cc -O2 -DNDEBUG -std=c11`. In step 1, its internal checks (C assertions) were still on.

## Peak memory

The limit is 1.5 times as much as PocketPy. The table has the highest value of the three runs in MB, and the highest ratio.

| | PocketPy | Kringel | Kringel / PocketPy |
|---|---:|---:|---:|
| `hello` | 4.3 | 2.3 | 0.54 |
| `fib` | 4.3 | 2.3 | 0.55 |
| `loop` | 4.3 | 2.3 | 0.54 |
| `containers` | 15.9 | 5.0 | 0.32 |
| `methods` | 4.3 | 2.5 | 0.58 |
| `strings` | 17.1 | 16.6 | 0.98 |
| `churn` | 33.1 | 3.7 | 0.12 |

## Instructions and cycles

Instructions hardly depend on the load of the machine. These are millions, as the median of three starts.

| | Instructions, PocketPy | Instructions, Kringel | Cycles, PocketPy | Cycles, Kringel |
|---|---:|---:|---:|---:|
| `hello` | 18.6 | 16.2 | 7.5 | 6.4 |
| `fib` | 440.1 | 135.5 | 104.6 | 30.8 |
| `loop` | 568.4 | 156.9 | 162.1 | 36.1 |
| `containers` | 868.6 | 160.9 | 181.1 | 43.9 |
| `methods` | 337.1 | 93.6 | 73.4 | 21.8 |
| `strings` | 288.4 | 143.9 | 70.0 | 33.2 |
| `churn` | 624.7 | 275.6 | 138.4 | 45.8 |

## Changes for speed

- **Main loop.** Each operation is now a function that jumps straight to the next one, which the processor predicts better than one shared jump. `fib` and `loop` need almost 40% fewer cycles since then. Stable Rust does not promise such jumps, so a build script uses them only where tests showed that they work. Other builds, such as Windows, WebAssembly and builds without optimization, use a normal loop. On x86-64 Linux, that loop needed 1.3 to 1.8 times as many cycles as the main loop before this change. I did not measure it on Windows or WebAssembly.
- **Attributes.** Each place in a program remembers where it found an attribute or a method last time.
- **Memory.** Small objects come from blocks with places of equal size instead of one allocation each.

## Other numbers

These have no limit.

The command line tool `kringel`, which includes the compiler, has 2,407,744 bytes.

| Crate | Lines of Rust | Without blank and comment lines |
|---|---:|---:|
| `kringel` | 15 | 6 |
| `kringel-bytecode` | 1,392 | 1,050 |
| `kringel-cli` | 182 | 143 |
| `kringel-compiler` | 5,384 | 4,438 |
| `kringel-runner` | 133 | 86 |
| `kringel-vm` | 36,477 | 29,806 |
| All | 43,583 | 35,529 |

This counts all files in `crates/*/src` without tests, as in step 1. Step 1 had 5,562 lines. Crossing 30,000 lines triggered the [scope review](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#risks). Niklas approved steps 3 and 4 on 2027-01-01.

## Tests

- The case programs in [tests/cases](../tests/cases/README.md) give the same output as CPython 3.12, and the same error at the end.
- 5,000 random programs run in both engines whenever GitHub checks a change. Differences that we accept are in [differences.md](../docs/differences.md). To test the search itself, we planted 12 mistakes in the engine, one at a time, and it found all 12.
- Miri and AddressSanitizer, two checkers for wrong memory use, pass. The final review had found one real mistake: a program could make the engine read a number that it had already freed. Tests now look for this kind of mistake on purpose.

## Known limits

- **Missing Python.** `try`, `raise`, `with`, generators, `async`, `match`, imports and type hints such as `list[int]` or `int | None` stop a program with a clear message.
- **Long-running programs.** Each start of a program in the same engine keeps about 5 KB, and classes that a program creates are never freed. At about 65,500 classes, creating another one raises `MemoryError`.
- **After a peak.** An engine can keep memory for a while after a program needed a lot of it, and there is no function yet to clean up at once.
- **Slower than CPython.** At the last count, some operations still needed more than twice as many instructions as in CPython: tuples as dictionary keys, `property`, attributes of a class read through the class, and arithmetic with integers of 256 bits.
- **Seven small programs are not a benchmark suite.** They ran on one machine and against one PocketPy build.

## Repeat it

```sh
mise run build-pocketpy
mise run measure
```

The first command needs a C compiler, but only for PocketPy. The second waits for a quiet machine.
