# First speed round

Kringel passed every size, time and memory limit in three consecutive runs on 2027-01-01. The runner grew by 16,560 bytes since [step 2](step-2-results.md), to 1,133,488 bytes. The [prototype limit](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#pass-or-stop) leaves 366,512 bytes for the remaining work.

We measured commit `861a805` on a 12-core Apple M2 Pro. All three runs used the same parser-free runner and PocketPy 2.2.1 with assertions off. The engines took turns. Each time includes startup. The [raw results](speed-round-1-runs.json) include build hashes, load, times and memory.

## Comparison with PocketPy

The first three columns show Kringel's time divided by PocketPy's time. For example, 0.35 means Kringel took 35% as long. The last column gives the highest ratio of peak memory across the runs.

| Program | Run 1 | Run 2 | Run 3 | Peak memory |
|---|---:|---:|---:|---:|
| `hello` | 0.907 | 0.892 | 0.894 | 0.536 |
| `fib` | 0.346 | 0.339 | 0.335 | 0.548 |
| `loop` | 0.267 | 0.267 | 0.276 | 0.550 |
| `containers` | 0.276 | 0.274 | 0.315 | 0.319 |
| `methods` | 0.364 | 0.359 | 0.355 | 0.594 |
| `strings` | 0.513 | 0.518 | 0.519 | 0.982 |
| `churn` | 0.361 | 0.378 | 0.366 | 0.119 |

The startup test allows one extra millisecond for `hello`. Kringel finished 0.35 to 0.41 ms earlier. The time limits are 1.05 for `fib` and 1.50 for the other five programs. Each program may use up to 1.50 times as much memory as PocketPy.

These small programs test the overall limits on one machine. They tell us little about individual changes to class attributes, calls with default arguments or large string replacements.

## Repeat the checks

On a quiet Apple Silicon Mac, run the following from the repository root.

```sh
mise run build-pocketpy
mise run measure -- --runs evidence/build/speed-round-1-runs.json
python3.12 evidence/features.py target/release/kringel-run 'target/release/kringel compile {source} {output}'
```

Kringel passed 18 of 25 feature checks. The seven failures cover generator expressions, `send`, `finally` in a generator, `raise from`, exception context, `async def` and `import threading`.
