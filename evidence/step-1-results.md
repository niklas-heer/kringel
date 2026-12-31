# Step 1 result

**Decision: continue.** Kringel met every limit of step 1 in three measured runs in a row. It needed no optimization attempts.

Two builds were measured, before and after the last fixes. Both passed. The main numbers belong to the final build.

Step 1 of the [prototype design](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md) asks whether a Python engine in Rust can be about as fast as PocketPy, a small Python engine in C. For these three programs it is faster. [Limits of this result](#limits-of-this-result) says what that does not show.

## Measured runs

Measured on 2026-12-31 on an Apple M2 Pro with 12 cores and macOS 27.2.1. One run times each program with both engines in turn and takes the median: 31 rounds for `hello`, 9 for `fib` and `loop`. One more round comes first and is discarded. The times include process startup. [step-1-runs.json](step-1-runs.json) has the unrounded numbers.

| | Limit | Run 1 | Run 2 | Run 3 |
|---|---:|---:|---:|---:|
| Size of `kringel-run`, bytes | 1,000,000 | 385,904 | 385,904 | 385,904 |
| `hello`, PocketPy, ms | | 3.975 | 3.901 | 3.483 |
| `hello`, Kringel, ms | | 3.679 | 3.352 | 2.983 |
| `hello`, difference, ms | +1.000 | -0.296 | -0.550 | -0.499 |
| `fib`, PocketPy, ms | | 36.960 | 37.299 | 37.355 |
| `fib`, Kringel, ms | | 13.980 | 14.236 | 13.874 |
| `fib`, Kringel / PocketPy | 1.050 | 0.378 | 0.382 | 0.371 |
| `loop`, PocketPy, ms | | 50.508 | 51.088 | 50.392 |
| `loop`, Kringel, ms | | 15.992 | 16.392 | 15.675 |
| `loop`, Kringel / PocketPy | 1.500 | 0.317 | 0.321 | 0.311 |

The Mac was only just quiet enough. The load average was about 6.0, and on 12 cores the script measures up to 6. The three runs followed each other within seconds, so all of them saw about the same load.

All three runs used the same files:

| File | SHA-256 |
|---|---|
| `kringel-run` | `a8e4296513c005a4559e92c5acc867fb69ca0bfd72c42956ba723e7e03e7dd0b` |
| `kringel` | `4f44a6958a9c0657526f9b7151d356ce4a18ad306de35026c3e40ba8514c746b` |
| PocketPy 2.2.1 | `e528c2a12f45cf20061f5c7e2ad38c390151a44011fb77785a5a9080c5412a22` |

## The first build

The first build also passed three runs in a row. The final review then found that a request to stop a script at its very end could stop the next script instead. Fixing that changed `kringel-run`, so I measured again.

| | Run 1 | Run 2 | Run 3 |
|---|---:|---:|---:|
| `hello`, difference, ms | -0.596 | -0.346 | -0.570 |
| `fib`, Kringel / PocketPy | 0.378 | 0.384 | 0.379 |
| `loop`, Kringel / PocketPy | 0.306 | 0.310 | 0.302 |

Its size was the same. Its `kringel-run` has the SHA-256 `87eec8301a4401844a4fa883fa8f42a6387ad51941635166699d21253fff3374`.

The number of instructions hardly depends on the load. These are millions of "instructions retired", which `/usr/bin/time -l` reports, as the median of three starts:

| | PocketPy | Kringel, first build | Kringel, final build |
|---|---:|---:|---:|
| `hello` | 18.7 | 14.9 | 15.0 |
| `fib` | 475.6 | 162.9 | 163.2 |
| `loop` | 584.4 | 210.6 | 210.1 |

## Optimization attempts

None. The plan allows up to three, but only if a limit is missed.

## Other numbers

These have no limit in step 1.

| | PocketPy | Kringel |
|---|---:|---:|
| Highest peak memory in the three runs, MB | 4.3 | 2.0 |
| Size with the compiler included, final build, bytes | 715,496 | 1,610,000 |

PocketPy always includes its compiler. For Kringel, the size with the compiler is that of `kringel`, the command line tool.

The final build of Kringel has 5,562 lines of Rust without tests. Without blank lines and comment lines, it is 4,280. This counts all files in `crates/*/src`, without the modules marked `#[cfg(test)]` and without the `tests` folders.

| Crate | Lines | Without blank and comment lines |
|---|---:|---:|
| `kringel-vm` | 2,457 | 1,799 |
| `kringel-compiler` | 1,920 | 1,578 |
| `kringel-bytecode` | 856 | 668 |
| `kringel-cli` | 182 | 143 |
| `kringel-runner` | 133 | 86 |
| `kringel` | 14 | 6 |

## Measured on a busy Mac

This run of the first build does not count for the decision. The load average was 28.9, and `--require-idle` was off. Each cell shows the median time in milliseconds, then peak memory in MB.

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
- **One machine and one PocketPy build.** Other processors or build options may give other ratios. The next section has numbers for one other build.

## How PocketPy was built

PocketPy was built with `cc -O2 -std=c11`, as in the earlier [measurements](README.md). This leaves out `-DNDEBUG`, so PocketPy's internal checks (C assertions) were on during all runs above. They cost time.

A separate check built PocketPy with `-O3 -DNDEBUG` and counted instructions, with one start each:

| Millions of instructions | PocketPy, `-O3 -DNDEBUG` | Kringel, first build | Kringel / PocketPy |
|---|---:|---:|---:|
| `fib` | 440.1 | 163.7 | 0.37 |
| `loop` | 572.5 | 210.1 | 0.37 |

Kringel still needs about 0.37 times as many instructions. I did not time this build.

## Repeat it

```sh
mise run build-pocketpy
mise run step1
```

The first command needs a C compiler, but only for PocketPy. The second waits up to nine minutes for a quiet machine. It keeps the runs of every build in `evidence/build/step1-runs.json`. If the programs and the benchmark files are still the same, it continues with the saved runs. Delete that file to measure the same build again.
