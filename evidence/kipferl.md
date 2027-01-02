# Running Kipferl scripts with Kringel

The experimental host passed **406 of 1,725 checks** in Kipferl's standard library comparison on Linux with CPython 3.12.14. Kringel matched CPython on three unmodified example scripts. With file access enabled, it also passed all 40 checks in the separate `pathlib` run. PocketPy remains Kipferl's default.

## Try the host

Run these commands from Kringel's root. The host accepts a UTF-8 source file or `-c`. It passes the remaining arguments through `sys.argv`.

```sh
cargo build --locked --release -p kipferl-kringel
host="$PWD/target/release/kipferl-kringel"
"$host" -c 'import json, sys; print(json.dumps(sys.argv[1:]))' apple pear
"$host" --check-syntax -- crates/kipferl-kringel/tests/script.py
"$host" crates/kipferl-kringel/tests/script.py Ada
```

Only run trusted scripts. The host has no sandbox. The `--allow-files` flag lets a script list directories and read or overwrite files accessible to your account.

With the flag, scripts can use `os.listdir`, `os.getcwd`, `pathlib.Path` and `open`. Paths must contain valid UTF-8. The host supports UTF-8 text modes `r` and `w` and whole-file reads up to 128 MiB. Use `with` to release handles promptly. The host does not import modules from disk.

## Reproduce the comparison

Use a clean checkout of [Kipferl at f988228](https://github.com/niklas-heer/kipferl/tree/f9882282e47e6b36ae1c9183c06bb0e547b73552) beside Kringel. These commands execute code from that checkout. The first prints Kipferl's own summary. Its `--ci` mode exits successfully even when tests fail. The second repeats that comparison. It then enables file access for the `pathlib` suite and three recipes and prints the [results as JSON](kipferl-compatibility.json).

```sh
python3.12 ../kipferl/tests/compat_runner.py --runtime "$host" --ci
python3.12 evidence/kipferl.py ../kipferl "$host"
```

The [comparison script](kipferl.py) runs each recipe with CPython and Kringel in a temporary directory. It compares stdout and stderr byte for byte. For `generate_report.py` it also compares the Markdown table, including an accented label and an escaped pipe. For `csv_summary.py` it checks totals for repeated categories and a quoted comma.

To count files by extension in the host crate, run the repository summary recipe from Kringel's root.

```sh
"$host" --allow-files ../kipferl/examples/recipes/repository_summary.py crates/kipferl-kringel
```

The automated comparison uses a temporary tree with eight files to count. It includes a hidden file, a name with multiple extensions and a Japanese filename. Both engines skipped generated directories and counted the same files once, even through a directory alias and a link back to the root. The Linux run also included a dangling link and a link to itself. The report records whether the test created symlinks.

## Read the results

The standard run leaves file access off. Its 406 passes exclude the separate 40 `pathlib` checks. The host exposes only part of `os` and `pathlib` when you opt in.

Kipferl counts passing checks up to each module's CPython total. It ran 52 groups. The `toml` group has no CPython baseline and adds no points. Process errors count as failures in the report, so subtracting the failure count from 1,725 would overstate coverage.

Eight groups matched all counted checks. They were `argparse`, `bisect`, `contextlib`, `csv`, `heapq`, `io`, `itertools` and `json`. These modules implement subsets of Python's APIs. For example, the argument parser supports named options and subcommands but lacks combined short flags. The JSON reader accepts strings and rejects unpaired surrogates.

The `sys` group passed 43 of 58 checks. Kringel reports its own implementation name, which the test's list omits. The script stops at the missing `sys.setrecursionlimit`. The other 42 groups with baselines recorded zero passes. Kipferl's own libraries need separate tests.

The [integration plan](../docs/superpowers/plans/2027-01-02-step-5-kipferl.md) lists the next recipes and packaging checks. The size and speed numbers for the [step 4 runner](step-4-results.md) exclude this host, its compiler and its libraries.
