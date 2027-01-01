# First speed round

Kringel passed every size, time and memory limit in three consecutive runs on 2027-01-01. The runner grew by 16,560 bytes since [step 2](step-2-results.md), to 1,133,488 bytes. The [prototype limit](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#pass-or-stop) leaves 366,512 bytes for the remaining work.

We measured the revised code at `2c966bc` on a 12-core Apple M2 Pro. All three runs used the same parser-free runner and PocketPy 2.2.1 with assertions off. The engines took turns. Each time includes startup. The [raw results](speed-round-1-runs.json) include build hashes, load, times and memory. The first set covers `861a805` before review. The table below uses the second set.

## Comparison with PocketPy

The first three columns show Kringel's time divided by PocketPy's time. For example, 0.35 means Kringel took 35% as long. The last column gives the highest ratio of peak memory across the runs.

| Program | Run 1 | Run 2 | Run 3 | Peak memory |
|---|---:|---:|---:|---:|
| `hello` | 0.915 | 0.901 | 0.929 | 0.538 |
| `fib` | 0.353 | 0.369 | 0.348 | 0.550 |
| `loop` | 0.267 | 0.271 | 0.266 | 0.544 |
| `containers` | 0.279 | 0.281 | 0.280 | 0.321 |
| `methods` | 0.361 | 0.353 | 0.368 | 0.588 |
| `strings` | 0.534 | 0.542 | 0.550 | 0.981 |
| `churn` | 0.370 | 0.370 | 0.364 | 0.121 |

The startup test allows one extra millisecond for `hello`. Kringel finished 0.26 to 0.39 ms earlier. The time limits are 1.05 for `fib` and 1.50 for the other five programs. Each program may use up to 1.50 times as much memory as PocketPy.

These small programs test the overall limits on one machine. They tell us little about individual changes to class attributes, calls with default arguments or large string replacements.

## Reading a function from a class

The review found that reading `A.f` repeated the class lookup every time. Kringel now remembers the slot. We timed this compiled program with the runners from `861a805` and `2c966bc`, alternating which ran first. Across seven runs each, the median fell from 135 ms to 45 ms, including process startup. This measures a repeated attribute read. Calling the function uses a different path.

```python
class A:
    def f(self):
        return 1

for _ in range(5000000):
    x = A.f
print(x is A.f)
```

## Repeat the checks

On a quiet Apple Silicon Mac, run the following from the repository root.

```sh
mise run build-pocketpy
mise run measure -- --runs evidence/build/speed-round-1-runs.json
python3.12 evidence/features.py target/release/kringel-run 'target/release/kringel compile {source} {output}'
```

Kringel passed 18 of 25 feature checks. The seven failures cover generator expressions, `send`, `finally` in a generator, `raise from`, exception context, `async def` and `import threading`.
