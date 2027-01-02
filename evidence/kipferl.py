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


def script_output(script, runtime, work, *args):
    def run(command):
        result = subprocess.run(
            [*command, script, *args], cwd=work, capture_output=True,
            check=True, timeout=15,
        )
        return result.stdout, result.stderr

    return run([sys.executable]), run([runtime, "--allow-files"])


def compare_csv(root, runtime):
    recipe = root / "examples" / "recipes" / "csv_summary.py"
    with tempfile.TemporaryDirectory() as work:
        source = Path(work) / "amounts.csv"
        source.write_text(
            'category,amount\n"fruit, fresh",1.25\nbread,2\n"fruit, fresh",0.5\n',
            encoding="utf-8",
        )
        reference, actual = script_output(recipe, runtime, work, source)
        return actual == reference


def repository_fixture(folder):
    for name in (
        "README", ".gitignore", "trailing.", "src/main.rs", "src/lib.rs",
        "src/docs/日本語.md", "data/files.tar.gz", "data/.config.json",
        ".git/config", "src/target/debug/tool", "node_modules/unused.js",
        "dist/ignored.py", "src/docs/__pycache__/cache.pyc",
    ):
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
    try:
        (folder / "src/back").symlink_to("..", target_is_directory=True)
    except (OSError, NotImplementedError):
        if sys.platform != "win32":
            raise
        # Creating symlinks can require additional privileges on Windows.
        return False
    (folder / "alias").symlink_to("src", target_is_directory=True)
    (folder / "missing.txt").symlink_to("missing")
    if sys.platform != "win32":
        (folder / "loop").symlink_to("loop")
    return True


def compare_repository(root, runtime):
    recipe = root / "examples" / "recipes" / "repository_summary.py"
    with tempfile.TemporaryDirectory() as work:
        folder = Path(work) / "sample repository"
        links = repository_fixture(folder)
        reference, actual = script_output(recipe, runtime, work, folder.name)
        expected = {"(no extension)": 3, ".gz": 1, ".json": 1, ".md": 1, ".rs": 2}
        if json.loads(reference[0]) != expected:
            raise RuntimeError("unexpected CPython repository summary")
        return actual == reference, links


def check_pathlib(tests, runtime, runner):
    script = tests / "cpython" / "test_pathlib.py"
    with tempfile.TemporaryDirectory() as work:
        reference, actual = script_output(script, runtime, work)
    if actual != reference:
        raise RuntimeError("pathlib test output differs from CPython")
    stdout, stderr = actual
    passed, failed, skipped, _ = runner.parse_test_output(stdout.decode(), stderr.decode(), 0)
    if not passed or failed or skipped:
        raise RuntimeError("incomplete pathlib comparison")
    return passed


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
    report["pathlib_passed_with_file_access"] = check_pathlib(tests, runtime, compat_runner)
    report["generate_report_matches"] = compare_report(tests.parent, runtime)
    report["csv_summary_matches"] = compare_csv(tests.parent, runtime)
    matched, links = compare_repository(tests.parent, runtime)
    report["repository_summary_matches"] = matched
    report["repository_symlinks_tested"] = links
    print(json.dumps(report, indent=2))
    if not matched:
        raise SystemExit("repository_summary.py produced different output")
    if not report["csv_summary_matches"]:
        raise SystemExit("csv_summary.py produced different output")
    if not report["generate_report_matches"]:
        raise SystemExit("generate_report.py produced different output")


if __name__ == "__main__":
    main()
