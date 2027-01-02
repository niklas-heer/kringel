# Step 4 implementation plan

**Draft for review, 2027-01-02.**

A Rust program should be able to load one compiled Python file into two engines, call Python functions and expose Rust functions to Python. Each engine owns its Python objects. Review this plan before implementation.

Follow the [approved design](../specs/2026-12-31-kringel-prototype-design.md) and compare each row with the [step 3 results](../../../evidence/step-3-results.md#final-measurements). Keep the existing source and bytecode commands working. An application that only loads bytecode must still build without Ruff. Leave filesystem imports, the standard library, an event loop, threads inside Python, publishing and the switch in Kipferl for later.

## Start with one example

Put the example in `crates/kringel/examples/embed.rs`. Compile its Python part once with the optional compiler. Also run the same example against a stored file with the compiler disabled. Use this Python program in both modes.

```python
import tools
calls = 0

def greet(name):
    global calls
    calls += 1
    try:
        return calls, tools.shout(name)
    except ValueError as error:
        return calls, str(error)

def fail():
    raise LookupError("missing")
```

Register a Rust closure in each engine with a different prefix. It uppercases a nonempty name and returns a Python ValueError for an empty name.

The CPython 3.12 reference uses two separate namespaces and a different tools module in each. Both run the same code object. Use the same expectations in Rust.

| Engine | Call | Expected result |
|---|---|---|
| A | `greet("Ada")` | `(1, "A: ADA")` |
| A | `greet("")` | `(2, "empty")` |
| A | `greet("Ada")` | `(3, "A: ADA")` |
| B | `greet("Ada")` | `(1, "B: ADA")` |
| A | `fail()` | Rust error with `LookupError`, `missing`, `greet.py` and line 13 |
| A | `greet("Ada")` | `(4, "A: ADA")` |

Call `greet` by name and by handle. Keep a handle to it across a collection. Using the handle in the second engine must return an error. Move one engine to a new Rust thread and finish with explicit close.

Make the example an integration test. Start by compiling it against the current public API and record what is missing. Add a smaller test for each change before implementing it.

## Proposed public API

Keep `Engine::builder().build()`, `Engine::run(&VerifiedProgram)`, `Engine::close(self)`, `StopHandle`, `compile` and `load`. Add the following operations through the public kringel crate. Names are provisional.

| Operation | Contract |
|---|---|
| `Module::new(name)`, `module.function(name, callback)`, `module.value(name, value)` | Build an owned registration. Report duplicate or invalid names before publishing a module. |
| `engine.register(module)` | Install the module in that engine. Require an existing parent for a dotted name. Return a handle on success. |
| `engine.call("greet", ("Ada",))` | Look up a callable in the main namespace. Convert arguments and the result using the requested Rust types. |
| `engine.get("greet")`, `engine.call_handle(&handle, args)` | Keep object identity across calls, even if a later assignment replaces the global. |
| `engine.collect()`, `engine.flush()` | Collect when no Python frame is active and run pending cleanup, or flush the configured writer. Report failures. |
| `Context::call`, `Context::call_handle` | Let a Rust callback re-enter Python without resetting the enclosing call or its limits. |

The typed call should read like this in a host that has loaded the program.

```rust
let reply: (u64, String) = engine.call("greet", ("Ada",))?;
let greet = engine.get("greet")?;
engine.collect()?;
let again: (u64, String) = engine.call_handle(&greet, ("Ada",))?;
```

Treat a Rust tuple in the argument position as a positional argument list. A nested tuple is one Python tuple. Use `()` for zero arguments and for a None return. Provide a separate call accepting keyword pairs. Reject duplicate keyword names before entering a callback. Keep Rust conversion errors distinct from errors that the called Python function raised.

Keep `RunError::Python` and `RunError::Stopped` distinguishable. Use a separate public host error for a wrong engine, bad registration or conversion failure. Define the conversion from callback errors to catchable Python exceptions. A stop or exhausted host budget must reach Rust even through a bare except.

## Work in order

Each row starts from a tested commit. Parallel work uses separate files or checkouts. One integrator owns public exports, the interpreter loop and heap type tables. Keep the two dispatch modes and verified file format in sync.

The runner has 233,200 bytes left. These estimates are for the stripped runner, which excludes the compiler. They leave 43,200 bytes for overruns. Record deviations and their causes before integrating a row. The design sets the pass criteria.

| Row | Estimated growth | Measurements that could reveal a regression |
|---|---:|---|
| 1. Handles and program lifetime | 30,000 bytes | Startup, retained memory after repeated runs and collection time with many handles |
| 2. Calls and conversions | 25,000 bytes | Calls into Python, `fib` and large nested return values |
| 3. Modules and callbacks | 50,000 bytes | Global reads, module function calls, `methods` and `churn` |
| 4. Limits and optional compilation | 85,000 bytes | All seven programs with accounting off, then with generous limits |
| 5. Acceptance | 0 bytes | Rerun the whole comparison on one build |

### 1. Establish object ownership and repeated execution

**Rooted handles.** Add a root table next to the exception roots in `kringel-vm`. Keep all raw Value objects inside their VM. A public handle owns an opaque token that identifies the engine and a live slot. The table retains a weak token and traces its value while a strong token exists. Validate token identity as well as the slot before use. Cloning a handle keeps the object alive. Dropping the last handle needs no access to the VM and runs no Python. A stale token must never match a reused slot, even after the original engine has been dropped.

Test clones, drops on another thread, a handle that outlives its engine, repeated slot reuse, forced collection and a suspended generator reachable only by handle. Check that Engine stays Send and requires exclusive access. Keep the stop handle usable from another thread.

**Program lifetime.** Today every run adds boxed Code objects and constants. Share an immutable verified program between engines. Cache the linked result by program identity and target namespace within an engine. Never key a cache by a borrowed address whose allocation can disappear. Keep instructions, inline caches, symbols and Python constants specific to the engine. A cache hit must still execute the module body, restore its docstring and preserve the existing rules for globals. Roll back incomplete loads.

Track code retained by functions, classes, suspended frames and tracebacks. Keep addresses stable while live. Reclaim unreferenced program storage at an idle collection or bound it with an explicit load limit. Test repeated execution of one program and repeated loading of distinct programs separately. Report peak and retained bytes after 10,000 calls. Include discarded classes, interned names, a large temporary stack and a large collection followed by small workloads. No silent reuse of class or code identifiers.

### 2. Add Rust calls and conversions

Implement top-level Rust calls with the same reset, stop, error conversion and finalization rules as run. A nested call must preserve the caller's frames, reserved registers, active exception and generator owners. Use the existing rooted call path. Never retain a reference into a register array or table across a call that can grow it. Do not suppress collection for the whole callback.

Provide checked conversions for signed and unsigned integers, floats, booleans, strings, bytes, lists, tuples, dictionaries, None and handles. Use an explicit bytes type so a byte string differs from a list of integers. Keep bool distinct from int. Test exact boundaries, overflow, Unicode, duplicate keys after conversion, recursive containers and failure halfway through a nested result. Report the failing argument or element. Use handles for identity and cycles.

Test external calls to a Python function, a bound method, a class and a callable instance. Compare argument failures, positional-only and keyword-only arguments, defaults, errors raised in descriptors and chained errors with CPython 3.12. Confirm reuse after each failure.

### 3. Register modules and capturing Rust functions

Reuse the private registry and import instructions from step 3. Add a traced host callable with an owned name and a Send closure. Store the callback in a way that permits a nested Python call without borrowing the heap or an engine table across that call. One option is an engine-owned callback slot from which a mutable closure is temporarily taken. Reject recursive use of the same active mutable callback with RuntimeError. Restore the slot on all exits, including unwinding builds. Never hold a mutex while entering Python. Drop captured Rust state exactly once.

Use a separate indexed global namespace for each Python module. Link functions to their defining namespace. Preserve the fast indexed lookup for the main module. Keep attribute reads, writes, deletes and mutations through a module's dictionary consistent. Resolve built-in fallback after deletion. Validate cached method calls after a module attribute is replaced or deleted. Never inject the module as an implicit receiver. Test more than 128 names, two modules with the same global, two engines with the same module name, dotted names and imports across suspension.

Run the example in both modes. Add a Python to Rust to Python call where the inner function raises while an outer exception is being handled. Check context, identity, stack growth and subsequent reuse. Test alternating recursion across the language boundary on a small Rust stack.

### 4. Enforce host limits and support the optional compiler

Expose limits for recursion, Rust stack use, execution steps and engine memory. Separate the normal fast path from accounting and measure the cost with limits disabled and enabled. Start one budget for each top-level Rust entry. Nested callbacks, resumptions, exception formatting and cleanup share it. Define which instruction and native loop units consume steps. Cover backward jumps, calls, iterator loops, unpacking and finalizers. A host callback that blocks in Rust must cooperate with cancellation. Document that boundary.

Reserve memory before growth with checked arithmetic. Include heap allocations, slab pages, backing buffers, large integers, register storage, code, constants, symbols, classes, caches and host roots. Define what the limit counts, how shared storage is charged and which host allocations it excludes. Test failed reservations with small artificial budgets. Avoid uncontrolled allocations in tests. Keep enough state to report the limit to Rust without calling Python. Test engine recovery, a simultaneous stop and error, and a stop during close. Preserve the existing one-shot stop contract. If a separate run-specific cancellation token is added, test late cancellation independently.

The design also requires Python eval, exec and compile. The compiler currently rejects these names as missing built-ins. Test both feature configurations. With the compiler disabled, using them must raise RuntimeError with an actionable explanation. With it enabled, support expression and statement compilation, verified code objects, separate namespaces and source locations. Test local and global binding behavior against CPython. Never substitute the main module for a caller's requested scope. Keep parser dependencies out of the bytecode runner.

### 5. Decide whether the prototype passes

Start from the step 3 runner at 1,266,800 bytes. There are 233,200 bytes left under the 1,500,000-byte limit. Record runner and compiler growth per row. Investigate changes in startup, global access, host calls and collection with alternating trials. Keep the same release build for all required measurements.

Run the full checks in both dispatch modes, with forced collection, Miri, AddressSanitizer and the Linux, macOS and Windows jobs. Exercise the public example with and without the compiler. Inspect the dependency tree for cc, cmake and bindgen. Build from a clean target directory with CC and CXX pointing to failing commands. Keep the system linker available.

Run the two ten-minute file-format tests from the design in bounded processes on Linux after limits work. Record elapsed time, seeds and outcomes. Compare the language cases with CPython and rerun both 5,000-program suites. Include stored programs that exercise host roots, nested exceptions, suspended generators and interrupted cleanup.

Time the seven programs on a quiet Apple Silicon Mac. Require three consecutive passes within five runs, at least 24 feature checks and only the permitted threading failure. Record the extra control-flow benchmarks, Rust line count and size with the compiler. Report the ARM64 Linux musl results and the MicroPython comparison separately. Keep the underlying data and all failed attempts in evidence.

Obtain two independent reviews of the proposal before building and two of the finished change. Repeat affected checks on each correction. Report any unmet criterion. Passing the prototype leads to a separate design for Kipferl.
