# Step 2: Objects Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give Kringel floats, strings, collections, closures and classes, and stay within the speed, memory and size limits on all seven benchmark programs.

**Architecture:** Two foundation tasks fix the instruction set and the engine's internal API. After that, the compiler and each group of built-in types are separate tasks that can run at the same time. Every type, built-in or not, answers operators and protocols through one table of special methods. The interpreter loop has fast paths for exact built-in types in front of it.

**Tech Stack:** Rust 1.100.1 (edition 2024), `ruff_python_parser` 0.0.23, `num-bigint` 0.5, CPython 3.12 as the reference, Miri, mise.

**Spec:** [Kringel prototype design](../specs/2026-12-31-kringel-prototype-design.md)

**Status:** waiting for the plan review by Neon.

## Scope

Step 2 accepts everything under [Python support](../specs/2026-12-31-kringel-prototype-design.md#python-support) except these:

- **Step 3:** `try`, `raise`, `with`, `match`, generators, generator expressions, `async`, and catching exceptions. Exception classes stay on the list of missing built-ins until then.
- **Step 4:** `import`, registered modules and the Rust API for calling in both directions.
- **Not in the prototype:** what the design leaves out. `globals`, `locals`, `eval`, `exec`, `compile`, `input` and `open` also stay on the list of missing built-ins.

Everything that is not supported yet still fails with a clear error before or while it runs.

## Global Constraints

- `kringel-run` is at most 1,500,000 bytes, stripped, on Apple Silicon.
- `hello` takes at most 1 ms longer than PocketPy 2.2.1. `fib` takes at most 1.05 times as long. `loop`, `containers`, `methods`, `strings` and `churn` each take at most 1.5 times as long.
- Peak memory is at most 1.5 times PocketPy's for each program.
- One build must meet every limit. The engine crate may use `opt-level=3` while other crates use `"z"`.
- PocketPy is built with `-O2 -DNDEBUG` from now on.
- No dependency may use `cc`, `cmake` or `bindgen`. Keep Ruff's `stacker` feature off. Only `kringel-compiler` depends on Ruff, pinned to `=0.0.23`.
- `unsafe` is allowed only in `value.rs`, `heap.rs` and the files under `interpreter/`. Every block has a `// SAFETY:` comment.
- Unsupported Python fails with a clear error. It never returns a wrong result.
- Output and exception type match CPython 3.12. Message wording matches CPython too, unless a task says otherwise.
- A damaged file produces a Rust error. It never causes a panic or invalid memory access.
- Built-in code never uses `unwrap`, unchecked indexing or unchecked arithmetic. The lint table in `Cargo.toml` stays as it is.
- Python code that calls Rust code that calls Python code must raise `RecursionError` before the Rust stack overflows.
- If the Rust code passes 30,000 lines without tests, stop and ask Niklas.

## Decisions

These settle questions that the design leaves to the builder.

| Decision | Why |
|---|---|
| **Special methods live in one table per type.** `len(x)` looks up `__len__` in the table of `x`'s type. The entry is a Rust function or a Python function. | Subclasses of built-in types inherit and override correctly without extra code. `list.__len__` and `super().__len__()` need these entries anyway. |
| **Instances use shapes.** A shape is an ordered list of attribute names that instances share. Each attribute instruction remembers the last shape and position it saw. | Reading an attribute becomes one comparison and one load. The order of `vars(x)` stays right. |
| **A collection waits while Rust code runs a Python callback.** Only `Vm::fold` lets it happen. | Rust code can hold values that the collector does not know about. This makes forgetting them harmless by default. |
| **Classes live as long as their engine.** | Caches can refer to them without tracking. Programs rarely create classes in a loop. |
| **Strings are UTF-8 with a stored character count.** | An ASCII string can be indexed directly. Others need a scan. Lone surrogates stay unsupported. |
| **Sets keep insertion order.** | CPython promises no order, and for strings it changes between runs. Programs that print a set of integers can show another order than CPython. |
| **`hash()` of a string is the same in every run.** CPython randomizes it. | Python programs in the prototype do not face attackers who choose keys. Reproducible runs are easier to test. |
| **`Raised` can later hold a Python exception object.** Built-in code creates errors only with `Raised::new`. | Step 3 can change the inside without touching every built-in function. |

## Review Focus

1. **A sort whose comparison is inconsistent,** such as a list with `nan` or a wrong `__lt__`. Rust's own sort may panic. Expect some order and no crash. Pinned in Task 9.
2. **A callback that changes the collection it is called for,** such as `__eq__` that clears the dictionary during a lookup. Expect CPython's error or a valid result. Pinned in Tasks 9 and 10.
3. **Structures that contain themselves,** such as `a.append(a)`. Expect `[[...]]` when printed and `RecursionError` when compared. Pinned in Task 9.
4. **Text that is not ASCII** in slices, `find`, `len` and padding. Expect positions in characters, not bytes. Pinned in Task 11.
5. **Very large requests,** such as `'a' * 10**12`, `[0] * 10**12`, `1 << 10**12` and `10 ** 10**9`. Expect `MemoryError` or `OverflowError` within a second, not an abort. Pinned in Tasks 9, 11 and 12.

## File Structure

```text
crates/kringel-bytecode/src/        instruction set 2, constants, checks
crates/kringel-compiler/src/lower/
  mod.rs          registers, jumps, the module
  statements.rs   statements, loops, assignment targets
  expressions.rs  operators, displays, subscripts, f-strings, calls
  functions.rs    parameters, closures, lambda, decorators, comprehensions
  classes.rs      class statements and super()
crates/kringel-vm/src/
  value.rs, heap.rs                 as before, plus floats, tracing and attributes
  vm.rs           Vm: the state and the API that built-in code uses
  interpreter/
    run.rs        the main loop
    load.rs       loading and linking
    call.rs       frames, argument binding, closures
  native.rs       NativeFunction, Parameters, Args
  types/mod.rs    TypeObject, TypeSpec, Special
  types/shape.rs  shapes
  types/attribute.rs   lookup, descriptors, caches
  types/class.rs       creating classes, method resolution order
  types/{none,bool,int,float,str,bytes,list,tuple,range,slice,dict,set,function,iterators}.rs
  protocol.rs     len, iter, next, equal, hash, repr, contains and so on for any value
  table.rs        the ordered hash table behind dict and set
  format.rs       format specifications and number formatting, without Vm
  builtins.rs     the built-in functions
tests/cases/*.py                    many small programs per file, see Task 2
```

## Order of work

Tasks in one row can run at the same time, each in its own checkout. A row starts when the row above is merged.

| Row | Tasks |
|---|---|
| 1 | 1 (instruction set), 3 (formatting), 4 (hash table), 5 (measurements) |
| 2 | 2 (engine API), 6 (compiler: statements and expressions), 7 (compiler: scopes and classes) |
| 3 | 8 (calls), 9 (sequences), 10 (dictionaries and sets), 11 (text), 12 (numbers and bytes), 13 (classes) |
| 4 | 14 (built-in functions) |
| 5 | 15 (comparison with CPython), 16 (measurement and decision) |

---

### Task 1: Instruction set 2

**Files:**
- Modify: `crates/kringel-bytecode/src/{lib,encode,decode,verify}.rs` and its tests
- Move: `crates/kringel-compiler/src/lower.rs` to `lower/{mod,statements,expressions,functions}.rs`, without changing behaviour
- Modify: `crates/kringel-vm/src/interpreter.rs`, only so that it still builds

**Interfaces:**
- Produces: format version 2. Every later task uses these instructions, so this task adds all of them. The engine answers the new ones with `NotImplementedError` until their task arrives.

```rust
pub struct Program {
    pub file_name: String,
    pub globals: Vec<String>,
    pub names: Vec<String>,          // attribute and class body names
    pub constants: Vec<Constant>,
    pub functions: Vec<Function>,
}
pub enum Constant {
    None, False, True, Ellipsis,
    Str(String), Bytes(Vec<u8>),
    Int(String),                     // hexadecimal digits with an optional '-'
    Float(u64),                      // the bits of an f64
    Tuple(Vec<u32>),                 // indexes of earlier constants
}
pub struct Function {
    pub name: String,
    pub qualified_name: String,
    pub positional_only: u16,
    pub positional: u16,             // includes the positional-only ones
    pub keyword_only: u16,
    pub has_rest: bool,              // *args
    pub has_keywords: bool,          // **kwargs
    pub registers: u16,
    pub locals: Vec<String>,         // positional, keyword-only, *args, **kwargs, then the others
    pub first_free: u16,             // the closure's cells are copied to registers from here on
    pub free: Vec<String>,
    pub sites: Vec<u32>,             // one name index per attribute instruction
    pub instructions: Vec<Instruction>,
    pub lines: Vec<LineEntry>,
}
```

Instructions that stay: all of version 1. New ones, where `r` means register and `n` is `names[...]`:

| Op | Meaning |
|---|---|
| `LoadSpecial a, value` | also 3 for `Ellipsis` and 4 for `NotImplemented` |
| `DeleteGlobal value`, `DeleteLocal a` | raise if it is unset, then unset it |
| `MakeCell a` | `r[a] =` a new cell with the old `r[a]`, which may be unset |
| `LoadCell a, b`, `StoreCell a, b`, `DeleteCell a` | read, write and unset the variable in a cell |
| `TrueDiv MatMul LShift RShift And Or Xor a, b, c` | binary operators |
| `InPlaceAdd` and so on for all 13 binary operators | `r[a] = r[b] op= r[c]` |
| `Is IsNot In NotIn a, b, c` | comparisons |
| `Pos Invert a, b` | unary operators |
| `GetIter a, b` | `r[a] = iter(r[b])` |
| `ForIter a, b` | `r[a] = next(r[b])` and skip the next instruction. At the end of the iterator, do not skip. The next instruction must be a `Jump`. |
| `Unpack a, b, c` | `r[a] .. r[a+c-1] = r[b]` |
| `UnpackRest a, b, c` | the same with a starred target: `c` holds the count before it in the high byte and after it in the low byte |
| `BuildList BuildTuple BuildSet a, b, c` | from `c` registers starting at `r[b]` |
| `BuildDict a, b, c` | from `c` pairs starting at `r[b]` |
| `ListAppend SetAdd a, b`, `DictSet a, b, c` | for comprehensions |
| `ListExtend SetUpdate DictUpdate a, b` | for `*x` and `**x` in displays |
| `KeywordsUpdate a, b` | for `**x` in calls. A repeated name is an error. |
| `ListToTuple a, b` | |
| `FormatValue a, b, c` | `r[a] = format(r[b], r[b+1])`. `r[b+1]` may be unset. `c` is 0, or 1 to 3 for `!s`, `!r`, `!a`. |
| `BuildString a, b, c` | joins `c` strings |
| `BuildSlice a, b` | `slice(r[b], r[b+1], r[b+2])` |
| `GetItem a, b, c`, `SetItem a, b, c`, `DeleteItem a, b` | `r[a] = r[b][r[c]]`, `r[a][r[b]] = r[c]`, `del r[a][r[b]]` |
| `GetAttr a, b, site`, `SetAttr a, b, site`, `DeleteAttr a, site` | `r[a] = r[b].n`, `r[a].n = r[b]`, `del r[a].n` |
| `LoadMethod a, b, site` | `r[a]`, `r[a+1]` = the function and `r[b]`, or the attribute and unset |
| `CallMethod a, b, c` | calls what `LoadMethod` stored at `b`, with `c` arguments from `r[b+2]` on |
| `CallKeywords a, b, c` | like `Call`, but the last arguments have names. The next instruction is `KeywordNames value`, a constant tuple of strings that is not longer than `c`. |
| `CallSpread a, b` | calls `r[b]` with the tuple `r[b+1]` and the dictionary `r[b+2]`, which may be unset |
| `SetDefaults SetKeywordDefaults SetAnnotations a, b` | adds a tuple or dictionary to the function `r[a]` |
| `SetClosure a, b, c` | gives the function `r[a]` the `c` cells from `r[b]` on |
| `MakeClass a, b` | `r[b]` is the body function, then name, tuple of bases, and a dictionary of keywords or unset |
| `LoadNamespace a, value`, `StoreNamespace a, value`, `DeleteNamespace value` | names in a class body. The dictionary is `r[0]`. `LoadNamespace` leaves `r[a]` unset if the name is missing. |
| `JumpIfSet a, value` | jumps unless `r[a]` is unset |
| `RaiseAssertion a` | `r[a]` is the message or unset |

- [ ] **Step 1: Write failing tests** for the round trip of every constant and function field, one per new rule of the verifier, and `version_1_files_are_rejected`.

  New rules: a `Tuple` refers only to earlier constants. `positional_only <= positional`. The parameters fit into `locals`. `first_free + free.len() <= registers`. Sites and names are in range. Every register range above fits. A `Jump` follows `ForIter`, and `KeywordNames` follows `CallKeywords` and nothing else. No jump lands on `KeywordNames`. `LoadNamespace` and its siblings appear only in functions with exactly one parameter.
- [ ] **Step 2: Run** `cargo test -p kringel-bytecode`. Expected: compile errors.
- [ ] **Step 3: Implement.** Keep the `ops!` list as the only place that defines numbers. The random damage test covers a program that uses every instruction.
- [ ] **Step 4: Split `lower.rs`.** The compiler's output for version 1 programs stays the same except for hexadecimal integers.
- [ ] **Step 5: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 6: Commit** `feat(bytecode)!: add the instructions for objects`, and the split as `refactor(compiler): split lowering into files`.

### Task 2: The engine API for built-in code

**Files:**
- Create: `vm.rs`, `native.rs`, `protocol.rs`, `types/mod.rs`, `types/shape.rs`, `interpreter/{run,load,call}.rs`, and one file per built-in type with an empty method list
- Modify: `value.rs`, `heap.rs`, `error.rs`, `builtins.rs`
- Create: `crates/kringel-cli/tests/cases.rs`, `scripts/run_cases.py`, `tests/cases/basics.py`

**Interfaces:**
- Consumes: Task 1.
- Produces: the API below. Tasks 8 to 14 use only this, so its names and rules must be final.

```rust
// native.rs
pub type NativeCode = fn(&mut Vm, Args) -> Result<Value, Raised>;
pub struct NativeSpec { pub name: &'static str, pub parameters: Parameters, pub code: NativeCode }
pub struct Parameters {
    pub positional: &'static [&'static str],
    pub positional_only: u8,
    pub required: u8,
    pub rest: bool,                               // accepts more positional arguments
    pub keyword_only: &'static [&'static str],
    pub extra_keywords: bool,
}
#[derive(Clone, Copy)] pub struct Args { /* a range of registers */ }
impl Args {
    pub fn get(self, vm: &Vm, index: usize) -> Option<Value>;   // positional, then keyword-only; None if missing
    pub fn rest_len(self) -> usize;
    pub fn rest(self, vm: &Vm, index: usize) -> Option<Value>;
    pub fn extra_keywords(self, vm: &Vm) -> Option<Value>;      // a dict
}

// vm.rs
impl Vm {
    pub heap: Heap,
    pub fn call(&mut self, callee: Value, arguments: &[Value]) -> Result<Value, Raised>;
    pub fn call_special(&mut self, value: Value, method: Special, arguments: &[Value]) -> Result<Option<Value>, Raised>;
    pub fn fold(&mut self, iterable: Value, state: Value,
                step: fn(&mut Vm, Value, Value) -> Result<ControlFlow<Value, Value>, Raised>) -> Result<Value, Raised>;
    pub fn check_stack(&self) -> Result<(), Raised>;            // RecursionError if the Rust stack is nearly used up
    pub fn reserve(&self, bytes: usize) -> Result<(), Raised>;  // MemoryError above the limit for one object
    pub fn intern(&mut self, name: &str) -> Symbol;
    pub fn type_name(&self, value: Value) -> &str;
    pub fn is_instance(&self, value: Value, of: TypeId) -> bool;
}

// protocol.rs, all as methods of Vm
fn truth(value) -> Result<bool>;           fn len(value) -> Result<usize>;
fn iter(value) -> Result<Value>;           fn next(iterator) -> Result<Option<Value>>;
fn equal(a, b) -> Result<bool>;            fn less(a, b) -> Result<bool>;
fn hash(value) -> Result<u64>;             fn contains(container, item) -> Result<bool>;
fn repr(value) -> Result<String>;          fn str(value) -> Result<String>;
fn get_item(object, key);  fn set_item(object, key, value);  fn delete_item(object, key);
fn get_attr(object, name: Symbol);  fn set_attr(object, name, value);  fn delete_attr(object, name);
fn binary(op, left, right);  fn unary(op, value);  fn format(value, spec: &str) -> Result<String>;
fn index(value) -> Result<i64>;            // __index__; OverflowError if it does not fit

// types/mod.rs
pub enum Special { Len, Iter, Next, Eq, ... }                  // one per special method in the design
pub struct TypeSpec { pub id: TypeId, pub name: &'static str, pub base: TypeId,
                      pub methods: &'static [NativeSpec], pub static_methods: &'static [NativeSpec],
                      pub class_methods: &'static [NativeSpec], pub getters: &'static [NativeSpec],
                      pub new: Option<NativeSpec>, pub can_be_base: bool }
pub struct TypeObject { name, bases, mro, attributes, specials: [Value; Special::COUNT], root_shape, ... }

// heap.rs
heap_type! { pub struct List: LIST { pub items: Vec<Value> } }   // writes the struct and its unsafe impl
fn get<T>(&self, value) -> Option<&T>;     fn get_mut<T>(&mut self, value) -> Option<&mut T>;
fn grew(&mut self, bytes: usize);          // built-in code reports growth after changing a collection
fn attributes(&self, value) -> Option<&Attributes>;   fn attributes_mut(&mut self, value) -> Option<&mut Attributes>;
```

**Rules:**
- **Floats** use the range that `value.rs` reserves. All NaNs become one bit pattern first, so no float looks like another kind of value.
- **`heap_type!`** traces every field through a safe trait `Trace`, which exists for `Value`, `Vec`, `Option`, `Box<[T]>`, tuples and plain data. This removes the reason for `unsafe` in type files.
- **Instances of subclasses of built-in types** hold the same Rust data at the same place as the built-in type, followed by `Attributes`. So `heap.get::<List>` works for both.
- **Types** are heap objects. `TypeId` is an index into a table of them, and the table is a root.
- **Arguments** stay in registers. `Args` holds positions, so it stays valid when the stack moves. Without keywords and with a fitting count, binding copies nothing.
- **Collections** happen only in the main loop. `Vm::call` starts a nested main loop in which no collection happens. `Vm::fold` starts one in which it may happen, unless an outer `Vm::call` forbids it. After `fold`, use only its result and your arguments. `step` is a plain function pointer, so it cannot capture other values.
- **The Rust stack** has a budget: `EngineBuilder::native_stack(bytes)`, 1 MB by default and 6 MB in `kringel-run`. Every nested main loop and every built-in function that calls itself checks it by comparing addresses.
- **A call from the main loop to a Python special method,** such as `__add__`, may use a nested main loop. `__init__` must not: its frame returns the instance instead of its own result.
- **`reserve`** allows at most 2^40 bytes, and reports a failed allocation as `MemoryError`. Use `try_reserve` for sizes that the program chooses.

**Case files:** each file in `tests/cases/` holds many programs, separated by lines with `# ---`. `cases.rs` compiles and runs each one in its own engine, and `run_cases.py` runs all of them in one CPython process. Both record the output and, for an error, `Type: message`. Every case runs a second time with `collect_always`. A case that starts with `# type only` compares just the exception type. This replaces one file per error, because `try` does not exist yet.

- [ ] **Step 1: Write failing tests** for the heap: `get_mut`, `Trace` for each container, a list subclass instance found by `get::<List>` and traced with its attributes, growth that requests a collection, and floats including `-0.0`, infinities and NaNs with every sign and payload.
- [ ] **Step 2: Write failing tests** for the API, with built-in functions and types that exist only in the tests: each kind of parameter and each wrong call, `call` during which no collection happens although one is requested, `fold` during which it does, a built-in function that calls itself through Python until `RecursionError` on a 2 MB thread, and arguments that stay readable after the stack has moved.
- [ ] **Step 3: Implement.** Move the integer and string code of step 1 into the new structure. Keep `fib` and `loop` within 3% of the instruction counts in `evidence/step-1-results.md`.
- [ ] **Step 4: Add the case runner** and move the error programs of `tests/python` into `tests/cases/basics.py`.
- [ ] **Step 5: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 6: Commit** in at least four parts: heap, types, native functions, case runner.

### Task 3: Number formatting

**Files:** Create `crates/kringel-vm/src/format.rs` with unit tests.

**Interfaces:**
- Produces, without any use of `Vm`:

```rust
pub struct FormatSpec { /* fill, align, sign, z, alternate, zero, width, grouping, precision, kind */ }
impl FormatSpec { pub fn parse(text: &str) -> Result<Self, Raised>; }
pub fn format_int(value: &BigInt, spec: &FormatSpec, type_name: &str) -> Result<String, Raised>;
pub fn format_float(value: f64, spec: &FormatSpec, type_name: &str) -> Result<String, Raised>;
pub fn format_str(value: &str, spec: &FormatSpec, type_name: &str) -> Result<String, Raised>;
pub fn float_repr(value: f64) -> String;
pub fn parse_float(text: &str) -> Option<f64>;    // Python's rules: underscores, inf, nan, surrounding spaces
pub enum PercentPart<'a> { Text(&'a str), Value { key: Option<&'a str>, flags: PercentFlags, kind: char } }
pub fn parse_percent(format: &str) -> Result<Vec<PercentPart<'_>>, Raised>;
```

- [ ] **Step 1: Write failing tests** that compare with one CPython process, as `random_arithmetic_matches_cpython` does: all combinations of 12 alignments and signs, 6 widths, 5 precisions and the kinds `b c d e E f F g G n o s x X %` for 20 numbers, plus 3,000 random floats for `repr`, `.3f`, `e` and `g`. Include the invalid specifications, such as `format(1, ',s')`.
- [ ] **Step 2: Implement.** Rust's `{:e}` gives the shortest digits for `repr`, and `{:.*}` rounds correctly.
- [ ] **Step 3: Run** `mise run check`. Expected: pass, and the new tests take under five seconds.
- [ ] **Step 4: Commit** `feat(vm): format numbers like Python`.

### Task 4: Ordered hash table

**Files:** Create `crates/kringel-vm/src/table.rs` with unit tests.

**Interfaces:**
- Produces:

```rust
/// Keeps insertion order. Compares nothing itself, because equality can run Python code.
pub struct Table<V> { ... }
impl<V: Copy> Table<V> {
    pub fn len(&self) -> usize;
    pub fn candidate(&self, hash: u64, search: &mut Search) -> Option<(usize, Value)>;  // next entry with this hash
    pub fn insert_new(&mut self, hash: u64, key: Value, value: V);   // the caller knows that the key is new
    pub fn entry(&self, index: usize) -> Option<(Value, V)>;         // None for a removed entry
    pub fn set(&mut self, index: usize, value: V);
    pub fn remove(&mut self, index: usize) -> Option<(Value, V)>;
    pub fn next_index(&self, from: usize) -> Option<usize>;          // for iteration
    pub fn version(&self) -> u32;                                    // changes when an entry is added or removed
    pub fn clear(&mut self);  pub fn owned_bytes(&self) -> usize;
}
```

- [ ] **Step 1: Write failing tests:** order after inserts and removals, 100,000 inserts and lookups, all keys with one hash, a removal during iteration, reuse of space after many removals, and 20,000 random operations compared with a simple `Vec` model.
- [ ] **Step 2: Implement** open addressing over `Vec<u32>` positions into a `Vec` of entries. Small tables with up to 8 entries need no position array.
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** `feat(vm): add an ordered hash table`.

### Task 5: Measurements and CI

**Files:**
- Modify: `evidence/build_pocketpy.sh`, `evidence/step1.py` (rename to `evidence/measure.py`), `evidence/test_step1.py`, `mise.toml`
- Create: `.dagger/`, `dagger.json`, `.github/workflows/ci.yml`

- [ ] **Step 1: Build PocketPy with `-DNDEBUG`.** Record its new size and SHA-256.
- [ ] **Step 2: Extend the script** to all seven programs, the memory limit and the size limit of 1,500,000 bytes. `mise run measure` replaces `mise run step1`. It keeps the rule of three passing runs in a row within five. A new option, `--instructions`, prints the number of instructions from `/usr/bin/time -l` for each program without waiting for a quiet machine.
- [ ] **Step 3: Run the format, lint and test checks on GitHub** for Linux through Dagger with the Dang SDK, and natively on macOS. Miri runs in a second job.
- [ ] **Step 4: Run** `mise run check` and the Dagger pipeline locally. Expected: pass.
- [ ] **Step 5: Commit** `feat(evidence): measure all seven programs` and `ci: run the checks on GitHub`.

### Task 6: Compiler, statements and expressions

**Files:** `lower/{statements,expressions}.rs`, tests in `crates/kringel-compiler/tests/`

**Interfaces:**
- Consumes: Task 1's instructions.
- Produces: bytecode for `for` with `else`, `del`, `assert`, annotated assignment, all assignment targets including nested unpacking and stars, several targets, all augmented assignments on names, attributes and items, chained comparisons, `is`, `in`, every operator, displays with `*` and `**`, subscripts and slices, attributes, f-strings with nested specifications and `=`, `:=`, bytes, floats, `...`, and calls with every kind of argument.

**Rules:**
- Evaluation order follows CPython. `f(x)[g()] += h()` calls `f`, `g` and `h` once each, in this order.
- A call on an attribute without keywords or stars uses `LoadMethod` and `CallMethod`.
- Constant tuples and negative numbers become constants. Do not fold anything else.
- An annotation on a simple name in a module or class body is evaluated and stored in `__annotations__`. In a function it is not evaluated.

- [ ] **Step 1: Write failing tests** that check the instructions of one short program per form, and the line number and message of each `SyntaxError` that CPython raises for a wrong target.
- [ ] **Step 2: Implement.** Remove the matching files from `tests/unsupported`.
- [ ] **Step 3: Run** `mise run check`. Expected: pass.
- [ ] **Step 4: Commit** in at least three parts.

### Task 7: Compiler, scopes and classes

**Files:** `scope.rs`, `lower/{functions,classes}.rs`, tests

**Interfaces:**
- Consumes: Task 1's instructions.
- Produces: bytecode for nested functions, closures, `nonlocal`, `lambda`, defaults, all parameter kinds, annotations, decorators, class statements, `super()` and list, set and dictionary comprehensions.

**Rules:**
- A symbol table for the whole file is built before lowering. It says for each name in each scope: local, cell, free, global or class name.
- Comprehensions run inside the surrounding function, as in CPython 3.12. Their variables get their own registers, and a `lambda` in one can capture them.
- A name in a class body compiles to `LoadNamespace`, `JumpIfSet` and then the surrounding variable or global.
- `super()` without arguments passes the `__class__` cell and the first parameter, unless the file assigns `super` somewhere. A class body returns its `__class__` cell, or `None`.
- Private names such as `__x` in a class are mangled.
- Decorators and defaults are evaluated in CPython's order.

- [ ] **Step 1: Write failing tests** for the symbol table (20 small programs, including a class inside a function that reads a captured name, and a comprehension in a class body), for the instructions, and for each `SyntaxError` about `nonlocal`, `global` and parameters.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** `mise run check`. Expected: pass.
- [ ] **Step 4: Commit** in at least three parts.

### Task 8: Calls and closures

**Files:** `interpreter/call.rs`, `types/function.rs`, `tests/cases/calls.py`

**Interfaces:**
- Consumes: Tasks 1, 2 and 7.
- Produces: cells, `CallKeywords`, `CallSpread`, `CallMethod`, argument binding for Python functions, bound methods, and the attributes of functions (`__name__`, `__qualname__`, `__doc__`, `__defaults__`, `__kwdefaults__`, `__annotations__`, `__dict__`, `__wrapped__` through ordinary assignment).

- [ ] **Step 1: Write failing cases:** each kind of parameter, each error message of a wrong call (missing, too many, unexpected, repeated, positional-only by keyword), closures that share a variable, a counter with `nonlocal`, an unset free variable, defaults that are shared between calls, `f(*a, **b)` with any iterable and any mapping, and a decorator with arguments.
- [ ] **Step 2: Implement.** A call that fits exactly keeps the path of step 1.
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass, and `fib` needs at most 3% more instructions than before.
- [ ] **Step 4: Commit** `feat(vm): bind every kind of argument`.

### Task 9: Lists, tuples, ranges and iteration

**Files:** `types/{list,tuple,range,slice,iterators}.rs`, `tests/cases/{lists,tuples,ranges}.py`

**Interfaces:**
- Consumes: Task 2.
- Produces: all public methods of `list`, `tuple`, `range` and `slice`, the instructions `BuildList`, `BuildTuple`, `ListAppend`, `ListExtend`, `ListToTuple`, `BuildSlice`, `GetIter`, `ForIter`, `Unpack`, `UnpackRest`, and `Vm::sort(&mut self, items: Vec<Value>, key: Option<Value>, reverse: bool) -> Result<Vec<Value>, Raised>` for `sorted`.

**Rules:**
- `ForIter` and `GetItem` with exact lists, tuples and ranges do not leave the main loop.
- `sort` uses Rust's sort only for lists of small integers or of strings. Everything else uses a stable merge sort in this file that accepts any answers. The list is empty while it is sorted, and changing it raises `ValueError: list modified during sort`.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of every method and operator, and for Review Focus 1, 2, 3 and 5.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 10: Dictionaries and sets

**Files:** `types/{dict,set}.rs`, `tests/cases/{dicts,sets}.py`

**Interfaces:**
- Consumes: Tasks 2 and 4.
- Produces: all public methods of `dict`, `set` and `frozenset`, the three dictionary views with their set operators, `__missing__` for subclasses, the matching instructions, and hashing: `hash` for every built-in type equals CPython's for numbers, and equal values have equal hashes across `int`, `float` and `bool`.

**Rules:**
- A lookup asks `Table::candidate`, then compares. Identity and equal strings or small integers need no call. After a comparison that ran Python code, it checks `version` and starts again if the table changed.
- `GetItem`, `SetItem` and `In` with an exact `dict` and a string or small integer key do not leave the engine's Rust code.
- Changing the size during iteration raises `RuntimeError: dictionary changed size during iteration`, and the same for sets.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of every method and operator, for keys with their own `__eq__` and `__hash__`, and for Review Focus 2. Print sets through `sorted`.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 11: Text

**Files:** `types/str.rs`, `tests/cases/{strings,formatting}.py`

**Interfaces:**
- Consumes: Tasks 2 and 3.
- Produces: `heap_type! { pub struct Str: STR { text: Box<str>, characters: usize, hash: Cell<u64> } }`, all string methods from the design, `str.format`, `%`, the instructions `FormatValue` and `BuildString`, and `repr` and `ascii` of strings with Python's rules for escapes.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of every method, each with ASCII and other text, for `str.format` with positions, names, attributes, indexes and nested specifications, for `%` with tuples and dictionaries, and for Review Focus 4 and 5.
- [ ] **Step 2: Implement.** Case changes and the `is...` tests may use Rust's Unicode tables. Write down each character class where Rust and CPython 3.12 differ, and test it.
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 12: Numbers and bytes

**Files:** `types/{int,float,bool,bytes}.rs`, `tests/cases/{numbers,bytes}.py`

**Interfaces:**
- Consumes: Tasks 2 and 3.
- Produces: float arithmetic and comparison with exact results against large integers, all integer operators, `int()` and `float()` with every kind of argument, the methods from the design, and `bytes` with its methods and operators.

**Rules:**
- The main loop handles two floats, and a float with a small integer, for `+ - * /` and comparisons.
- `**`, `<<` and `*` check the size of the result first. Above 2^33 bits they raise `MemoryError` without computing. Powers of large integers check for a stop request between steps.

- [ ] **Step 1: Write failing cases,** extend `random_arithmetic_matches_cpython` to floats and all operators, and add Review Focus 5.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 13: Classes

**Files:** `types/{shape,attribute,class}.rs`, `tests/cases/{classes,descriptors,metaclasses}.py`

**Interfaces:**
- Consumes: Tasks 2 and 7.
- Produces: `MakeClass`, `GetAttr`, `SetAttr`, `DeleteAttr`, `LoadMethod`, creating instances, `object` and `type` with their methods, `property`, `classmethod`, `staticmethod`, `super`, `__slots__`, `__init_subclass__`, `__set_name__`, `__getattr__`, `__getattribute__`, `__setattr__`, `__call__`, metaclasses, three-argument `type()`, and subclasses of `int`, `float`, `str`, `bytes`, `list`, `tuple`, `dict`, `set` and `frozenset`.

**Rules:**
- A cache entry belongs to one instruction and holds the shape, the class epoch and the result: a position in the instance, a function from the class, or a change from one shape to the next.
- The class epoch is one number for the engine. It changes when a class attribute is added or removed, or when the old or the new value is a function or has `__get__`, `__set__` or `__delete__`. So `Counter.total += 1` keeps all caches.
- Changing `__bases__` or `__class__` raises `NotImplementedError`.
- An instance with more than 128 attributes, or one that has deleted an attribute, stores its attributes in a table of its own.
- `x.__dict__` returns a copy that rejects changes with a clear error. `vars(x)` does the same.

- [ ] **Step 1: Write failing cases:** the ten class programs in `evidence/features.py`, the method resolution order of a diamond and of an impossible hierarchy, each descriptor kind against an instance attribute, operators with reflected and in-place methods, `NotImplemented`, a class attribute that changes after an instruction has cached it, and a method that is replaced on the class and on the instance.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** in at least three parts.

### Task 14: Built-in functions

**Files:** `builtins.rs`, `types/iterators.rs`, `crates/kringel-bytecode/src/built_ins.rs`, `tests/cases/builtins.py`

**Interfaces:**
- Consumes: Tasks 8 to 13.
- Produces: `abs all any ascii bin bool bytes callable chr classmethod delattr dict dir divmod enumerate filter float format frozenset getattr hasattr hash hex id int isinstance issubclass iter len list map max min next object oct ord pow print property range repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip`, and `print` with `sep`, `end` and `flush`. Each name leaves the list of missing built-ins.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of each function.
- [ ] **Step 2: Implement.** Functions that consume an iterable use `Vm::fold`.
- [ ] **Step 3: Run** `mise run check`, `mise run miri` and the programs in `evidence/benchmarks`. Expected: pass, with CPython's output.
- [ ] **Step 4: Commit** in at least two parts.

### Task 15: Comparison with CPython

**Files:** `scripts/compare_random.py`, `tests/cases/`, `README.md`

- [ ] **Step 1: Extend the random programs** with floats, strings, collections, comprehensions, closures and small classes. Run 5,000 programs with four processes and three seeds.
- [ ] **Step 2: Check the design's list.** For each item under "Python support" that belongs to step 2, name the case that covers its normal, edge and error use, in `tests/cases/README.md`. Add the missing ones.
- [ ] **Step 3: Fix every difference,** or record it in the README with its reason.
- [ ] **Step 4: Run** `python3.12 evidence/features.py`. Expected: every feature passes that needs no exceptions, generators or imports.
- [ ] **Step 5: Commit.**

### Task 16: Measurement and decision

- [ ] **Step 1: Run** `mise run measure --instructions` and look for a program above its limit.
- [ ] **Step 2: Optimize with Neon.** Each attempt has a written reason, one measurement and a record in `evidence/step-2-results.md`, including failures. Stop when every limit is met with 20% to spare, or after six attempts.
- [ ] **Step 3: Run** `mise run measure`. The same build must pass three runs in a row.
- [ ] **Step 4: Write `evidence/step-2-results.md`** with the runs, the limits, the size of each crate, lines of code and what the result does not show.
- [ ] **Step 5: Neon reviews the finished step.** Fix what it finds, measure again if the runner changed, and commit.

## After this plan

If step 2 passes, step 3 gets its own plan and starts with the two points under [What step 3 must do first](2026-12-31-step-1-speed.md#what-step-3-must-do-first).
