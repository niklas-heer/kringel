# Step 1 result

**Decision: continue.** Kringel met every limit of step 1 in three measured runs in a row. It needed no optimization attempts.

Step 1 of the [prototype design](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md) asks whether a Python engine in Rust can be about as fast as PocketPy, a small Python engine in C. For these three programs it is faster. [Limits of this result](#limits-of-this-result) says what that does not show.

## Measured runs

Measured on 2026-12-31 on an Apple M2 Pro with 12 cores and macOS 27.2.1. One run times each program with both engines in turn and takes the median: 31 rounds for `hello`, 9 for `fib` and `loop`. The times include process startup.

| | Limit | Run 1 | Run 2 | Run 3 |
|---|---:|---:|---:|---:|
| Size of `kringel-run`, bytes | 1,000,000 | 385,904 | 385,904 | 385,904 |
| `hello`, PocketPy, ms | | 3.582 | 3.727 | 3.687 |
| `hello`, Kringel, ms | | 2.986 | 3.380 | 3.117 |
| `hello`, difference, ms | +1.000 | -0.596 | -0.346 | -0.570 |
| `fib`, PocketPy, ms | | 36.655 | 36.439 | 36.661 |
| `fib`, Kringel, ms | | 13.856 | 14.002 | 13.896 |
| `fib`, Kringel / PocketPy | 1.050 | 0.378 | 0.384 | 0.379 |
| `loop`, PocketPy, ms | | 51.592 | 51.636 | 52.320 |
| `loop`, Kringel, ms | | 15.768 | 15.985 | 15.791 |
| `loop`, Kringel / PocketPy | 1.500 | 0.306 | 0.310 | 0.302 |

The Mac was only just quiet enough. The load average was 5.98, and on 12 cores the script measures up to 6. The three runs followed each other within seconds, so all of them saw this same value. An earlier call waited nine minutes and measured nothing, because the load never fell below 6.2.

All three runs used the same files:

| File | SHA-256 |
|---|---|
| `kringel-run` | `87eec8301a4401844a4fa883fa8f42a6387ad51941635166699d21253fff3374` |
| `kringel` | `099773970a7105e093dcc6da666d3ee7d80ed7b29332803819bed1806de0f671` |
| PocketPy 2.2.1 | `e528c2a12f45cf20061f5c7e2ad38c390151a44011fb77785a5a9080c5412a22` |

## Optimization attempts

None. The plan allows up to three, but only if a limit is missed.

## Other numbers

These have no limit in step 1.

| | PocketPy | Kringel |
|---|---:|---:|
| Highest peak memory in the three runs, MB | 4.3 | 2.0 |
| Size with the compiler included, bytes | 715,496 | 1,609,984 |
| Instructions for `hello`, millions | 18.7 | 14.9 |
| Instructions for `fib`, millions | 480.1 | 162.9 |
| Instructions for `loop`, millions | 584.2 | 210.6 |

PocketPy always includes its compiler. For Kringel, the size with the compiler is that of `kringel`, the command line tool.

The instructions are the "instructions retired" that `/usr/bin/time -l` reports, as the median of three starts. Other programs on the Mac hardly change this number.

Kringel has 5,296 lines of Rust without tests. Without blank lines and comment lines, it is 4,082. This counts all files in `crates/*/src`, without the modules marked `#[cfg(test)]` and without the `tests` folders.

| Crate | Lines | Without blank and comment lines |
|---|---:|---:|
| `kringel-vm` | 2,432 | 1,792 |
| `kringel-compiler` | 1,679 | 1,387 |
| `kringel-bytecode` | 856 | 668 |
| `kringel-cli` | 182 | 143 |
| `kringel-runner` | 133 | 86 |
| `kringel` | 14 | 6 |

## Measured on a busy Mac

This run does not count for the decision. The load average was 28.9, and `--require-idle` was off. Each cell shows the median time in milliseconds, then peak memory in MB.

| | PocketPy | Kringel |
|---|---:|---:|
| `hello` | 8.3 / 4.3 | 7.4 / 2.0 |
| `fib` | 45.3 / 4.3 | 19.3 / 2.0 |
| `loop` | 55.4 / 4.3 | 17.9 / 2.0 |

## Limits of this result

- **Kringel does less at startup.** Strings can only be printed, and there are no collections, classes or modules yet. PocketPy sets all of these up before it runs a program. I expect the lead in `hello` to shrink.
- **Kringel will grow.** Its size covers only what step 1 needs. PocketPy's 715,496 bytes cover far more Python.
- **Kringel gets compiled files.** PocketPy also reads and compiles the source in the measured time. These programs have at most nine lines, so this should matter little, but I did not measure it.
- **Three small programs are not a benchmark suite.** They test startup, function calls and integer loops. Step 2 measures collections, methods, strings and memory use.
- **One machine and one PocketPy build.** PocketPy was built with `-O2`, as in the earlier [measurements](README.md). Other options or processors may give other ratios.

## Repeat it

```sh
mise run build-pocketpy
mise run step1
```

The first command needs a C compiler, but only for PocketPy. The second waits up to nine minutes for a quiet machine. It keeps its runs in `evidence/build/step1-runs.json` and continues there if the programs are still the same. Delete that file to measure the same build again.
