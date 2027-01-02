# Running Kipferl scripts with Kringel

The experimental host passed **406 of 1,725 checks** in Kipferl's standard library comparison on Linux with CPython 3.12.14. Both example scripts produced the same output as CPython. PocketPy remains Kipferl's default.

## Try the host

Run these commands from Kringel's root. The host accepts a UTF-8 source file or `-c`. It passes the remaining arguments through `sys.argv`.

```sh
cargo build --locked --release -p kipferl-kringel
host="$PWD/target/release/kipferl-kringel"
"$host" -c 'import json, sys; print(json.dumps(sys.argv[1:]))' apple pear
"$host" --check-syntax -- crates/kipferl-kringel/tests/script.py
"$host" crates/kipferl-kringel/tests/script.py Ada
```

Use trusted scripts. The host has no sandbox. Passing `--allow-files` before the script gives it permission to read and overwrite files accessible to your account. The host supplies `open` in the script's globals only with that flag. It supports UTF-8 text mode `r` and `w`, whole-file reads up to 128 MiB, writes and explicit close. Use `with` to release handles promptly. It does not import modules from disk.

## Reproduce the comparison

Use a clean checkout of [Kipferl at f988228](https://github.com/niklas-heer/kipferl/tree/f9882282e47e6b36ae1c9183c06bb0e547b73552) beside Kringel. These commands execute code from that checkout. The first prints Kipferl's own summary. Its `--ci` mode exits successfully even when tests fail. The second runs the same comparison and both recipes, then prints the [recorded JSON format](kipferl-compatibility.json).

```sh
python3.12 ../kipferl/tests/compat_runner.py --runtime "$host" --ci
python3.12 evidence/kipferl.py ../kipferl "$host"
```

The [comparison script](kipferl.py) runs each recipe with CPython and Kringel in a temporary directory. It compares stdout and stderr byte for byte. For `generate_report.py` it also compares the Markdown table, including an accented label and an escaped pipe. For `csv_summary.py` it checks totals for repeated categories and a quoted comma.

## Read the results

Kipferl counts passing checks up to each module's CPython total. It ran 52 groups. The `toml` group has no CPython baseline and adds no points. Process errors count as failures in the report, so subtracting the failure count from 1,725 would overstate coverage.

Eight groups matched all counted checks. They were `argparse`, `bisect`, `contextlib`, `csv`, `heapq`, `io`, `itertools` and `json`. These modules implement subsets of Python's APIs. For example, the argument parser supports named options and subcommands but lacks combined short flags. The JSON reader accepts strings and rejects unpaired surrogates.

The `sys` group passed 43 of 58 checks. Kringel reports its own implementation name, which the test's list omits. The script stops at the missing `sys.setrecursionlimit`. The other 42 groups with baselines recorded zero passes. Kipferl's own libraries need separate tests.

The [integration plan](../docs/superpowers/plans/2027-01-02-step-5-kipferl.md) lists the next recipes and packaging checks. The size and speed numbers for the [step 4 runner](step-4-results.md) exclude this host, its compiler and its libraries.
