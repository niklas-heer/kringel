"""Measure an external script host with a trusted checkout of Kipferl's tests."""
import argparse
import contextlib
import io
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile


def summarize(results):
    modules = {}
    for result in results:
        if result.error:
            raise RuntimeError(f"{result.name}: {result.error}")
        modules[result.name] = {
            "baseline": result.cpython_total,
            "baseline_failed": result.cpython_failed,
            "passed": result.kipferl_compared_passed,
            "failed_or_process_errors": result.kipferl_failed,
            "skipped": result.kipferl_skipped,
        }
    if not any(row["baseline"] for row in modules.values()):
        raise RuntimeError("no CPython baseline")
    return {
        "python": platform.python_version(),
        "baseline": sum(row["baseline"] for row in modules.values()),
        "passed": sum(row["passed"] for row in modules.values()),
        "complete": [
            name for name, row in modules.items()
            if row["baseline"] and row["passed"] == row["baseline"]
            and not row["failed_or_process_errors"]
        ],
        "no_baseline": [name for name, row in modules.items() if not row["baseline"]],
        "modules": modules,
    }


def compare_report(root, runtime):
    recipe = root / "examples" / "recipes" / "generate_report.py"
    if not recipe.is_file():
        raise FileNotFoundError(recipe)
    with tempfile.TemporaryDirectory() as work:
        folder = Path(work)
        counts = {"pears": 2, "apples": 3, "café|bar": 0}
        (folder / "counts.json").write_text(json.dumps(counts), encoding="utf-8")

        def run(command):
            report = folder / "report.md"
            report.unlink(missing_ok=True)
            result = subprocess.run(
                [*command, recipe, "counts.json", "report.md"],
                cwd=folder, capture_output=True, check=True, timeout=15,
            )
            return result.stdout, result.stderr, report.read_bytes()

        return run([sys.executable]) == run([runtime, "--allow-files"])


def compare_csv(root, runtime):
    recipe = root / "examples" / "recipes" / "csv_summary.py"
    with tempfile.TemporaryDirectory() as work:
        source = Path(work) / "amounts.csv"
        source.write_text(
            'category,amount\n"fruit, fresh",1.25\nbread,2\n"fruit, fresh",0.5\n',
            encoding="utf-8",
        )

        def run(command):
            result = subprocess.run(
                [*command, recipe, source], cwd=work, capture_output=True,
                check=True, timeout=15,
            )
            return result.stdout, result.stderr

        return run([sys.executable]) == run([runtime, "--allow-files"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kipferl", type=Path)
    parser.add_argument("runtime", type=Path)
    args = parser.parse_args()
    tests = args.kipferl.resolve(strict=True) / "tests"
    runtime = args.runtime.resolve(strict=True)
    sys.path.insert(0, str(tests))
    import compat_runner

    with contextlib.redirect_stdout(io.StringIO()):
        results = compat_runner.run_all_tests(tests / "cpython", str(runtime))
    report = summarize(results)
    report["generate_report_matches"] = compare_report(tests.parent, runtime)
    report["csv_summary_matches"] = compare_csv(tests.parent, runtime)
    print(json.dumps(report, indent=2))
    if not report["csv_summary_matches"]:
        raise SystemExit("csv_summary.py produced different output")
    if not report["generate_report_matches"]:
        raise SystemExit("generate_report.py produced different output")


if __name__ == "__main__":
    main()
