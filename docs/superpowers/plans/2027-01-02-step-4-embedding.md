# Step 4 implementation plan

**Reviewed and revised, 2027-01-02.**

A Rust program should be able to load one compiled Python file into two engines, call Python functions and expose Rust functions to Python. Each engine owns its Python objects.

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

## Public API

Keep `Engine::builder().build()`, `Engine::run(&VerifiedProgram)`, `Engine::close(self)`, `StopHandle`, `compile` and `load`. Export the following operations from the public kringel crate.

| Operation | Contract |
|---|---|
| `Module::new(name)`, `module.function(name, callback)?`, `module.value(name, value)?` | Own the name and entries. Reject empty or duplicate members and reserved metadata before adding an entry. |
| `Engine::builder().module(tools).build()?` | Adding a module returns a builder with fallible construction. Register modules in order. Drop the whole engine on failure. The original builder without modules still returns an Engine directly. |
| `engine.register(module)?` | Return a Handle. Reject empty name components, duplicate modules and missing parents. On failure publish neither a registry entry nor a child attribute. |
| `engine.run_in(&module, &program)?` | Execute the body in the registered module identified by this handle. Reject a foreign handle or a non-module before linking. |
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

Use sealed `IntoPython` and `FromPython` traits. Accept borrowed strings on input. Return owned Rust values or handles. A separate `Arguments` trait treats an outer tuple as positional arguments. Use `()` for zero arguments, `((),)` for one None and `(EmptyTuple,)` for one empty tuple. As results, `()` accepts only None and `EmptyTuple` accepts only an empty tuple. A nested nonempty tuple is one Python tuple.

Give Engine and Context the same `call`, `call_handle`, `call_kw` and `call_handle_kw` forms. The keyword forms take a third argument of type `impl IntoIterator<Item = (&'a str, V)>` with `V: IntoPython`. Reject repeated names before dispatch. Top-level calls return `Result<R, HostError>` with `R: FromPython`. Distinguish invalid handles, registration and conversion errors from `HostError::Run(RunError)`. Preserve `RunError::Python` and `RunError::Stopped`.

Compile and run these registration forms in integration tests.

```rust
let mut tools = Module::new("tools");
tools.function("upper", |text: String| text.to_uppercase())?;
let prefix = String::from("A: ");
tools.try_function("shout", &["name"], move |_: &mut Context<'_>, name: String| {
    if name.is_empty() {
        return Err(CallbackError::value_error("empty"));
    }
    Ok(format!("{prefix}{}", name.to_uppercase()))
})?;
tools.try_function("again", &["x"], |ctx: &mut Context<'_>, x: i64| {
    let result: i64 = ctx.call("double", (x,))?;
    Ok(result)
})?;
let mut engine = Engine::builder().module(tools).build()?;
```

Implement typed adapters by arity, starting with zero through four arguments. Use `FnMut(A, ...) -> R` for positional-only `function`. Use `FnMut(&mut Context<'_>, A, ...) -> Result<R, CallbackError>` for `try_function`. Both require `Send + 'static`, owned `FromPython` arguments and an `IntoPython` result. Copy parameter names on registration and check uniqueness and arity. Bind positional values first, then keywords by name. Missing, duplicate, unexpected or mistyped arguments raise TypeError. Integer overflow raises OverflowError. Reject foreign handles even inside containers. Report invalid callback results as TypeError. Test None and empty tuple in both directions and a foreign handle deep inside a list of tuples. Provide explicit ValueError and RuntimeError constructors.

Context calls return `Result<R, CallbackError>`. Keep a nested Python exception in a rooted, engine-checked handle including its traceback, cause and context. Propagating it with `?` must raise that very object without calling `__str__`. Map nested host conversion failures to TypeError or OverflowError and invalid handles to RuntimeError. Format a PythonError only at the outer Rust boundary. Never allow a callback to turn a consumed stop or exhausted budget into success.

## Work in order

Each row starts from a tested commit. Parallel work uses separate files or checkouts. One integrator owns public exports, the interpreter loop and heap type tables. Keep the two dispatch modes and verified file format in sync.

The runner has 233,200 bytes left. These estimates are for the stripped runner, which excludes the compiler. They leave 43,200 bytes for overruns. Record deviations and their causes before integrating a row. The design sets the pass criteria.

