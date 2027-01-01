# Step 3 implementation plan

**Reviewed on 2027-01-01.** This plan incorporates the changes requested in both independent reviews. Start implementation after merging the first speed round. Review the finished step again before merging it.

Step 3 lets Python programs recover from errors, suspend work and run cleanup code. Build exceptions first. A generator can catch an error sent into it, and a context manager can suppress an error as it exits. Both need the same rules for exceptions.

The [first speed round](../../../evidence/speed-round-1-results.md) passed 18 of 25 checks at `2c966bc`. Reach 24 by adding generator expressions, `send`, `finally` in a generator, `raise from`, exception context and `async def`. Only `import threading` may fail. Test the rest of the [language requirements](../specs/2026-12-31-kringel-prototype-design.md#python-support) separately. For example, the feature check for `async def` never runs the function.

## Scope and order

Use CPython 3.12 as the reference. Keep unsupported syntax explicit, including `except*`, `async for`, async comprehensions, async generators and generic type parameters. Include `async with`. Leave the event loop, threads, standard library and loading Python files outside the prototype.

Implement imports of registered names against a private engine registry in task 8. Step 4 supplies the public Rust registration API, host functions and per-module global storage. A Python file cannot register itself by importing an unknown name.

Each row starts from the checked result of the previous row. Tasks on the same row can run in separate checkouts. The lead owns shared files, integrates each change and reruns the affected tests before handing out the next row.

| Row | Work that can run together | Required result |
|---|---|---|
| 1 | 1. Exception objects and error roots. 2. Format and verifier. | Round-trip the format and inspect a rooted native error in a virtual machine (VM) test. |
| 2 | 3. Unwinding and the compiler for `try`. 4. Runtime type hints. | Run nested handlers, then enable the pending annotation cases. |
| 3 | 5. Generator frames and collection. 6. Context managers. 7. Patterns. | A generator can suspend inside an exception handler. Ordinary `with` and `match` work. |
| 4 | 8. Imports. 9. Delegation and coroutines. 10. Comparison tools. | Run the combined cases and reproduce differences by seed. |
| 5 | 11. Integration, measurement and review. | Publish results and decide whether step 4 can begin. |

A root is a value the garbage collector must keep alive. Row 1 establishes the type layout and roots. Row 2 makes errors catchable in Python.

Paths below are relative to `crates/kringel-vm/src` unless they name a crate or a repository directory. The lead edits the shared tables in `heap/{mod,objects}.rs`, `types/mod.rs`, `interpreter/{mod,load,run}.rs`, the bytecode crate and the compiler's central visitors. Task 2 owns the format files during row 1. Other authors supply small patches for these files with their private modules and tests. The lead applies the patches in task order. Each task must pass alone with its patches. For task 1 use a Rust test that propagates the same exception instance twice. Add the Python identity case in task 3. Keep unfinished instructions rejected by the verifier until their handlers work. Never accept a silent placeholder.

## Size and speed

The runner has 366,512 bytes left under the 1,500,000-byte limit. These are planning estimates for added bytes in the stripped Apple Silicon runner and for possible slowdowns. Investigate an overrun before continuing. Record the cause and any change to the estimates. The [design limits](../specs/2026-12-31-kringel-prototype-design.md#pass-or-stop) apply to the combined build.

| Task | Extra bytes | Existing work to check and estimated extra time |
|---|---:|---|
| 1 | 42,000 | `hello` startup up to 0.1 ms for built-in types |
| 2 | 12,000 | `hello` up to 0.05 ms for verification and linking |
| 3 | 30,000 | `fib` and `methods` up to 3% for frame bookkeeping |
| 4 | 16,000 | `loop` up to 1% for operator dispatch |
| 5 | 42,000 | `fib`, `churn` and `containers` up to 3% for calls, iteration and collection |
| 6 | 9,000 | `methods` up to 1% for special method lookup |
| 7 | 21,000 | `containers` up to 1% for type flags |
| 8 | 12,000 | `hello` up to 0.05 ms for an empty registry |
| 9 | 24,000 | `containers` up to 2% for delegation |
| 10 and 11 | 0 | No changes to the runner for test tools or reports |

The estimates add up to 208,000 bytes. That leaves 158,512 bytes for step 4 and overruns. Compare each row with its parent on the same quiet Mac. Use `mise run measure -- --instructions` for a first look at changes in instruction counts. Confirm a suspected slowdown with alternating timed runs. Track the size of the compiler separately. Keep one build for the final decision. If size becomes tight, measure `opt-level = "s"` for the VM before splitting crates.

Add three timed programs in `evidence/benchmarks`. Start with a loop that raises and catches `ValueError` in row 2. Add a generator loop and repeated `with` blocks after row 3. Check outputs against CPython. Keep them separate from the seven required benchmarks. Record instruction counts and median times from seven alternating runs on a quiet Mac. Compare with PocketPy where it can run the same code. Before row 4, save the first passing Kringel build for each program as its baseline. Investigate later slowdowns above 10% and record the reason.

## 1. Give Python errors an identity

Own `error.rs`, `types/exception.rs`, the error conversion in `lib.rs` and the built-in exception list. Test identity and custom attributes after propagation.

- Register the hierarchy in `ErrorKind` with real Python types. Use one source for names, parents and built-in IDs. Allow subclasses, instance dictionaries and overrides. Remove supported names from `kringel-bytecode/src/built_ins.rs`. Check the reserved type and shape ranges.
- Replace the three-element buffer in `ensure_mro_filled`. Visit the entire method resolution order in reverse, taking one copied type ID at a time. Fill bases before subclasses. Test each exception as the first type used in a fresh engine. Check `ZeroDivisionError('x').args` and its `__traceback__` before touching `BaseException`.
- Add a traced `ExceptionObject` with `args`, `cause`, `context`, `traceback`, `suppress_context` and the extra fields of built-in errors. Keep `StopIteration.value` independently writable. Preserve a missing key itself in `KeyError.args` and an assertion's original argument. Audit message-only constructors for structured data such as Unicode errors and name lookups.
- Keep `Raised::Stopped` and `Raised::Error(Box<Failure>)`. Use `Failure::Native(ErrorKind, String)` only where the message fully describes the arguments. Use `Failure::Object(RootedException)` for a Python object. Keep `Result<Value, Raised>` at 16 bytes. Replace kind-only tests with `Vm::is_error(&self, error: &Raised, kind: ErrorKind) -> bool` using the real inheritance chain.
- Track context per raise. `Failure::Native` needs context. `Failure::Object` already has it. A new explicit raise attaches the active exception before constructing the rooted failure. When materializing a native failure, attach context once before any handler is removed. If it escapes, carry that object through Rust callbacks. A bare raise or forwarding an error only propagates it. Never attach context again on re-entry. Keep this distinction out of the Python instance, which may be raised again.
- `Vm::raise_object(&mut self, exc: Value) -> Raised` validates the object and roots it before returning. A private `RootedException` owns a token (`Arc<()>`) and the value. The interpreter retains pairs of weak tokens and values. Prune expired pairs before marking and periodically on insertion, even when collection is deferred. Trace every live pair in both collection paths. A nested callback can now raise a second error without losing the first. Keep tokens local to one engine.
- `Vm::materialize(&mut self, error: Raised) -> Result<Value, Raised>` returns an existing object or constructs the native error without invoking user code. Propagate a stop unchanged. Install the result in a traced slot before any further callback or collection. Tracebacks are linked Python objects holding `CodeId`, instruction index and the next traceback. Keep the line and next link available to `__exit__`. Materialize display text only when requested.
- Convert an uncaught error in `Vm::finish(&mut self, ...)` while its roots still exist, before clearing the interpreter. Replace `From<Raised>` with this engine-aware conversion. Expose `PythonError { type_name: String, kind: Option<ErrorKind>, message: String, traceback: Vec<TraceEntry>, chain: Vec<ChainedError> }`. Use `None` for a user-defined type. Each chain entry owns the same four details and a cause or context link. Follow the visible chain iteratively with an identity set. Handle a failing `__str__` without losing the original type or line. Update CLI, examples, comparison tools and Rust callers together.

Check a callback invoked by `list(map(cb, [1]))` inside an `IndexError` handler. Have `cb` catch a `KeyError` and raise a `ValueError`. The context chain must remain `ValueError`, `KeyError`, `IndexError` after crossing Rust.

Test nested callbacks during formatting, cyclic causes, a failing key representation, custom subclasses of `BaseException` and an error that outlives its engine. Check that repeated caught errors release their roots.

## 2. Define what the compiler can send to the engine

Own `kringel-bytecode/src/{lib,encode,decode,verify}.rs`. Bump version 2 to 3. Add `kind: FunctionKind` and `handlers: Vec<ExceptionHandler>` to `Function` and linked `Code`. Encode `Plain = 0`, `Generator = 1` and `Coroutine = 2` as one byte. Reject other values and a resumable module or class body. Update every constructor, stored test program and version error test.

An `ExceptionHandler` is `{ start: u32, end: u32, target: u32, exc: u16, keep: u16 }`. Instruction indexes count from zero. The compiler splits nested regions into sorted, disjoint half-open ranges. At each instruction store only the innermost action. Protect its handler with the outer action, so propagation can continue there. `keep` counts slots to retain in this frame before pushing the new exception. Count empty slots too. Search by `start` only on failure.

Reject empty, overlapping, out-of-order or out-of-bounds ranges. Check every target and register. Reject targets inside their own range. Bound the depth per frame by the number of instructions. Check each push and reject invalid depths even on cyclic paths. Bound counts by the remaining file before allocation. Treat `CallKeywords` and its `KeywordNames` as a pair. No boundary may split them. No jump, handler or resume may enter metadata. Preserve the final `Return` or `Jump` rule by emitting a terminal return even after a raise.

Use this operand contract in both dispatch modes. Letters denote registers unless described otherwise. Append opcodes after `RaiseAssertion`. Require zero for unused fields of new instructions.

| Instruction | Effect |
|---|---|
| `Raise a b` | Mode `b` is 0 for bare raise, 1 for `a`, 2 for `a from a+1`. |
| `PushNoExc` | Push an empty slot on a normal path into a shared cleanup body. |
| `Reraise`, `PopExc` | Propagate and pop the top exception without adding a traceback entry, or discard the top slot. Reject an empty slot for `Reraise`. |
| `CheckExc a b c` | Write whether exception `b` matches type or tuple `c` into `a`. |
| `BindSpecial a b c` | Bind method number `c` on the type of `b` into `a`. Allow only enter, exit, async enter and async exit. |
| `ExcInfo a b` | Write the actual type, exception `b` and traceback into `a..a+3`. |
| `Yield a b` | Suspend with `a`. Write the next sent value to `b`. |
| `Delegate a b c` | Prepare an iterator from `b` in `a` for `yield from` (0), `await` (1) or the implicit await of `__aenter__` (2) or `__aexit__` (3). The last two modes name the method in a `TypeError`. |
| `Send a b c` | Advance delegate `b` with `c`. Store its yield or return in `a`. Skip the following `Jump` on yield and take it on completion. |
| `GetLen a b` | Use `len_in_registers` on `b` and write the Python integer length into `a`. Ignore a rebound global `len`. |
| `MatchSequence a b`, `MatchMapping a b` | Write a boolean for subject `b`. |
| `MatchKeys a b c` | Write a tuple of values for the key tuple `c` in subject `b`, or `None` on a miss. |
| `MatchClass a b c` | Read subject, class and keyword names at `b..b+3`. Use positional count `c`. Write a tuple or `None`. |
| `Import a index`, `ImportFrom a b c` | Load a registered module by name index into `a`, or read name `c` from module `b` into `a`. |

Check all operand spans with widened arithmetic. Read all inputs before writing overlapping destinations. Validate mode, kind, the successor of `Yield` and both successors of `Send` including the required jump. Restrict delegation mode to the matching kind. Require `Send a b c`, a completion jump, `Yield a c` and a jump back to that `Send`. Reject jumps or handler entries into the middle of the sequence. Require distinct result, delegate and send registers. For `Import`, check the wide index against `Program::names` and link it to a symbol. For `ImportFrom` use a register holding a string for `c` to avoid narrowing a linked symbol. Validate all dynamic values, including tuples of strings, before use. Reject unset inputs and invalid handler depths at runtime. Never let a forged `PopExc` remove a caller's state.

Make `Tables::link` return a private transparent `LinkedInstruction(Instruction)`. Only the linker and checked internal test builders can create one. Keep the exhaustive match, update the pointer types and assert unchanged layout. Exercise every new operand at the limit and one beyond it, truncated tables, incompatible versions, jumps into metadata and a valid round trip.

## 3. Catch errors and run cleanup

Own `interpreter/unwind.rs`, `kringel-compiler/src/lower/exceptions.rs` and the scope and loop changes. Use `try` with two handlers, `else` and `finally` as the first end-to-end case.

### Returning to a handler

Add `exc_base: u32` in the padding of `Frame`. Assert 32 bytes. The base locates the caller's handled slots in constant time, even with malformed bytecode. Measure this cost on `fib`. Initialize it on every push, including direct property calls, constructors and Rust entries. Store handled exceptions in a traced `Interpreter::handled: Vec<Value>`. A called function can see its caller's active error for bare `raise`. It may only pop its own entries. Use `Value::NONE` for an empty slot. Skip empty slots for bare raise and implicit context, including across calls. Keep the slots across suspension.

1. Save the continuation in `frame.next` before any call that may enter Python. Cover direct native calls, built-in argument binding, slow operators, attribute hooks and `op_for_iter_other`. Keep the range and integer fast paths free of stores. Measure direct native calls separately. Elide a store only if the callback always stops at its own entry and the outer failure still has its exact location. For `CallKeywords` save the position after the pair and map back to the call for traceback and handler lookup.
2. Check argument registers and recursion limits before writing a receiver in `op_call_other`. In the constructor path validate the real arguments before decrementing `first`. The reserved receiver slot may be unset. Keep locals, saved exit methods and pending returns below the temporary registers a child call can overwrite.
3. Change `State::fail` to take `&mut self`. Use `fail_unwind(vm: &mut Vm, st: &mut State, error: Raised) -> dispatch::Step`. A cold helper returns `Caught` or `Escaped(Raised)`. Return to the inlined dispatch path before continuing so repeated catches cannot grow the Rust stack. On a stop keep the existing stop path. Python cannot catch, suppress or delay it with cleanup code.
4. Follow task 1's context rule on each new raise. When crossing a callback boundary, preserve the context that the inner call set. Avoid cycles, preserve explicit causes and set suppression for `from None`. Prepend the failing frame's location once, including a frame that catches the error. A bare raise or compiler reraising an existing exception skips the duplicate location in that frame. An explicit `raise e` adds its own location. Bare `raise` outside an active exception raises `RuntimeError`.
5. Search using the failing instruction index. On a hit, validate `keep` against the current frame's handled count. Truncate to `exc_base + keep`, push the exception and write it into `exc`. Keep the frame. Reload `st.next`, `st.registers` and `st.sites` from that frame and the current stack. Resume via `st.next(vm)` after dropping Rust temporaries. Keep the tail-call and switch loops equivalent.
6. On a miss truncate to `exc_base`, use `pop_frame` to release any pending `__init__` object, then inspect the parent at its saved call site. A failed property setter must skip its success path. Stop at each Rust entry and let the native caller handle or propagate the error. For `fail_wrong_init`, capture the invalid result and remove the initializer and its pending object once. Restore the caller's pointers and use its saved call location, including the two-instruction keyword form. Route this error through the common handler search. Never pair the initializer's instruction pointer with the caller's code. Only an escape writes `st.error` and uses `done_error`. Check interrupts on repeated transfers, including a handler cycle in a damaged file.
7. Restore handled depth on every return, including the direct `FrameKind::Call` pop. Reset temporary state after a stop or host panic. A second run must keep valid globals and see no stale handler.

### Compiling the exits

Record an action stack on `Lowering::body` and the action depth of each loop. Emit protected ranges as instructions are appended. Keep name analysis conservative at each join. A failure can precede any assignment in a `try`. At handler entry invalidate assumptions about locals that the protected body may set or delete. Collect bindings for `except as`, including cells, class names and globals.

- Evaluate handler types in order only on failure. Validate every member of an exception tuple before matching. Match real exception ancestry. A failing type expression escapes to the enclosing handler. Run `else` only after normal fallthrough and outside the sibling handlers.
- Clear and delete an `except as` name on every exit, even if rebound. Restore the earlier handled state before leaving. Generate a protected cleanup path for a failure in the handler itself. Reject a bare handler before another handler.
- Route fallthrough, return, break, continue and exceptional exit to one body per `finally`. Reserve hidden registers for the reason and saved result. Use compiler-generated comparisons and jumps to fixed labels. Never jump to an address from a register. Evaluate a return expression once before cleanup. Only cross actions between the exit and its destination.
- Give every path into a shared `finally` the same handled depth. The handler pushes the pending exception. Other paths emit `PushNoExc`. Nested handlers retain this slot in `keep`. Pop it exactly once by reraising, discarding it or unwinding to an outer depth.
- Restore the previous `.comprehension` marker on exceptional exits from class comprehensions. Check `dir()` and `vars()` in the class body after a caught failure.
- Compile the cleanup body with its own action removed. A new exit replaces the pending one. Restore handled depth even when that exit suppresses an exception. An ordinary end dispatches the saved reason, forwarding it through enclosing actions. Keep the saved registers live over `yield`. Bound nesting and test that nested cleanup does not duplicate bodies exponentially.

Test one `finally` that catches an inner `ValueError` on both return and failure. On return its context is `None`. On failure it sees the pending `KeyError`. After the inner catch, a new `TypeError` must still have that `KeyError` as context. Also catch the error from `__init__` returning an integer with both positional and keyword calls.

Run both dispatch modes with a handler that calls a cached property after a deep callback grows the stack. Test failing constructors and setters, keyword calls, nested bare raise and an exception in `else`. Cover deleted aliases, return inside `finally` and loop control across nested `finally` blocks. Check traceback line numbers through a native callback and a stopped engine reused for another run.

## 4. Support type hints as expressions

Own `types/annotations.rs` and the corresponding type methods. Use the existing evaluation order in the compiler. Implement `X | Y` and `list[int]` as runtime values, including outside annotations.

Add traced union members and generic alias origin and arguments. Implement `__or__`, `__ror__` and built-in `__class_getitem__` through the normal protocol. Honor metaclass overrides. Flatten nested unions, remove duplicates in order, normalize `None` and collapse singletons. Support equality, hashing, display, `__args__`, alias `__origin__`, construction through the origin and use as a base through `__mro_entries__`.

Test `isinstance` and `issubclass` with unions. Test members lazily from left to right. `isinstance(1, int | list[str])` returns `True`. The reverse order raises `TypeError` before reaching `int`. Cover custom classes, reflected operators, nested aliases and side effects in function and class annotations. Remove the corresponding waits in `tests/cases/expressions.py`. Leave `type` statements and type parameter syntax unsupported.

## 5. Suspend and resume one Python frame

Own `types/generator.rs`, `interpreter/resume.rs`, the collection changes, and `kringel-compiler/src/lower/generators.rs`. Replace `PausedFrame`, `SavedFrame` and `paused_frames` along with their tests. A dead cycle through a generator's own locals must be collectible.

### Creation and iteration

Classify a scope before lowering, including unreachable yields. Respect nested functions, lambdas and comprehensions. Reject illegal yields at compile time. For a generator expression, evaluate and obtain the outer iterator immediately. Pass it into a hidden generator function. Defer inner iterables, filters and the result expression. Preserve closure cells and the binding rules for assignment expressions.

Only plain functions qualify for plain call, constructor and property frame shortcuts. Set `plain_count` to `NEVER_PLAIN` for resumable functions. Guard `try_push_simple` through `Code::is_simple` and branch on `FunctionKind` in `push_function_slow` before pushing a frame. Return an immediate object or a pushed frame explicitly to all callers, including `push_local_function` and `begin_property_call`. Test `def g(n=3): yield n`, a generator initializer, getter and setter. Check that the initializer raises `TypeError`, the getter returns a generator and the setter discards it.

Exercise the other paths for bound methods, defaults, keywords, spread calls and Rust callbacks. Use the existing binder at call time. Copy the arguments and free cells into initialized storage before releasing temporary roots. Defer the initial `MakeCell` instructions and the body until first resume.

Use one traced payload for generator and coroutine types. Store `function: Value`, `code: CodeId`, `pc: u32`, `send_reg: u16`, `registers: Box<[Value]>`, `handled: Vec<Value>`, `delegate: Value`, `delegate_pc: Option<u32>` and the state. Store indexes only. Account for owned buffers in the collector. Keep running owners on a separate traced stack indexed by resumable frames.

| State | Operation | Result |
|---|---|---|
| Created | First `next` or `send(None)` | Enter at zero. Reject a non-`None` send without starting the body. |
| Created | Valid `throw` before first resume | Close and propagate the original error at the definition line. Skip the body, its handlers and the `StopIteration` conversion for generators and coroutines. |
| Running | Recursive resume, throw or close | Raise the appropriate re-entry error and keep the original activation. |
| Suspended | Send or throw | Restore registers and local handlers. Write the sent value or inject at the preceding yield. |
| Created or suspended | Close | Close an unstarted frame directly. Otherwise inject `GeneratorExit`. |
| Closed | Generator next, throw or close | Signal exhaustion, propagate the supplied error or return `None` respectively. |

Use `ResumeInput::{Send(Value), Throw(Value), Close}` and `ResumeResult::{Yielded(Value), Returned(Value)}`. Errors travel separately as `Raised`. Check stack space and frame depth before changing state. On interruption close abandoned running owners and clear their active stack during reset. On resume move only this generator's handled entries above the new caller's depth. On suspension save only that suffix. Clear inactive copies of live registers. A failed resume must leave a valid state and no extra roots.

- For direct `ForIter` and `Send` use `FrameKind::Generator`. Save the following jump as the caller continuation. On yield write the result and skip that jump. On completion take the jump, writing the return value only for `Send`. Stay in the dispatch loop. For Rust callers use `FrameKind::GeneratorEntry` above `stack_end()` and respect `reserved_end`. Treat it as an entry in stack scans and unwinding. Use the existing Rust stack guard for nested callbacks.
- `Yield` saves the next instruction index, the destination of a later send and the frame contents in reusable storage. On return or escaping error close the frame and release its locals. Distinguish yield from return at a Rust entry by the owner's state. Never return `UNSET` through `dispatch::done`. Reload the caller's three pointers on either path.
- Add `Vm::step_in_registers(iterator) -> Result<ResumeResult, Raised>`. An ordinary exhausted iterator returns `Returned(Value::NONE)` without allocating. An explicit `StopIteration` from user code stays intact until consumed. Use the existing `next_in_registers` as the adapter that drops completion details for loops. Preserve exceptions through `map` and other forwarding iterators. Check that `next(map(f, [1]))` preserves `33` when `f` raises `StopIteration(33)`. `next(it, default)` consumes exhaustion. `next(it)` propagates the original exception or constructs one at this boundary. Distinguish bare exhaustion from a returned tuple that must be one argument.
- Test `throw` with an exception instance, class and legacy arguments. Convert an accidental `StopIteration` escaping a generator into `RuntimeError` with the original cause. Normal return bypasses that conversion. A yield during close raises `RuntimeError` and leaves the generator suspended. Test explicit close, repeated close, callbacks that re-enter and release after a stop.

### Collection and shutdown

Trace all suspended values, active owners, pending exceptions and queued generators. Follow `vm.rs` for every collecting call. Root surviving locals before binding descriptors or invoking callbacks. Audit `fold`, `map`, `filter`, `sum`, `list`, `sorted`, unpacking and dictionary iteration. Move long-running paths to rooted `*_in_registers` or `call_values` calls. Never reset an outer `without_collection` counter to force collection.

After marking ordinary roots, identify unreachable suspended owners with pending cleanup, active delegation or a protected yield. Queue them once, then mark the queue and everything it reaches **before sweeping**. Apply the same rule to collection during debug checks. Keep collection free of Python calls.

Request a drain at `op_interrupt` or normal run completion. Release heap borrows first. Root the current item and isolate its handled exceptions from those of the interrupted code. Keep the saved state traced. Save the continuation before draining. An interrupt that observes a stop must bypass all finalizers. Restore the interrupted state and reload `st.registers`, `st.next` and `st.sites` before dispatch. Test a finalizer that grows the stack after `shrink_stack` in both modes under AddressSanitizer and in the Miri suite. Prevent recursive draining. A finalizer can allocate, raise or publish itself in a global. Keep resurrected objects valid and report unhandled cleanup failures separately from any pending error.

Define orderly shutdown as `Engine::close(self) -> Result<(), RunError>`. Have both command-line programs call it after execution, including a Python failure. Close outstanding suspended owners while code, globals and output still exist. Close before flushing output. Preserve the original failure if shutdown also fails. Rust `Drop` releases storage without executing Python. Check `StopHandle` during explicit shutdown. Bound repeated scheduling of new finalizers.

On a host stop, discard queued cleanup and close suspended owners without running Python. Handle `Raised::Stopped` even if the interrupt already consumed the request. Cover a pending stop before entry as well. A stopped engine must never restart abandoned cleanup on shutdown. Test a suspended generator with an endless `finally`. Verify that stop, reuse and drop all finish. Also interrupt explicit close from another thread. Test cycles, resurrection, cleanup that starts another collection, a stopped running owner and a generator retained across two runs. Use a Rust collection hook for timing assertions. CPython can finalize earlier than Kringel.

## 6. Enter and leave context managers

Own `kringel-compiler/src/lower/with.rs` and `interpreter/context.rs`. Reuse task 3's action stack. Add `Special::{Enter, Exit, AEnter, AExit}`. Keep `LoadSpecial` for singletons. Use `BindSpecial` to look up descriptors on the manager's type, bypassing instance attributes.

1. Evaluate the manager once. Bind enter, then exit, then call enter. Keep the bound exit callable in a reserved register. A missing method gives the protocol error before entry.
2. Start protection after successful entry and before assigning the `as` target. Nest multiple managers left to right. If entry of the second fails, run the first exit.
3. On normal flow, return, break or continue call exit with three `None` values. Ignore the result. On error use `ExcInfo` and keep that error active. Test truth only here. Suppress on truth, otherwise reraise. A failure during exit or truth testing gets the original context.
4. In task 9 await both calls for `async with`. Leave the protected range before invoking exit so it cannot call itself on failure.

Compare the exact log of descriptor binding, calls and assignments. Test a failed unpack, suppression by the inner manager, a raising `__bool__` and an exception whose traceback the manager inspects.

## 7. Match a subject once

Own `kringel-compiler/src/lower/patterns.rs`, pattern binding in `scope/collect.rs` and `interpreter/patterns.rs`. Evaluate the subject once. Give each case a failure label, separate temporary captures and a success path. Commit captures before evaluating the guard. On a false guard continue with the bindings visible. Make every successful alternative use the same capture names and destinations.

- Use identity for `None` and booleans. Use Python equality and truth for other literals and dotted values. Support wildcard, capture, `as`, grouping, alternatives and guards. Reject duplicate captures, inconsistent alternatives and unreachable cases.
- Add inherited sequence and mapping flags in `compute_flags`. Reuse `HAS_CUSTOM_CLASS`. Lists, tuples and ranges qualify as sequences. Exclude text, bytes and mere iterators. Set the mapping flag on `dict` and `mappingproxy` and inherit it in subclasses. Match `A.__dict__` against a method name.
- Use `GetLen` for exact or minimum length tests. With all wildcards, skip unpacking. A lone `[*_]` skips the length test too. For fixed captures or a named star, unpack through iteration. For a discarded star, index only captured or tested elements. Compute trailing positions from the length as CPython does. Trace a list subclass with overridden `__len__`, `__iter__` and `__getitem__` and shadow the global `len`. Check that `[a, _]` iterates and `[a, *_]` reads index zero.
- For mapping patterns, evaluate keys in order and call the two-argument `get` with a private missing marker. Keep a stored `None` distinct from a miss. Detect duplicate literal keys at compile time and equal dynamic keys at runtime. Build a fresh remainder dictionary for `**rest`.
- For class patterns, validate the class and use the existing instance protocol. Respect `__match_args__`, built-in single positional matches, duplicate attributes and descriptors. Treat only `AttributeError` during subject attribute lookup as a miss. Propagate other errors.

Test a subject with side effects, a false guard that leaves a name and equal keys `1` and `True`. Try a mapping with `__missing__`, malformed class metadata and a property that raises. Include pattern captures read by a closure and guard failures inside `try`.

### Integration after row 3

Test loop control across two managers and close a suspended generator inside `with`. Include an exit that raises while the generator closes. Run these tests after tasks 5 and 6 have both landed.

## 8. Resolve registered modules

Own `types/module.rs` and `kringel-compiler/src/lower/imports.rs`. Use a private, traced registry per engine keyed by absolute module name. Provide `Vm::register_module(&mut self, name: &str, namespace: Value) -> Result<Value, Raised>` for a dictionary namespace and `Vm::import_module(&mut self, name: &str) -> Result<Value, Raised>`. Use the same module object on repeated import. Keep module attributes in its namespace. Step 4 will populate it from the Rust builder.

Handle `import tools`, `import tools as t` and `from tools import name as alias`, including multiple names and normal local binding rules. Support dotted names when the parent packages and child are registered. Register parents first and set each child attribute on the parent. For `from pkg import child` try the attribute first, then the registered module `pkg.child` before raising `ImportError`. Bind the first component for an unaliased dotted import. Give a clear unsupported error for relative, star and future imports until their semantics exist. No filesystem search. Raise `ModuleNotFoundError` for an unknown module and `ImportError` for a missing member.

Move the two unsupported import fixtures to runtime cases with controlled missing names. Test a registered value through compiled bytecode in Rust, repeated identity, aliasing, independent engines and collection. Check that `import threading` still fails. Leave the public builder, callable host values, indexed globals per module and module attribute caches to step 4.

## 9. Delegate to another iterator and await a coroutine

Own `interpreter/delegate.rs` and `types/coroutine.rs`. Extend task 5's lowering and task 6's manager calls. Add `Special::Await`. Start from a generator that returns a tuple through two levels of `yield from`.

Compile `yield from expr` as `Delegate`, an initial send of `None`, then `Send`, the completion jump, `Yield` and a back edge. Save the index of `Send` in `delegate_pc` while delegation is active. When the delegate returns, including during forwarded `throw`, write the result to `Send.a` and take its completion jump. Clear both delegate fields on completion or escape. After forwarding close, inject `GeneratorExit` in the outer frame unless close raised another error. A yielded `None` is still a yield.

- For ordinary iterators, use `next` on a `None` send and the delegate's `send` otherwise. Consume only `StopIteration` from advancement and extract its value. Propagate errors from lookup correctly. If `throw` is missing, inject the original error into the outer generator. Forward close and `GeneratorExit` to an available `close` first. Test errors raised during each operation.
- Keep chains of Python generators and coroutines on the VM stack for send, throw and close. Guard every transition across a Rust callback. Test a chain deeper than a small configured recursion limit. Verify recovery after a rejected resume.
- Calling `async def` returns a coroutine. Calling `__await__` on it returns an iterator. Direct iteration and ordinary `yield from` on a native coroutine fail. Accept a native coroutine or a valid iterator returned by `__await__` for `await`. Reject an ordinary iterable, a returned coroutine, concurrent awaits and reuse after completion. Preserve the active exception over suspension. Convert escaped `StopIteration` at the coroutine boundary.
- Drive the coroutine manually from Python using `send`, `throw` and `close`. Compare a custom awaitable that yields twice and returns a value, a nested await, suspended async entry and exit, and a suppressed error. No scheduler is needed.

### Combined acceptance case

Add this program to the case suite. It checks whether an exception stays active while a generator suspends inside a context manager. Both a bare raise and the value returned through delegation must survive.

```python
class Manager:
    def __enter__(self):
        return self

    def __exit__(self, kind, error, trace):
        print(kind.__name__, error.args, trace is not None)
        return True

def child():
    with Manager():
        try:
            raise ValueError("first")
        except ValueError:
            yield "ready"
            raise
    return (3, 4)

def parent():
    pair = yield from child()
    match pair:
        case (x, y) if x < y:
            yield x + y

print(list(parent()))
```

Expect `ValueError ('first',) True` and then `['ready', 7]`. Repeat with a false exit result. The original error must escape and the match must never run.

## 10. Compare complete executions

Own `scripts/random_programs/control_flow.py`, `scripts/compare_random.py` and their tests. Generate bounded sequences of calls, catches, resumptions, pattern guards and exits. Log each outcome, exception type, arguments, cause, context, line and cleanup order. Catch expected failures and continue in the same program. Keep the CPython process and Kringel isolated. Compare normal output and the final error as before.

Add an explicit `control_flow` kind. Treat unsupported results for generated in-scope features as failures. Test the comparison itself with a wrong middle event, a missing finalizer and a swallowed exception. Retain seed, program number and minimized source for each mismatch. Keep nondeterministic collection timing in separate Rust tests. Run 5,000 new programs at seed 3 with forced collection, plus the existing mix. Replay failures before converting them to small regression cases.

## 11. Decide whether to proceed

Each task starts with a failing case. Run affected tests in both dispatch modes before integration. Follow [the case format](../../../tests/cases/README.md) for normal, edge and error examples. Retire only the waits and `tests/unsupported` fixtures whose behavior now works. Add cases for every excluded construct. Update that coverage table, the README and [known differences](../../differences.md). Recheck the existing `KeyError` and iterator differences.

Run the heavy checks on Linux. Keep tests bounded in time and memory. Run the measurement commands on a quiet Apple Silicon Mac only.

```sh
mise run check
mise run asan
mise run miri
cargo build --locked --release -p kringel-cli --example run_many
python3.12 scripts/compare_random.py --seed 3 --programs 5000 --kinds control_flow --always
python3.12 scripts/compare_random.py --seed 1 --programs 5000
```

```sh
mise run build-pocketpy
mise run measure -- --runs evidence/build/step-3-runs.json
python3.12 evidence/features.py target/release/kringel-run 'target/release/kringel compile {source} {output}'
```

- Check the feature names as well as the count. Require 24 or more passes. Only `import threading` may fail. Verify the same behavior on source and compiled files. Keep the runner independent of Ruff.
- Include stored programs for a catch after stack growth, nested exception contexts, suspended cleanup, delegation and malformed handler input under Miri. Run the Linux, macOS, Windows, Miri and AddressSanitizer jobs. Require working stop requests, bounded recursion and successful engine reuse.
- Keep the same runner for three consecutive passing runs within five. Limit the runner to 1,500,000 bytes. Allow `hello` one extra millisecond. Allow `fib` at most 1.05 times PocketPy's time and the other five at most 1.5 times. Peak memory must stay within 1.5 times PocketPy on each program.
- Record the commit, raw runs, feature list, line count excluding tests, compiler size, failed attempts and unresolved differences in `evidence/step-3-results.md` and its linked files. If a limit fails, fix it and remeasure before starting step 4.
- Get two independent reviews of the finished change. Resolve findings, repeat affected checks and measure the final code. Keep the Rust embedding example, host limits, full fuzz runs and ARM Linux report in the step 4 plan.
