# Decisions made while building step 1

These are choices Claude made during [step 1](2026-12-31-step-1-speed.md) without asking Niklas first. Each entry says what it costs if the choice was wrong.

## Behaviour that users see

| Decision | Why | Cost if wrong |
|---|---|---|
| Tracebacks show the script's path as given. CPython 3.12 shows the full path. | A compiled app should not carry private paths from the machine that built it. | `kringel run` differs from CPython for relative paths. |
| A script that reads a missing built-in, such as `len`, is rejected before it runs. If the script assigns that name somewhere, the read raises `NotImplementedError` instead. | An unsupported name must give a clear error, never a wrong result. | The list must shrink as built-ins arrive. |
| Exponents above 4,294,967,295 raise `ValueError`. | The result could not be computed anyway. | The exception type may differ from CPython. |
| Indentation may be at most 99 levels deep. The plan said 100. | CPython already rejects 100. | None. |
| `while True` and `while 1` compile without a test. | CPython does the same, and the loop is common. | None. |
| Comparisons ask the right-hand object too, even if both have the same type. Arithmetic does not. | CPython 3.12 does this. | None. |
| A function that needs more than 65,535 registers is rejected. | The file format cannot describe it. | None. |
| When standard output exists but cannot be written, output is lost without an error. | It is rare, and it is documented. | CPython reports an error there. |

## Engine and file format

| Decision | Why | Cost if wrong |
|---|---|---|
| Compiled files start with `KRN` and a null byte. The plan first said `KRNG`. | Python source cannot contain a null byte, so a script is never mistaken for a compiled file. | None before a release. |
| Large integers stay as decimal digits in the file. | Changing it now touches three checked files for a rare case. | Literals with a million digits load slowly until step 2. |
| Running a collection and describing an object to it are marked `unsafe`. | A mistake there causes invalid memory access, so each place must explain itself. | A few extra comments. |
| Heap object types may be implemented only in `heap.rs` and `interpreter.rs`. | This keeps `unsafe` code in few files. | `heap.rs` grows. |
| A collection looks at registers up to the highest end of all live frames. My first instruction was wrong, and the implementer showed it with Miri. | A caller can own registers above a short callee. | None. |
| `TypeId` lives in `heap.rs`. | It is needed there first. | One type to move. |
| Moving code out of the large `interpreter.rs` waits for step 2. | It would not change behaviour now. | One large file until then. |

## How the work was done

| Decision | Why | Cost if wrong |
|---|---|---|
| Work happened on a branch in this checkout, without a second one. | Nothing else used the repository, and the disk was 98% full. | None. |
| Builds used four jobs and small debug information. | The Mac was busy and short of space. | Slower builds. |
| Tests build `kringel-run` on their own. | Built together with the command line tool, it would include the parser. | A slower first test. |
| Tests that count live objects sit inside `kringel-vm`. | The method stays private. | None. |
| `kringel-runner` has a small shared library. | `kringel run` reuses its error handling. | None. |
| Some small review findings were fixed together with important ones. | Later steps build on the same files. | Larger fix commits. |
| Optimization attempts would only start after a missed limit. None was needed. | The plan allows three at most. | None. |
| Opus did the final review. | It is Niklas's default. | A stronger model might find more. |
