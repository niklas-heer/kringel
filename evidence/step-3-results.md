# Step 3 measurements

**Step 3 passed on 2027-01-02.** The 1,266,800-byte runner met every size, speed and memory limit in [three consecutive runs](step-3-row-5-runs.json). It passed 24 of 25 feature checks. Only `import threading` failed, as the [plan](../docs/superpowers/plans/2027-01-01-step-3-control-flow.md) allows. The [checks after review](#checks-after-review) and [final measurements](#final-measurements) support proceeding to step 4, the Rust embedding API.

## Exception objects and bytecode format 3

On 2027-01-01, build `be960ff` passed the [size, speed and memory limits](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#pass-or-stop) in [three consecutive runs](step-3-row-1-runs.json) against PocketPy on a 12-core Apple M2 Pro. The same runner and compiler served all three runs.

| Apple Silicon build | [First speed round](speed-round-1-results.md) | After tasks 1 and 2 | Added bytes |
|---|---:|---:|---:|
| Runner | 1,133,488 | 1,200,320 | 66,832 |
| Compiler | 2,424,320 | 2,458,032 | 33,712 |

The runner grew 12,832 bytes more than the 54,000 we estimated. On this Mac, `size -m` showed 40,960 more bytes of machine code. Other sections grew by 20,185 bytes, mostly in the constant and writable data segments. Page alignment and file metadata account for the remaining 5,687 bytes. The bytecode changes alone added 8,812 bytes of section contents. Most of the growth came from adding exception types and preserving errors across calls.

The runner has 299,680 bytes left under the 1,500,000-byte limit. We kept the estimates for the remaining tasks at 154,000 bytes in total. That leaves 145,680 bytes for step 4 and further overruns.

We also [compared the two builds directly](step-3-row-1-comparison.json). Each build compiled the same seven programs with its own compiler. We alternated which build ran first across seven trials. The median paired increase for `hello` was 0.028 ms including startup. We estimated up to 0.15 ms. The median change for each longer program was at most 1.1% of its earlier time.

## Exception handling and type hints

Build `2cd598b` passed [three more runs](step-3-row-2-runs.json) on the same Mac on 2027-01-01. The runner grew by 16,656 bytes to 1,216,976 bytes. The compiler grew by 49,760 bytes to 2,507,792 bytes. The runner has 283,024 bytes left under the limit.

Both source and compiled files passed the same 20 of 25 feature checks. The new passes cover `raise from` and the context of a second exception. The five remaining checks cover generator expressions, `async def`, sending to a generator, `finally` in a generator and importing `threading`. The prototype excludes threads.

Across [seven alternating trials](step-3-row-2-comparison.json) against the previous build, the median paired time rose by 1.65% for `fib` and 0.83% for `methods`. The plan allowed 3% for each. The loop took 0.11% less time. We also passed `len` into a function that summed 500,000 calls on the same two-item list. The median time including startup went from 7.10 to 6.70 ms. Each pair of times in `native_calls_ms` lists the earlier build first.

The [exception benchmark](benchmarks/exceptions.py) raises and catches 50,000 instances of `ValueError`. Both engines printed the same sum as CPython. These seven timed runs establish the first Kringel baseline for this program. They are separate from the seven required programs.

| Engine | Median time | Peak memory | Million instructions |
|---|---:|---:|---:|
| PocketPy | 16.13 ms | 16.6 MB | 159.3 |
| Kringel | 19.01 ms | 3.8 MB | 282.2 |

We counted instructions separately with `mise run measure -- --instructions --programs exceptions`. The [measurement guide](README.md) gives both commands.

## Generators, context managers and pattern matching

Build `be20418` passed [three consecutive runs](step-3-row-3-runs.json) on the same Mac on 2027-01-01. The runner grew by 16,688 bytes to 1,233,664 bytes. That leaves 266,336 bytes under the limit. The compiler grew by 33,344 bytes to 2,541,136 bytes.

Source and compiled files passed the same 23 of 25 feature checks. The new passes cover generator expressions, `send` and `finally` in a generator. Only `async def` and `import threading` failed. The [case programs](../tests/cases/README.md) also check cleanup when a generator closes inside a `with` block and a `match` guard that suspends the generator.

In [seven alternating trials](step-3-row-3-comparison.json) against the previous build, the median paired time rose by 0.68% for `fib`, 0.40% for `containers` and 1.37% for `churn`. The time for `methods` fell by 2.10%. A 1.22% increase seen when testing `with` alone did not repeat in longer trials or in the combined build.

The three additional programs gave the same output in Kringel, PocketPy and CPython. Times include startup. Each time is the median of seven runs. We counted instructions separately. The [generator loop](benchmarks/generators.py) yields 100,000 values. The [context manager](benchmarks/with.py) enters and exits 50,000 times.

| Program | PocketPy time | Kringel time | PocketPy peak | Kringel peak | PocketPy million instructions | Kringel million instructions |
|---|---:|---:|---:|---:|---:|---:|
| Exceptions | 16.14 ms | 18.91 ms | 16.1 MB | 3.8 MB | 160.4 | 283.5 |
| Generators | 9.33 ms | 6.49 ms | 4.3 MB | 2.5 MB | 103.0 | 71.8 |
| Context managers | 10.15 ms | 8.29 ms | 4.3 MB | 3.8 MB | 107.0 | 101.2 |

## Imports, delegation and coroutines

On 2027-01-01, build `28a1033` passed the [first three runs](step-3-row-4-runs.json) on the same Mac. The runner grew by 16,592 bytes, leaving 249,744 bytes under the limit. The compiler grew by 16,624 bytes to 2,557,760 bytes. The runner has no dependency on Ruff.

Source and compiled files passed the same [24 of 25 feature checks](step-3-row-4-comparison.json). The only failure was `import threading`. The prototype has no threads or standard library. The [module tests](../crates/kringel-vm/src/tests/modules.rs) register modules directly in the VM. The public API follows in step 4.

Each time below is the median of the three run medians and includes startup. Memory is the highest peak across the runs.

| Program | PocketPy time | Kringel time | PocketPy peak | Kringel peak |
|---|---:|---:|---:|---:|
| `hello` | 3.67 ms | 3.34 ms | 4.3 MB | 2.4 MB |
| `fib` | 33.50 ms | 11.92 ms | 4.3 MB | 2.4 MB |
| `loop` | 50.10 ms | 13.43 ms | 4.3 MB | 2.4 MB |
| `containers` | 56.21 ms | 15.68 ms | 15.8 MB | 5.2 MB |
| `methods` | 24.00 ms | 8.83 ms | 4.3 MB | 2.7 MB |
| `strings` | 23.77 ms | 12.46 ms | 18.2 MB | 16.8 MB |
| `churn` | 44.46 ms | 16.73 ms | 31.8 MB | 3.9 MB |

In [seven alternating trials](step-3-row-4-comparison.json) against the previous build, the paired median for `hello` fell by 0.012 ms. The time for `containers` rose by 0.31%. Both changes were within the estimates.

The three additional programs gave the same output in CPython, PocketPy and Kringel. Each Kringel time stayed within 5% of its first baseline. The [measurement guide](README.md) explains how to time these programs and count instructions separately.

| Program | PocketPy time | Kringel time | PocketPy peak | Kringel peak | PocketPy million instructions | Kringel million instructions |
|---|---:|---:|---:|---:|---:|---:|
| Exceptions | 16.45 ms | 19.16 ms | 16.1 MB | 3.8 MB | 160.0 | 283.9 |
| Generators | 9.24 ms | 6.80 ms | 4.3 MB | 2.5 MB | 103.0 | 75.7 |
| Context managers | 10.03 ms | 8.32 ms | 4.3 MB | 3.8 MB | 107.4 | 101.1 |

The Rust source grew from 44,134 lines at `6ed0e98` to 49,053 lines. Excluding blank lines and lines starting with a comment gives 40,452 lines. Both counts cover `crates/*/src` and omit test files, test directories and inline test modules.

### Execution checks

The Linux checks passed in both release dispatch modes. The suite includes 2,811 Python cases. AddressSanitizer passed 451 test results and a separate run of 500 random programs with forced collection.

The [comparison tool](../scripts/compare_random.py) ran 5,000 control-flow programs at seed 3 with collection at every opportunity. All 5,000 matched CPython 3.12, including caught exceptions, cleanup order, output and final errors.

The first run of the ordinary mix at seed 1 produced one invalid program. Case 182 tried to call a method on a bare integer literal. We fixed the generator in `c92cfe9` and repeated all 5,000 programs. Of these, 4,414 matched CPython, 449 reached explicitly unsupported features and 137 checked memory only. There were no unexpected differences.

## Checks after review

Two independent reviews found ten distinct issues. We reproduced them before changing the code. The regression tests cover which generator receives an exception, when `throw` constructs it, and which value completes `yield from`. They also check exception types, attribute lookup details and the first traceback line of a decorated generator.

The [host tests](../crates/kringel-cli/tests/memory.rs) check that a stop during an output failure preserves the error without running Python to print it. Closing a chain of generators now starts with the outer generator so it can catch errors from the child. The [VM tests](../crates/kringel-vm/src/interpreter/tests.rs) check that cleanup waits for space on the stack and that a stop during cleanup cannot interrupt the next run.

Build `1fb1044` passed 2,821 Python cases in both release dispatch modes. AddressSanitizer passed 453 test results and 500 generated programs with forced collection. Miri passed all 544 tests in the main suite and 61 heap tests with slab allocation.

The [control-flow generator](../scripts/random_programs/control_flow.py) now varies which generator handles the error. It also passes exception classes to custom iterators and closes children independently of their parents. All 5,000 programs at seed 3 matched CPython 3.12 with forced collection. At seed 1 the ordinary mix gave 4,414 matches, 449 expected unsupported cases and 137 memory-only checks. Neither run found an unexpected difference.

Build `1fb1044` has 49,294 lines of Rust under `crates/*/src` excluding tests. Removing blank lines and lines that start with a comment leaves 40,651 lines.

## Final measurements

We measured commit `4f83b86` on the same 12-core Apple M2 Pro. Only the report changed after the [tested runtime](https://github.com/niklas-heer/kringel/actions/runs/53207971712) at `1fb1044`. Both source and compiled files passed the same [24 feature checks](step-3-row-5-comparison.json) on macOS and Linux. The prototype excludes threads.

The review fixes added 16,544 bytes to the runner, leaving 233,200 bytes under the limit. The compiler grew by 16,528 bytes to 2,574,288 bytes. The Mac was busy after compilation, so we waited before timing the saved binaries. The first three timed runs passed. We verified the hashes of both binaries, PocketPy and the benchmark files against the [raw runs](step-3-row-5-runs.json).

Kringel took less time than PocketPy on all seven required programs. Times include startup. Each time is the median of the three run medians. Memory is the highest peak across the runs.

| Program | PocketPy time | Kringel time | PocketPy peak | Kringel peak |
|---|---:|---:|---:|---:|
| `hello` | 3.75 ms | 3.39 ms | 4.3 MB | 2.4 MB |
| `fib` | 33.55 ms | 11.58 ms | 4.3 MB | 2.5 MB |
| `loop` | 49.58 ms | 13.03 ms | 4.3 MB | 2.5 MB |
| `containers` | 56.14 ms | 15.67 ms | 15.8 MB | 5.2 MB |
| `methods` | 23.93 ms | 8.71 ms | 4.3 MB | 2.7 MB |
| `strings` | 23.35 ms | 12.08 ms | 17.0 MB | 16.8 MB |
| `churn` | 44.16 ms | 16.64 ms | 32.8 MB | 3.9 MB |

In [seven alternating trials](step-3-row-5-comparison.json) against `28a1033`, the median paired time for `hello` rose by 0.039 ms. The median paired change was under 1% in either direction for each of the six longer programs.

PocketPy caught exceptions faster. Kringel ran the generator loop and context managers faster. Each Kringel time stayed within 5% of its first baseline. These [additional programs](README.md) use the median of seven timed runs. We counted instructions separately.

| Program | PocketPy time | Kringel time | PocketPy peak | Kringel peak | PocketPy million instructions | Kringel million instructions |
|---|---:|---:|---:|---:|---:|---:|
| Exceptions | 15.81 ms | 19.18 ms | 16.6 MB | 3.8 MB | 160.1 | 288.5 |
| Generators | 9.58 ms | 6.71 ms | 4.3 MB | 2.6 MB | 103.1 | 76.4 |
| Context managers | 10.51 ms | 8.67 ms | 4.3 MB | 3.8 MB | 109.9 | 101.2 |