| Row | Estimated growth | Measurements that could reveal a regression |
|---|---:|---|
| 1a. Memory accounting for new storage | 10,000 bytes | Startup, retained capacity and failed reservations |
| 1b. Handles and program lifetime | 30,000 bytes | Startup, retained memory after repeated runs and collection time with many handles |
| 2. Calls and conversions | 25,000 bytes | Calls into Python, `fib` and large nested return values |
| 3. Modules and callbacks | 50,000 bytes | Global reads, module function calls, `methods` and `churn` |
| 4a. Complete memory and step accounting | 45,000 bytes | All seven programs with accounting off, then with generous limits |
| 4b. Optional compilation | 30,000 bytes | Both binary sizes, startup and repeated compilation |
| 5. Acceptance | 0 bytes | Rerun the whole comparison on one build |

### 1a. Count storage across calls

Start with a private memory account owned by each engine. Keep it across calls, stops, failures and thread changes. Test the account with small limits before adding caches and roots. Each new table must use it from the start. Only expose the memory limit once row 4a covers existing storage too.

Check size arithmetic and reserve the full growth before changing state. Use fallible allocation and predictable capacity requests. Reconcile the charge with the actual capacity, including spare slots. When replacing a buffer, allow for both allocations while both exist. Undo reservations on failure. Credit only storage actually released. Clearing a vector leaves its capacity charged. Test exact fits, overflow, failed growth, refunds, engine isolation and repeated retained allocations across entries.

### 1b. Establish object ownership and repeated execution

**Rooted handles.** Add a root table next to the exception roots in `kringel-vm`. Keep all raw Value objects inside their VM. A public handle owns an opaque token that identifies the engine and a live slot. The table retains a weak token and traces its value while a strong token exists. Validate token identity as well as the slot before use. Cloning a handle keeps the object alive. Dropping the last handle needs no access to the VM and runs no Python. A stale token must never match a reused slot, even after the original engine has been dropped.

Test clones, drops on another thread, a handle that outlives its engine, repeated slot reuse, forced collection and a suspended generator reachable only by handle. Check that Engine stays Send and requires exclusive access. Keep the stop handle usable from another thread.

**Thread changes.** Refresh the Rust stack origin on every idle entry that can run Python, including collection, registration, calls and close. Reentry keeps the original stack origin and depth. Context borrows the active VM for the duration of one callback and implements neither Send nor Sync. Add compile-fail tests for escaping the callback and moving a Context to a scoped thread. Move a populated engine, immediately collect an abandoned generator on the new thread, call a retained function and close there.

**Program lifetime.** Today every run adds boxed Code objects and constants. Share an immutable verified program between engines. Cache the linked result by program identity and target namespace within an engine. Never key a cache by a borrowed address whose allocation can disappear. Keep instructions, inline caches, symbols and Python constants specific to the engine. A cache hit must still execute the module body, restore its docstring and preserve the existing rules for globals. Roll back incomplete loads.

Use a shared allocation for VerifiedProgram clones. Compare allocation identities and keep at least a weak reference for the lifetime of a cache key. Independently verified copies have distinct identities. Keep published code and constant tables until engine drop. Add `EngineBuilder::program_limit(usize)` with a default of 4,096 distinct program and namespace pairs. Check for a hit first. Reject the next new pair with `RunError::Limit(Limit::Programs)` before executing the body. A count bound does not bound bytes. Charge retained storage from the first link. Check linked namespace, constant and code indexes before dispatch. Keep engine-specific indexes out of stored files. Bump the format version and reject old files if the representation changes.

Stage a link before publishing it. Reserve and check every index, keep staged constants rooted and commit code, constants, global slots, docstring and cache entry together. A failed link consumes no program slot and leaves previous bindings intact. Interned names and unused capacity may remain and still count toward memory. Once the body starts, keep the link and all assignments already executed even if Python raises.

Class creation has its own lifetime bound of 65,536 type IDs including built-ins. Executing `class C: pass` again consumes another ID even on a cache hit. Keep the existing MemoryError at exhaustion. Never recycle published class or code IDs. Test both bounds with small artificial limits and a failed link followed by a successful retry. Retain an old callable, traceback and suspended generator and use them under Miri after distinct loads, collection and each failure.

