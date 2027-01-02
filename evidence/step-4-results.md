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
