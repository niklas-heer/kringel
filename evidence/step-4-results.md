# Step 4 measurements

Step 4 is in progress. The [plan](../docs/superpowers/plans/2027-01-02-step-4-embedding.md) covers embedding Python in a Rust program. The [step 3 results](step-3-results.md#final-measurements) remain the last complete comparison.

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