Report peak and retained bytes after 10,000 calls and 10,000 runs of the same program. Separately load distinct programs to the bound. Include discarded classes, interned names, a large temporary stack and a large collection followed by small workloads.

### 2. Add Rust calls and conversions

Before enabling reentry, create one outer entry state with a remaining step count and a persistent stop or limit reason. Only the outer entry starts a new step budget. Nested callbacks, resumptions, exception formatting and cleanup share it. Frame depth and Rust stack exhaustion still raise catchable RecursionError. Keep the 1 MiB default Rust recursion allowance and require another 1 MiB of headroom on entry. Allow hosts to reduce the allowance. Check before crossing into Rust or reentering Python. Document that a Rust callback must reserve space for its own stack use.

Implement top-level Rust calls with the same reset, stop, error conversion and finalization rules as run. A nested call must preserve the caller's frames, reserved registers, active exception and generator owners. Use the existing rooted call path. Never retain a reference into a register array or table across a call that can grow it. Do not suppress collection for the whole callback.

Root the callee and every converted value as soon as it exists, including partial containers, keys and the keyword dictionary. `call_values` protects the positional registers but expects the caller to keep that dictionary alive. Transfer the result to a temporary root before releasing argument roots. Keep it through conversion and cleanup until an owned result or a public handle takes over. Restore the previous root depth on every exit. Under Miri, pass a fresh keyword-only list through a callback that calls Python and forces collection before reading it again.

Latch an observed stop or host limit on the outer entry. Check the latch after every callback, even when Rust catches the nested error and returns success. Refuse further nested work and bypass Python handlers and cleanup. Consume the request once at the outer boundary. If an exception already exists when a stop arrives, return its stored text, chain and traceback without invoking Python. Retain the current placeholder for messages that would require formatting. Test interrupted cleanup and a suspended handler across an interrupted entry. Test ignored nested cancellation, a bare except, a clean next entry and rethrow of an exception whose `__str__` records calls.

Provide checked conversions for signed and unsigned integers, floats, booleans, strings, bytes, lists, tuples, dictionaries, None and handles. Use an explicit bytes type so a byte string differs from a list of integers. Keep bool distinct from int. Test exact boundaries, overflow, Unicode, duplicate keys after conversion, recursive containers and failure halfway through a nested result. Report the failing argument or element. Use handles for identity and cycles.

Test external calls to a Python function, a bound method, a class and a callable instance. Compare argument failures, positional-only and keyword-only arguments, defaults, errors raised in descriptors and chained errors with CPython 3.12. Confirm reuse after each failure.

### 3. Register modules and capturing Rust functions

Fix the compiler boundary before implementing namespaces. Give the VM an optional compiler function taking source, filename and mode and returning a verified program or a diagnostic with kind, message and location. Define the interface without Ruff types. Have the public kringel crate install the adapter during engine construction when its compiler feature is enabled. Keep the VM independent of the compiler. Build the runner separately so Cargo feature unification cannot add the compiler to it.

Reuse the private registry and import instructions from step 3. Add a traced host callable with an owned name and a Send closure. Store the callback in a way that permits a nested Python call without borrowing the heap or an engine table across that call. One option is an engine-owned callback slot from which a mutable closure is temporarily taken. Reject recursive use of the same active mutable callback with RuntimeError. Restore the slot on all exits, including unwinding builds. Never hold a mutex while entering Python. Drop captured Rust state exactly once.

Keep the fast indexed lookup for main. For registered modules, link each function to its defining module and resolve global operands through a table of names. The actual module dictionary is the sole source of bindings. Read, store and delete there directly, including in retained functions and resumed frames. Fall back to built-ins only on a missing global read. Do not copy bindings at entry or exit. Validate cached method calls after a module attribute is replaced or deleted. Never inject the module as an implicit receiver.

Use `run_in` to execute one program in two modules. Retain both functions, mutate one module through attribute assignment, `__dict__.update()` and `pop()`, and check both functions after each change. Include shadowing and deleting a built-in, more than 128 names, two engines with the same module name, dotted names and imports across suspension.

Run the example in both modes. Add a Python to Rust to Python call where the inner function raises while an outer exception is being handled. Check context, identity, stack growth and subsequent reuse. Test alternating recursion across the language boundary on a small Rust stack.

