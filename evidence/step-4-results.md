# Step 4 measurements

The [reviewed build](#final-mac-measurements) passed all 15 size, time and memory checks in six runs on Apple Silicon. It also passed 24 of 25 feature checks. The [plan](../docs/superpowers/plans/2027-01-02-step-4-embedding.md) covers embedding Python in a Rust program. We compare each change with the previous build, starting from [step 3](step-3-results.md#final-measurements).

The prototype decision remains open. All 18 [file format tests](../crates/kringel-bytecode/tests/file_format.rs) passed, including round trips and rejection of truncated files. The two ten-minute damaged-file runs in the design remain outstanding.

## Memory between runs

A Rust host ran a program that called a function with 100,000 positional arguments, then asked the engine to collect garbage. The engine used to keep the large register buffer. At `8939998`, explicit collection trims the idle stack to its initial size if it grew past 4,096 registers. Ordinary calls and automatic collections can reuse the buffer.

| Build | At startup | After the call | After collection | After 1,000 small runs and collection |
|---|---:|---:|---:|---:|
| Before, `8de86f9` | 268 | 1,900 | 1,116 | 1,524 |
| After, `8939998` | 268 | 1,900 | 336 | 744 |

The numbers are anonymous resident memory in KiB on Linux. Trimming reduced the reading after collection by 780 KiB. It did not lower peak memory during the call. Each build ran once. These approximate process counters include memory held by the allocator.

The same [measurement](README.md#memory-between-runs) also shows the cost of linking on every run. At `8de86f9`, running one verified program 10,000 times raised anonymous resident memory from 272 to 10,288 KiB after collection. The [raw readings](step-4-memory.csv) cover seven workloads in separate processes.

## Reusing linked code

At `f702b14`, an engine links a verified program once. Each run still executes the module body. Clones reuse the same entry. Separately verified files get independent entries, even if the files contain identical bytes.

| Workload | Build | Peak resident KiB | Anonymous KiB after collection |
|---|---|---:|---:|
| 10,000 runs of the same program | Before, `8939998` | 13,860 | 10,288 |
| 10,000 runs of the same program | After, `f702b14` | 4,292 | 904 |
| 4,096 independent loads | Before, `8939998` | 7,932 | 4,376 |
| 4,096 independent loads | After, `f702b14` | 8,504 | 4,980 |

Peak here covers startup through the workload, before the follow-up with a small program. Each process started with about 270 KiB of anonymous memory. The extra 604 KiB after 4,096 independent loads includes the identity records that let the cache distinguish allocations. The default limit of 4,096 bounds the number of entries. A byte limit is still planned.

The same build held 10,000 Rust handles to a Python function. Anonymous memory reached 1,052 KiB and fell to 892 KiB after the host dropped the handles and collected. The engine keeps free slots for reuse.

## Startup and loop time

The program cache and handles added 16,528 bytes to the runner. That leaves 216,672 bytes under the 1,500,000-byte limit. The earlier memory accounting change left both file sizes unchanged.

| Build | Runner bytes | CLI with compiler, bytes | Change in hello time | Change in loop time |
|---|---:|---:|---:|---:|
| Step 3, `4f83b86` | 1,266,800 | 2,574,288 | | |
| Memory accounting, `0d653b8` | 1,266,800 | 2,574,288 | +0.036 ms | +0.89% |
| Handles and cache, `9606194` | 1,283,328 | 2,590,800 | +0.018 ms | −0.36% |

Each change is the median of seven paired differences from the previous row on the Apple Silicon Mac. The two builds took turns going first. The hello program includes process startup. The loop column uses each pair's percentage change. The small differences varied across trials. The idle check rejected an earlier attempt when load rose to 9.4. The [raw trials and binary hashes](step-4-row-1-comparison.json) include all 14 accepted pairs.

## Calls from Rust

At `8bff19c`, calling a Python function that adds one to an integer took 107 ns by name and 90 ns by handle. The [host example](README.md#calls-from-rust) loaded the compiled program once per process. Each number below is the median of seven process means on the quiet Apple Silicon Mac. Calls by name ran first in each process.

| Workload | Operations per process | Time per operation |
|---|---:|---:|
| Call by name | 100,000 | 107 ns |
| Call by handle | 100,000 | 90 ns |
| Copy and drop 1,000 nested tuples | 1,000 | 24.30 µs |
| Collect with one handle | 100 | 8.93 µs |
| Collect with 10,001 handles to the same function | 100 | 38.30 µs |

The runner stayed at 1,283,328 bytes. The CLI with the compiler grew by 16 bytes to 2,590,816. These binaries do not call the new generic Rust methods. The separate host example exercises them.

Seven paired runner trials alternated the order of `9606194` and `8bff19c`. The median change was −0.005 ms on hello and +0.26% on fib. The [raw data](step-4-row-2-comparison.json) includes the host timings, runner trials and file hashes.

## Cost of the step counter when disabled

The first implementation checked the step counter on every instruction. That slowed down both fib and loop even with no budget set. The revised version selects the dispatch table once when the interpreter starts executing a frame from Rust. In the tail-call build, only engines with a budget pass through the counting handler.

| Build | Runner bytes | CLI bytes | fib | loop | methods |
|---|---:|---:|---:|---:|---:|
| Before step counting, `8bff19c` | 1,283,328 | 2,590,816 | | | |
| Check each instruction, `237d6f2` | 1,283,360 | 2,590,848 | +14.78% | +20.78% | +2.87% |
| Select the table once, `0f73faf` | 1,266,816 | 2,590,848 | +0.02% | −2.04% | −3.09% |

Each percentage is the median change in elapsed time from the first row over seven paired trials on the Apple Silicon Mac. The builds alternated which ran first. The revised build also includes the optional compiler interface. The first pair for that build ended at a load of 6.005. We kept it in the [raw data](step-4-step-counting.json) and repeated it below 6.

The revised build showed no consistent slowdown. Trial times varied, especially on methods. These runs used the default settings. The cost of enforcing a budget still needs a separate measurement.

## Modules and Rust callbacks

The stripped runner at `d3b3f89` was 1,299,888 bytes. Modules and callbacks added 33,072 bytes against an estimate of 50,000. The CLI with the compiler grew by 32 bytes to 2,590,880.

We alternated this build with `0f73faf` in seven paired trials on the same Mac. The median time changed by +0.24% on loop, −0.05% on methods and −0.13% on churn. Each workload had both faster and slower runs.

The [Rust host](../crates/kringel-runner/examples/host_calls.rs) called each Python wrapper 100,000 times per process. Each wrapper added one to its argument through a second function. Here are the median costs over seven processes, including the call from Rust into Python and the return to Rust.

| Function called by the wrapper | Time per call |
|---|---:|
| Python function in the main namespace | 102 ns |
| Python function in the tools module | 134 ns |
| Rust callback in the tools module | 162 ns |

Calling the simpler increment function took 113 ns by name and 96 ns by handle. The first run of this comparison used a build from before the final lint fixes. Its binaries had the same sizes and different hashes, so we repeated all trials. The [raw data](step-4-row-3-comparison.json) includes both sets of readings.

## Engine limits

At `1e30f04` the stripped runner grew by 33,184 bytes to 1,333,072. The estimate was 45,000. The CLI with the compiler grew by 49,696 bytes to 2,640,576.

We rotated three commands on the same Mac. The first ran `d3b3f89`. The next two ran the same new binary, first with default settings and then with `--limits 1000000000 268435456`. Seven trials met the idle checks. The [raw data](step-4-row-4a-comparison.json) also includes the two rejected trials. Times are medians in milliseconds. Each percentage is the median of the seven changes within a trial.

| Program | Before | Default | With limits | Default vs before | Limits vs default |
|---|---:|---:|---:|---:|---:|
| hello | 3.38 | 3.40 | 3.40 | +1.01% | -1.47% |
| fib | 11.77 | 11.76 | 17.57 | +0.71% | +47.80% |
| loop | 13.24 | 13.31 | 21.37 | -0.54% | +62.09% |
| containers | 15.78 | 15.89 | 19.76 | -0.03% | +25.86% |
| methods | 8.87 | 8.77 | 12.34 | -2.36% | +43.83% |
| strings | 13.54 | 13.60 | 15.22 | +0.32% | +12.79% |
| churn | 18.82 | 20.07 | 26.90 | +9.06% | +36.18% |

The largest change with limits off was in churn. It creates 200,000 cycles and a list for each one. Every trial was slower. The allocation and collection paths now check whether the engine tracks storage, even with no budget set. These measurements do not separate that cost from other changes in those paths.

With limits on, the dispatch loop charges each instruction before it runs. The range iterator also counts each item, so it leaves the fast path used by the default loop. Loop showed the largest increase at 62.09%.

## Python calls to the compiler

At `23f2c9d` the stripped runner grew by 16,752 bytes to 1,349,824. The CLI with the compiler grew by 16,816 bytes to 2,657,392. The runner can load programs that refer to `eval`, `exec` and `compile`. Calling one of those functions requires the compiler.

We alternated this build with `1e30f04` on the same Mac. All [seven pairs](step-4-row-4b-comparison.json) met the idle checks. The times are medians in milliseconds. The last column gives the median percentage change within each pair.

| Program | Before | After | Change |
|---|---:|---:|---:|
| hello | 3.49 | 3.46 | -0.16% |
| fib | 12.54 | 12.42 | +0.51% |
| churn | 19.09 | 19.63 | +1.53% |

We also timed two stored programs with the compiler enabled. Both started by compiling `6*7` once. One called `eval(code)` 100 times. The other passed the same expression as a string on each call. Both printed 4,200. Across seven alternating trials, the median time including startup was 3.82 ms with the code object and 7.61 ms with the string.

## Checks after review

The reviews found that a nested compilation could use the last program slot during a module lookup. They also found that a rejected `eval` could close unrelated generators. The [module tests](../crates/kringel/tests/modules.rs) and [dynamic execution tests](../crates/kringel/tests/dynamic.rs) cover both cases. A generator waiting for memory to start its cleanup now stays on the queue for the next collection.

Rust callbacks stay on the thread that entered Python. Two compile-fail tests check the lifetime and thread restrictions. Converting a Rust list or dictionary costs one step per entry in either direction. The [embedding check](../scripts/check_compiler_modes.py) now runs the same example with the compiler enabled and disabled. It compares all five replies and the traceback.

The [comprehension cases](../tests/cases/dynamic_comprehensions.py) compare the locals visible to `eval` and `exec` with CPython 3.12. Recompile existing files that rely on those locals. The [function cases](../tests/cases/dynamic_functions.py) check which built-ins and module name a function keeps when its globals change.

On `b7f0292`, the [program comparison](../scripts/compare_random.py) at seed 1 reported 4,414 matches, 449 uses of unsupported features and 137 memory-only checks. At seed 3, all 5,000 control-flow programs matched CPython 3.12 with garbage collection at every opportunity. The [test index](../tests/cases/README.md) lists normal, edge and error cases.

The build has 54,898 Rust lines in `crates/*/src` excluding tests. Removing blank lines and lines that start with a comment leaves 45,373.

The full checks on `b7f0292` covered both dispatch modes. The public Rust tests also passed in release mode and under AddressSanitizer. On Windows, CPython keeps forward slashes in the displayed filename of a syntax error. We corrected the display and changed a Rust test to supply a native path in `7f4e9fc`. This last change only affected the test.

On `23f2c9d`, Miri ran 644 tests and repeated 66 heap tests with the slab allocator. All passed. After review, we repeated 14 tests on `7f4e9fc` under Miri. These covered callbacks, retained handles, generator cleanup, program limits and syntax errors. All 14 passed.

We repeated the build in a clean Linux target directory with `CC` and `CXX` set to `/bin/false`. Both binaries built and the Rust example passed in both configurations. The runner and compiler-enabled library had no `cc`, `cmake` or `bindgen` in their normal or build dependencies.

## ARM64 Linux with musl

We built `b7f0292` for `aarch64-unknown-linux-musl` with Rust 1.100.1 and `rust-lld`. We set both `CC` and `CXX` to `/bin/false`. The stripped runner was 1,508,048 bytes and had no dynamic dependencies. The CLI with the compiler was 2,882,344 bytes. The 1,500,000-byte limit in the design applies to the Mac build.

Both binaries passed [24 of 25 feature checks](step-4-arm64.json) under QEMU 11.1.4. Only `import threading` failed. We had an x86-64 Linux host, so native ARM64 Linux speed remains unmeasured.

## Final Mac measurements

On 2 January 2027, we tested `b7f0292` on a quiet 12-core Apple M2 Pro. The stripped runner was 1,366,336 bytes, up 16,512 bytes after review. That leaves 133,664 bytes under the limit. The CLI with the compiler was 2,657,408 bytes.

We alternated the reviewed build with `23f2c9d` seven times. The median paired change was under 0.5% for every program except `fib`, which took 1.21% less time. Startup rose by 0.016 ms.

The same runner passed all 15 checks in the first three runs at default settings. It passed three more times with `--limits 1000000000 268435456`. The [six runs](step-4-final-runs.json) include the binary hashes, load averages, times and memory readings. The [other measurements](step-4-final-comparison.json) include instruction counts, cycles, extra programs and the individual feature checks. The CLI, default runner and limited runner each passed 24 of 25 checks. Only `import threading` failed.

Times are medians in milliseconds. Peak memory is the median in decimal MB. PocketPy numbers come from the default runs. The overhead column compares the two Kringel medians. These were separate sets of runs, so small changes can reflect noise.

| Program | PocketPy ms | Default ms | Limited ms | Overhead | PocketPy MB | Default MB | Limited MB |
|---|---:|---:|---:|---:|---:|---:|---:|
| hello | 3.82 | 3.54 | 3.54 | -0.2% | 4.29 | 2.47 | 2.47 |
| fib | 33.94 | 12.39 | 17.54 | +41.6% | 4.29 | 2.51 | 2.51 |
| loop | 50.38 | 13.68 | 21.28 | +55.5% | 4.29 | 2.51 | 2.51 |
| containers | 57.15 | 16.20 | 19.80 | +22.2% | 15.79 | 5.34 | 7.37 |
| methods | 23.97 | 9.05 | 12.65 | +39.7% | 4.29 | 2.74 | 2.74 |
| strings | 23.49 | 12.57 | 14.10 | +12.2% | 16.99 | 16.86 | 17.81 |
| churn | 45.20 | 18.64 | 25.18 | +35.0% | 31.00 | 3.93 | 3.93 |

The three extra programs ran in a separate comparison. These times in milliseconds have no pass threshold. PocketPy caught exceptions faster. Kringel iterated generators and entered and left context managers faster, even with both limits enabled.

| Program | PocketPy | Default | Limited |
|---|---:|---:|---:|
| exceptions | 18.10 | 20.67 | 22.63 |
| generators | 9.95 | 7.55 | 8.19 |
| with | 11.26 | 9.24 | 10.78 |

## MicroPython on the same Mac

We built the standard Unix port at `8901e00`, the revision in the [original comparison](README.md). Its executable was 685,224 bytes and passed 20 of 25 feature checks. We used its default heap for features and `-X heapsize=64m` for timing.

All three engines ran together in this separate comparison. Kringel ran stored programs. PocketPy and MicroPython read source. Times include process startup and exclude Kringel's compilation step.

| Program | PocketPy ms | Kringel ms | MicroPython ms |
|---|---:|---:|---:|
| hello | 3.57 | 3.30 | 3.57 |
| fib | 37.30 | 12.85 | 45.00 |
| loop | 51.59 | 13.55 | 42.48 |
| containers | 60.24 | 16.38 | 39.31 |
| methods | 30.45 | 10.85 | 36.69 |
| strings | 25.63 | 15.24 | 131.58 |
| churn | 46.96 | 19.60 | 64.08 |
