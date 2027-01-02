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