### 4a. Complete host limits

Expose optional step and engine memory limits through fallible construction. Charge engine setup too. Retain the existing per-object bound. Return `RunError::Limit(Limit::Memory)` or `RunError::Limit(Limit::Steps)` without running Python or allocating to report the failure. Keep the one-shot stop contract. Test simultaneous stop and failure, interruption during close and successful reuse after a failed entry.

Count heap objects, slab pages, backing buffers, large integers, registers, frames, suspended state, code, constants, symbols, classes, caches, callback slots and roots. Charge each allocation once per engine that retains it. Include the full retained share of immutable code in each such engine. Exclude allocator metadata, thread stacks, host inputs and outputs, Rust closure captures, writer buffers and temporary compiler workspace. Document these exclusions. The budget limits engine storage, not process memory. Count VM-owned source copies and compiler results. Keep the compiler's nesting checks and separate 16 MiB stack.

Reserve register, frame, owner and handler capacity before moving any suspended state. Test denial at each growth point with a small limit. Confirm that the program counter, registers, delegated generator, handlers and owner state are intact and resume successfully after space is freed. Also test failed linking and repeated calls that retain globals until the budget runs out.

Charge one step before each bytecode instruction, including fast calls and backward jumps. Charge one more per exception-handler transfer, per native iteration over an item and per finalizer started. Include unpacking, iterator processing and native loops that can repeat without fetching bytecode. Do not charge a fast call a second time for dispatch. A budget of N allows exactly N charged operations. Test the handler cycle from `handler_cycle_checks_interrupts_and_slots_stay_rooted` without external cancellation. Check exact boundaries in both dispatch modes. A blocking Rust callback must cooperate with cancellation.

### 4b. Enable optional compilation

Remove eval, exec and compile from the missing built-ins list. Install ordinary shadowable built-ins in both configurations. Without the compiler hook, calling them raises RuntimeError explaining how to enable the compiler feature. With the hook, support expression and statement compilation, verified code objects, separate namespaces and source locations. Resolve names in the supplied scopes, including when a function outlives the eval or exec that defined it. Match CPython 3.12 for implicit caller locals, explicit globals and locals, code object reuse, shadowing and syntax error locations.

Run identical stored files through separately built binaries with and without the feature. Check both dependency trees and verify the stripped runner contains no parser. Test malformed and deeply nested input through the guarded compiler entry.

### 5. Decide whether the prototype passes

Start from the step 3 runner at 1,266,800 bytes. There are 233,200 bytes left under the 1,500,000-byte limit. Record runner and compiler growth per row. Investigate changes in startup, global access, host calls and collection with alternating trials. Keep the same release build for all required measurements.

Run the full checks in both dispatch modes, including all step 3 regressions through `1fb1044`. Run with forced collection, Miri, AddressSanitizer and the Linux, macOS and Windows jobs. Exercise the public example with and without the compiler. Inspect the dependency tree for cc, cmake and bindgen. Build from a clean target directory with CC and CXX pointing to failing commands. Keep the system linker available.

Run the two file-format checks separately on Linux for ten minutes each. Feed random bytes to the loader. In the second run, mutate valid files and execute accepted programs under VM step and memory limits. Apply independent process limits to both. Record elapsed time, seeds and outcomes. Investigate crashes and timeouts before claiming a pass. List a normal, edge and error case for each supported feature. Compare output and exception types with CPython 3.12 and rerun both 5,000-program suites. Include stored programs that exercise host roots, nested exceptions, suspended generators and interrupted cleanup.

Use the same stripped runner on a quiet Apple Silicon Mac. Run the existing `evidence/measure.py` gate with accounting disabled and repeat with generous limits enabled to quantify overhead. Record both sets separately. Each default run must pass all 15 checks, including peak memory for every program. Require three consecutive passing default runs within five attempts, at least 24 feature checks and only the permitted threading failure. Record the extra control-flow benchmarks, Rust line count and size with the compiler. Report the ARM64 Linux musl results and the MicroPython comparison separately. Keep the underlying data and all failed attempts in evidence.

Both proposal reviews are addressed above. Obtain two independent reviews of the finished change. Repeat affected checks on each correction. Report any unmet criterion. Passing the prototype leads to a separate design for Kipferl.
