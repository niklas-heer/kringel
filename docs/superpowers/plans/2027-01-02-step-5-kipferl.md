# Try Kringel with Kipferl

Keep PocketPy as Kipferl's default. Use the existing external test interface to learn which scripts Kringel can run. The [decision](../../../decisions/2027-01-02_130943313_trial-kringel-as-an-optional-kipferl-runtime.md) sets the conditions for a switch.

## 1. Run scripts in a separate host

The [trial host](../../../crates/kipferl-kringel/src/main.rs) links Kringel with the compiler. Cargo compiles its bundled Python modules once. The host loads them into a fresh engine for each process, then runs the script in the registered `__main__` module. This leaves the parser and the libraries out of the bytecode runner.

Kipferl's compatibility command can select the host through `KIPFERL_TEST_RUNTIME`. The [reproduction guide](../../../evidence/kipferl.md) runs the same test driver directly. The trial leaves Kipferl's `run`, `dev`, `build` and existing executables unchanged.

## 2. Add the libraries that scripts use

Start with the unmodified report and CSV recipes. Compare stdout, stderr and generated files with CPython. Rerun all module suites after each change. Record missing imports, failed assertions and process errors separately when investigating a gap.

Next, run the repository summary recipe. It needs `os.listdir`, path joining, path resolution, directory and file tests, and suffixes. Use a temporary directory with nested files, ignored directories and a symlink cycle where supported. Compare the JSON counts with CPython. Keep filesystem access explicit.

Then test the API client against a local fixture. Add networking only to hosts that opt in. Track the six Kipferl libraries separately. The CPython comparison excludes `ansi`, `tui`, `input`, `term`, `args` and `path`.

## 3. Test an optional packaged command

After the embedding work lands, add an explicit backend choice to Kipferl. Use one backend for the entire invocation. Report unsupported features directly. Never retry a failed script on another engine because it may already have written files or sent a request.

Exercise the same scripts through source execution, development reload and a standalone executable. Preserve the existing package format and reader for PocketPy. If compiled Kringel programs need another format, give it a distinct version and test both readers against saved fixtures. Include arguments, working directory, Unicode paths, streams, errors and exit status in the comparisons.

## 4. Decide whether to switch

Require a passing CPython baseline for every counted module, investigate skipped or missing tests, and run Kipferl's own suites. Compare with PocketPy on the same revision and workloads. On a quiet Mac, measure cold startup, time to finish, peak memory and stripped executable size for both tiny scripts and the recipes. Record the source host and packaged runner separately. Check Linux, Windows and native ARM64 before recommending a new default.

Keep PocketPy available while compatibility or performance gaps remain. A change to the default needs its own decision.
