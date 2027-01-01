# Step 3 measurements

Step 3 is in progress. These checks cover the first two tasks in the [plan](../docs/superpowers/plans/2027-01-01-step-3-control-flow.md). Python programs can create exception objects. The compiler still rejects `try` and `raise`.

## Exception objects and bytecode format 3

On 2027-01-01, build `be960ff` passed the [size, speed and memory limits](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#pass-or-stop) in [three consecutive runs](step-3-row-1-runs.json) against PocketPy on a 12-core Apple M2 Pro. The same runner and compiler served all three runs.

| Apple Silicon build | [First speed round](speed-round-1-results.md) | After tasks 1 and 2 | Added bytes |
|---|---:|---:|---:|
| Runner | 1,133,488 | 1,200,320 | 66,832 |
| Compiler | 2,424,320 | 2,458,032 | 33,712 |

The runner grew 12,832 bytes more than the 54,000 we estimated. On this Mac, `size -m` showed 40,960 more bytes of machine code. Other sections grew by 20,185 bytes, mostly in the constant and writable data segments. Page alignment and file metadata account for the remaining 5,687 bytes. The bytecode changes alone added 8,812 bytes of section contents. Most of the growth came from adding exception types and preserving errors across calls.

The runner has 299,680 bytes left under the 1,500,000-byte limit. We kept the estimates for the remaining tasks at 154,000 bytes in total. That leaves 145,680 bytes for step 4 and further overruns.

We also [compared the two builds directly](step-3-row-1-comparison.json). Each build compiled the same seven programs with its own compiler. We alternated which build ran first across seven trials. The median paired increase for `hello` was 0.028 ms including startup. We estimated up to 0.15 ms. The median change for each longer program was at most 1.1% of its earlier time.
