# Step 3 measurements

Step 3 is in progress. These checks cover the first seven tasks in the [plan](../docs/superpowers/plans/2027-01-01-step-3-control-flow.md).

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
