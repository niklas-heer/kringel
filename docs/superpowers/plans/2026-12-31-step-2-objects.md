# Step 2: Objects Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give Kringel floats, strings, collections, closures and classes, and stay within the speed, memory and size limits on all seven benchmark programs.

**Architecture:** Four foundation tasks fix the instruction set, the memory layout, the engine's internal API and the meaning of every instruction. The compiler grows next to them. After that, each group of built-in types is a separate task, and these run at the same time. Every type answers operators and protocols through one table of special methods. Exact built-in types have faster paths in front of it.

**Tech Stack:** Rust 1.100.1 (edition 2024), `ruff_python_parser` 0.0.23, `num-bigint` 0.5, CPython 3.12 as the reference, Miri, mise.

**Spec:** [Kringel prototype design](../specs/2026-12-31-kringel-prototype-design.md)

**Status:** revised after a review by two Neon reviewers, who scored the first version 6/10 and 5/10, and the second one 8.5/10 and 7/10. Their findings are part of the tasks below.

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
- `unsafe` is allowed only in `value.rs`, the files under `heap/` and the files under `interpreter/`. Every block has a `// SAFETY:` comment.
- Unsupported Python fails with a clear error. It never returns a wrong result.
- Output and exception type match CPython 3.12. Message wording matches CPython too, unless a task says otherwise.
- A damaged file produces a Rust error. It never causes a panic or invalid memory access.
- Built-in code never uses `unwrap`, unchecked indexing or unchecked arithmetic. The lint table in `Cargo.toml` stays as it is. `table.rs` may use unchecked arithmetic and `as`, because `MAX_BYTES` bounds all its counts to 32 bits.
- Python code that calls Rust code that calls Python code must raise `RecursionError` before the Rust stack overflows.
- After row 6, `kringel-run` should be at most 1,150,000 bytes, so that steps 3 and 4 still fit. If it is larger, build the engine with `opt-level="s"` or move rarely used code to a crate that is built for size.
- If the Rust code passes 30,000 lines without tests, stop and ask Niklas.

## Decisions

These settle questions that the design leaves to the builder.

| Decision | Why |
|---|---|
| **Special methods live in one table per type.** `len(x)` looks up `__len__` in the table of `x`'s type. The entry is a Rust function, a Python function or `None`. | Subclasses of built-in types inherit and override correctly without extra code. `super().__len__()` needs these entries anyway. |
| **Objects have a 16-byte header, and a string is one allocation.** | With the 24-byte header of step 1 and separate text, the data of the `strings` benchmark alone needed 25.05 MB. The limit for the whole program is 25.24 MB. The new layout needs 17.96 MB. |
| **Instances use shapes, with room for four attributes inside the object.** A shape is an ordered list of attribute names that instances share. Each attribute instruction remembers the last shape and position. | Reading an attribute becomes one comparison and one load. The order of `vars(x)` stays right. Most instances need one allocation. |
| **No collection happens while Rust code may hold values that the collector does not know.** The main loop and `Vm::fold` are the places where one can happen. | Forgetting a value is then harmless. Special methods that the main loop calls itself still collect, so a long `__call__` does not fill the memory. |
| **Classes live as long as their engine.** | Caches can refer to them without tracking. Programs rarely create classes in a loop. |
| **Strings are UTF-8 with a stored character count.** | An ASCII string can be indexed directly. Others need a scan. Lone surrogates stay unsupported. |
| **Sets keep insertion order.** | CPython promises no order, and for strings it changes between runs. Programs that print a set of integers can show another order than CPython. |
| **`[a] < [b]` gives a boolean.** | If `__lt__` of an item returns another object, CPython returns that object. Kringel returns its truth value, because comparisons of built-in types stay in registers. |
| **`hash()` of a string is the same in every run.** CPython randomizes it. | Programs in the prototype do not face attackers who choose keys. Reproducible runs are easier to test. |
| **All NaNs are the same value.** With `a = float('nan'); b = float('nan')`, `a is b` and `[a] == [b]` are true. CPython says false. | Floats live directly in the value, so two NaNs cannot be told apart. `a == a` stays false. |
| **One object is at most 4 GiB.** Larger requests raise `MemoryError`. | Text lengths then fit into 32 bits, and a typing mistake cannot freeze the machine. |

## Review Focus

1. **A sort whose comparison is inconsistent,** such as a list with `nan` or a wrong `__lt__`. Rust's own sort may panic. Expect some order and no crash. Pinned in Task 11.
2. **A callback that changes the collection it is called for,** such as `__eq__` that clears the dictionary during a lookup. Expect CPython's error or its result. Pinned in Tasks 11 and 12.
3. **Structures that contain themselves,** such as `a.append(a)`, also across types. Expect `[[...]]` when printed and `RecursionError` when compared. Pinned in Tasks 11 and 12.
4. **Text that is not ASCII** in slices, `find`, `len` and padding. Expect positions in characters, not bytes. Pinned in Task 13.
5. **Very large requests,** such as `'a' * 10**12`, `[0] * 10**12`, `1 << 10**12`, `10 ** 10**9` and `format(1, '1000000000000d')`. Expect `MemoryError` or `OverflowError` within a second, not an abort. Pinned in Tasks 3, 11, 13 and 14.

## File Structure

```text
crates/kringel-bytecode/src/        instruction set 2, constants, checks
crates/kringel-compiler/src/
  scope.rs        the symbol table of a file
  lower/
    mod.rs          registers, jumps, tables, reading and writing names
    statements.rs   statements, loops, assignment targets
    expressions.rs  operators, displays, subscripts, f-strings, calls
    functions.rs    parameters, closures, lambda, decorators, comprehensions
    classes.rs      class statements
crates/kringel-vm/src/
  value.rs          as before, plus floats
  heap/
    mod.rs          Heap, the header, the collector
    objects.rs      every heap type of this step
    text.rs         strings in one allocation
  error.rs          Raised, all exception kinds, short helpers for common errors
  vm.rs             Vm: the state and the API that built-in code uses
  native.rs         NativeFunction, Parameters, Args
  protocol.rs       len, iter, next, equal, hash, repr, contains and so on for any value
  interpreter/
    run.rs          the main loop
    load.rs         loading and linking
    call.rs         frames, argument binding, closures
  types/mod.rs      TypeObject, TypeSpec, Special
  types/shape.rs    shapes
  types/attribute.rs     lookup, descriptors, caches
  types/class.rs         creating classes, method resolution order
  types/{none,bool,int,float,str,bytes,list,tuple,range,slice,dict,set,function,iterators}.rs
  table.rs          the ordered hash table behind dict and set
  format.rs         format specifications and number formatting, without Vm
  builtins.rs       the built-in functions
tests/cases/*.py                    many small programs per file, see Task 9
```

## Order of work

Tasks in one row can run at the same time, each in its own checkout. A row starts when the row above is merged.

| Row | Tasks |
|---|---|
| 1 | 1 (instruction set), 3 (number formatting), 4 (hash table), 5 (measurements and CI) |
| 2 | 2 (memory layout), 6 (compiler: names) |
| 3 | 9 (types and built-in code), 7 (compiler: statements and expressions), then 8 (compiler: functions and classes) |
| 4 | 10 (instructions, calls and plain classes) |
| 5 | 11 (sequences), 12 (dictionaries and sets), 13 (text), 14 (numbers and bytes), 15 (full classes) |
| 6 | 16 (built-in functions) |
| 7 | 17 (comparison with CPython), 18 (measurement and decision) |

Before row 1 starts, one small commit adds all exception kinds to `error.rs` and empty `format.rs` and `table.rs`, so that tasks of row 1 do not edit the same files.

From row 4 on, a task runs `mise run check` and `mise run miri` before its last commit. Cases compare with CPython, so expected results never come from memory.

---

### Task 1: Instruction set 2

**Files:**
- Modify: `crates/kringel-bytecode/src/{lib,encode,decode,verify}.rs` and its tests
- Move: `crates/kringel-compiler/src/lower.rs` to `lower/{mod,statements,expressions,functions}.rs`, without changing behaviour
- Modify: `crates/kringel-vm/src/{interpreter,int}.rs`, only for the new format and hexadecimal integers

**Interfaces:**
- Produces: format version 2. This task adds every instruction. The engine answers the new ones with `NotImplementedError` until Task 10.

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
    pub doc: Option<String>,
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

All instructions of version 1 stay. In the new ones, `r` means register and `n` is a name. An optional operand is announced by a bit in the instruction, never by an unset register, because temporary registers keep old values.

| Op | Meaning | Check |
|---|---|---|
| `LoadSpecial a, value` | also 3 for `Ellipsis`, 4 for `NotImplemented` | `0 <= value <= 4` |
| `DeleteGlobal value`, `DeleteLocal a` | raise if it is unset, then unset it | `a < locals` |
| `MakeCell a, b` | `r[a] =` a new cell. It is empty for `b = 0` and holds the old `r[a]` for `b = 1`. | `b <= 1` |
| `LoadCell a, b`, `StoreCell a, b`, `DeleteCell a` | `r[a] = cell(r[b])`, `cell(r[a]) = r[b]`, unset `cell(r[a])` | |
| `TrueDiv MatMul LShift RShift And Or Xor a, b, c` | binary operators | |
| `InPlaceAdd` and so on for all 13 binary operators | `r[a] = r[b] op= r[c]` | |
| `Is IsNot In NotIn a, b, c` | comparisons | |
| `Pos Invert a, b` | unary operators | |
| `GetIter a, b` | `r[a] = iter(r[b])` | |
| `ForIter a, b` | `r[a] = next(r[b])` and skip the next instruction. At the end, do not skip. | a `Jump` follows, and one more instruction after it |
| `Unpack a, b, c` | `r[a] .. r[a+c-1] = r[b]`. Writes nothing before all values are there. | `a + c <= registers` |
| `UnpackRest a, b, c` | the same with a starred target: `c` holds the count before it in the high byte and after it in the low byte | `a + before + 1 + after <= registers` |
| `BuildList BuildTuple BuildSet BuildString a, b, c` | from `c` registers starting at `r[b]` | `b + c <= registers` |
| `BuildDict a, b, c` | from `c` pairs starting at `r[b]` | `b + 2c <= registers` |
| `ListAppend SetAdd a, b`, `DictSet a, b, c` | for comprehensions and displays | |
| `ListExtend SetUpdate DictUpdate a, b` | for `*x` and `**x` in displays | |
| `KeywordsUpdate a, b` | for keywords in calls with `**`. A repeated name is an error. | |
| `ListToTuple a, b` | | |
| `FormatValue a, b, c` | formats `r[b]`. Bits 0 and 1 of `c` choose nothing, `!s`, `!r` or `!a`. Bit 2 means that `r[b+1]` holds the specification. | `c <= 7`, and `b + 1` if bit 2 is set |
| `BuildSlice a, b` | `slice(r[b], r[b+1], r[b+2])` | `b + 2 < registers` |
| `GetItem a, b, c`, `SetItem a, b, c`, `DeleteItem a, b` | `r[a] = r[b][r[c]]`, `r[a][r[b]] = r[c]`, `del r[a][r[b]]` | |
| `GetAttr a, b, site`, `SetAttr a, b, site` | `r[a] = r[b].n`, `r[a].n = r[b]` | `site < sites` |
| `DeleteAttr a, value` | `del r[a].n` with `names[value]` | name in range |
| `LoadMethod a, b, site` | `r[a]`, `r[a+1]` = the function and `r[b]`, or the attribute and unset | `a + 1 < registers`, `site < sites` |
| `CallMethod a, b, c` | calls what `LoadMethod` stored at `b`, with `c` arguments from `r[b+2]` on | `b + 1 + c < registers` |
| `CallKeywords a, b, c` | like `Call`, but the last arguments have names | `KeywordNames` follows, `b + c < registers` |
| `KeywordNames value` | belongs to the `CallKeywords` before it | a constant tuple of strings, not longer than that `c`. Its `a` is 0. No jump lands on it. |
| `CallSpread a, b, c` | calls `r[b]` with the tuple `r[b+1]`, and with the dictionary `r[b+2]` if `c = 1` | `c <= 1`, `b + 1 + c < registers` |
| `SetDefaults SetKeywordDefaults SetAnnotations a, b` | adds a tuple or dictionary to the function `r[a]` | |
| `SetClosure a, b, c` | gives the function `r[a]` the `c` cells from `r[b]` on | `b + c <= registers` |
| `MakeClass a, b, c` | `r[b]` is the body function, then name and tuple of bases, then a dictionary of keywords if `c = 1` | `c <= 1`, `b + 2 + c < registers` |
| `LoadNamespace a, value`, `StoreNamespace a, value`, `DeleteNamespace value` | names in a class body. The mapping is `r[0]`. `LoadNamespace` leaves `r[a]` unset if the name is missing. | only in functions with exactly one positional parameter |
| `JumpIfSet a, value` | jumps unless `r[a]` is unset | |
| `RaiseAssertion a, b` | `r[a]` is the message if `b = 1` | `b <= 1`, `a < registers` if `b = 1` |

More rules for the verifier: a range is checked even if its count is 0. `positional_only <= positional`. All parameters fit into `locals`, and `locals.len() <= first_free`. `first_free + free.len() <= registers`. The module body has no parameters and no free names. `sites` and all names are in range. What a register holds at runtime, such as a cell or a namespace, is not checked here. The engine checks it.

- [ ] **Step 1: Write failing tests** for the round trip of every constant and function field, one per row of the "Check" column and per rule above, and `version_1_files_are_rejected`. Constants without data are one byte long, so `CONSTANT_SIZE` in `decode.rs` becomes 1.
- [ ] **Step 2: Run** `cargo test -p kringel-bytecode`. Expected: compile errors.
- [ ] **Step 3: Implement.** Keep the `ops!` list as the only place that defines numbers. The random damage test covers a program that uses every instruction.
- [ ] **Step 4: Split `lower.rs`.** The compiler's output for version 1 programs stays the same except for hexadecimal integers.
- [ ] **Step 5: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 6: Commit** `feat(bytecode)!: add the instructions for objects`, and the split as `refactor(compiler): split lowering into files`.

### Task 2: Memory layout

**Files:**
- Move: `heap.rs` to `heap/mod.rs`
- Create: `heap/{objects,text}.rs`, `types/shape.rs`
- Modify: `value.rs`, `int.rs`, `interpreter.rs`, `builtins.rs`

**Interfaces:**
- Consumes: Task 4's `Table`.
- Produces:

```rust
#[repr(C)] struct Header { next: *mut Header, type_id: TypeId, mark: u16, kind: Kind, flags: u8 }   // 16 bytes
#[repr(u8)] pub enum Kind { BigInt, Float, Str, Bytes, List, Tuple, Range, Slice, Dict, Set, DictView, Iterator, Cell,
                            Function, NativeFunction, BoundMethod, Type, Instance, Property, ClassMethod, StaticMethod, Super, MappingProxy }
pub trait Trace { fn trace(&self, visit: &mut dyn FnMut(Value)); fn owned_bytes(&self) -> usize; }
heap_type! { pub struct List: List, LIST { pub items: Vec<Value>, pub is_sorting: bool } }   // kind, then type id

impl Heap {
    pub fn alloc<T: HeapType>(&mut self, object: T) -> Value;
    pub fn alloc_subclass<T: HeapType>(&mut self, object: T, type_id: TypeId, root_shape: ShapeId) -> Value;
    pub fn alloc_str(&mut self, text: &str) -> Result<Value, Raised>;
    pub fn alloc_str_subclass(&mut self, text: &str, type_id: TypeId, root_shape: ShapeId) -> Result<Value, Raised>;
    pub fn alloc_str_joined(&mut self, parts: &[&str]) -> Result<Value, Raised>;
    pub fn get<T: HeapType>(&self, value: Value) -> Option<&T>;           // also finds instances of subclasses
    pub fn get_mut<T: HeapType>(&mut self, value: Value) -> Option<&mut T>;
    pub fn str(&self, value: Value) -> Option<&Str>;                      // as_str(), char_len(), is_ascii(), hash cache
    pub fn grew(&mut self, bytes: usize);                                 // call it after a collection has grown
    pub fn attributes(&self, value: Value) -> Option<&Attributes>;
    pub fn attributes_mut(&mut self, value: Value) -> Option<&mut Attributes>;
    pub fn shape(&self, value: Value) -> ShapeId;                         // works for every value
}

pub struct Attributes { pub shape: ShapeId, len: u32, inline: [Value; 4], overflow: Option<Box<Overflow>> }   // 48 bytes
enum Overflow { Slots(Vec<Value>), Table(Table<Value>) }
pub struct ShapeId(pub u32);     // below 256: an exact built-in type. u32::MAX: attributes in a table, never cached.
```

**Changed after the review by Neon.** These rules replace the older text here and in later tasks:
- `shape` sits in the header, `type_id` is a `u16`, and the mark is one bit. `Attributes` has no shape. Class number 65,536 raises `MemoryError`.
- Tuples are one allocation, like strings: `alloc_tuple`, `alloc_tuple_subclass`, `tuple`, `tuple_exact`. There is no `Tuple` type for `alloc` and `get`.
- Fast paths for exact built-in types use `get_exact`, `get_exact_mut`, `str_exact` and `tuple_exact`.
- Caches use `heap.shape(value)` with `get_cached_slot`, `set_cached_slot` and `push_cached_slot`. Everything else uses `get_attr`, `set_attr` and `remove_attr` of `Heap`. Classes, functions and `Super` are never cached by shape alone.
- Strings: `alloc_str_ascii` for digits and parts of ASCII text, `alloc_str_concat` for `a + b`, `alloc_str_with` for `join` and `repr`.
- `alloc*` and `grew` take `&self`.

**Rules:**
- `objects.rs` defines all heap types that this step needs, with their final fields, so that later tasks do not change each other's data. `heap_type!` traces every field and adds up `owned_bytes`. Later files need no `unsafe`.
- An instance of a subclass of a built-in type holds the same data at the same place, then `Attributes`. A flag in the header says that they are there.
- A plain instance is one allocation of 64 bytes with four attributes.
- A string is one allocation: header, length in bytes, length in characters, hash, text. In a subclass of `str`, `Attributes` follow the text at the next multiple of 8.
- `Kind::Float` exists only for subclasses of `float`. An instance of a subclass of `int` uses `Kind::BigInt` even for a small number, because it needs a type and attributes.
- A cache or `get` compares one byte, the kind. It needs no `any::TypeId`.
- Floats use the range that `value.rs` reserves. All NaNs become one bit pattern first, also when a constant is loaded, so no float looks like another kind of value.

- [ ] **Step 1: Write failing tests:** the sizes above, `get` and `get_mut` for exact and subclass objects, tracing of every field of every type, `owned_bytes` after a collection, growth that requests a collection, strings with 0, 1 and 100,000 bytes and with text that is not ASCII, shapes that two instances share and that split, a fifth attribute, a deleted attribute, 129 attributes, and floats including `-0.0`, infinities and NaNs with every sign and payload.
- [ ] **Step 2: Implement.** Strings, integers and functions of step 1 move to the new layout.
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass. `fib` and `loop` need at most 3% more instructions than before this task, which is 179.8 and 243.5 million. Step 1 needed 162.9 and 209.9 million. The difference comes from the shared arm for new instructions in the main loop, and Task 10 removes it.
- [ ] **Step 4: Commit** in at least three parts.

### Task 3: Number formatting

**Files:** `crates/kringel-vm/src/format.rs` with unit tests.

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

- [ ] **Step 1: Write failing tests** that compare with one CPython process, as `random_arithmetic_matches_cpython` does: all combinations of 12 alignments and signs, 6 widths, 5 precisions and the kinds `b c d e E f F g G n o s x X %` for 20 numbers, plus 3,000 random floats for `repr`, `.3f`, `e` and `g`. Include invalid specifications, such as `format(1, ',s')`. Do not send huge widths to CPython, because it hangs.
- [ ] **Step 2: Implement.** Rust's `{:e}` gives the shortest digits for `repr`, and `{:.*}` rounds correctly. An output above 4 GiB, counted in bytes, or an allocation that fails, raises `MemoryError`. A fill character can have four bytes.
- [ ] **Step 3: Run** `mise run check`. Expected: pass, and the new tests take under five seconds.
- [ ] **Step 4: Commit** `feat(vm): format numbers like Python`.

### Task 4: Ordered hash table

**Files:** `crates/kringel-vm/src/table.rs` with unit tests.

**Interfaces:**
- Produces:

```rust
/// Keeps insertion order. Compares nothing itself, because equality can run Python code.
pub struct Table<V> { ... }
impl<V: Copy> Table<V> {
    pub fn len(&self) -> usize;
    pub fn try_reserve(&mut self, more: usize) -> Result<(), TryReserveError>;
    pub fn candidate(&self, hash: i64, search: &mut Search) -> Option<(usize, Value)>;  // next entry with this hash
    pub fn insert_new(&mut self, hash: i64, key: Value, value: V) -> Result<(), TryReserveError>;   // the key must be new
    pub fn entry(&self, index: usize) -> Option<(i64, Value, V)>;    // None for a removed entry
    pub fn set(&mut self, index: usize, value: V);
    pub fn remove(&mut self, index: usize) -> Option<(Value, V)>;
    pub fn next_index(&self, from: usize) -> Option<usize>;          // for iteration
    pub fn last_index(&self) -> Option<usize>;  pub fn previous_index(&self, from: usize) -> Option<usize>;
    pub fn version(&self) -> u32;                                    // changes when an entry is added, removed or moved
    pub fn clear(&mut self);  pub fn owned_bytes(&self) -> usize;
    pub fn try_clone(&self) -> Result<Self, TryReserveError>;
    pub fn replace(&mut self, new: Self);                            // goes on from the old version
}
impl Search { pub fn new() -> Self; }
```

- [ ] **Step 1: Write failing tests:** order after inserts and removals, 100,000 inserts and lookups, the 20,000 keys `i * 1024` in under 50 ms, all keys with one hash, a removal during iteration, reuse of space after many removals, removing the last entry until the table is empty in linear time, and 20,000 random operations compared with a simple `Vec` model.
- [ ] **Step 2: Implement** open addressing over `Vec<u32>` positions into a `Vec` of entries, with CPython's perturbed probing. Small tables with up to 8 entries need no position array.
- [ ] **Step 3: Run** `mise run check` and `mise run miri`. Expected: pass.
- [ ] **Step 4: Commit** `feat(vm): add an ordered hash table`.

### Task 5: Measurements and CI

**Files:**
- Modify: `evidence/build_pocketpy.sh`, `evidence/step1.py` (rename to `evidence/measure.py`), `evidence/test_step1.py`, `evidence/README.md`, `mise.toml`
- Create: `.dagger/`, `dagger.json`, `.github/workflows/ci.yml`

- [ ] **Step 1: Build PocketPy with `-DNDEBUG`.** Record its new size and SHA-256.
- [ ] **Step 2: Extend the script** to all seven programs, the memory limit and the size limit of 1,500,000 bytes. `mise run measure` replaces `mise run step1`. It keeps the rule of three passing runs in a row within five. A new option, `--instructions`, prints the number of instructions and the peak memory from `/usr/bin/time -l` for each program without waiting for a quiet machine.
- [ ] **Step 3: Run the format, lint and test checks on GitHub** for Linux through Dagger with the Dang SDK, and natively on macOS. Miri runs in a second job.
- [ ] **Step 4: Run** `mise run check` and the Dagger pipeline locally. Expected: pass.
- [ ] **Step 5: Commit** `feat(evidence): measure all seven programs` and `ci: run the checks on GitHub`.

### Task 6: Compiler, names

**Files:** `scope.rs`, `lower/mod.rs`, tests in `crates/kringel-compiler/tests/scopes.rs`

**Interfaces:**
- Consumes: Task 1.
- Produces: a symbol table for the whole file, built before lowering, and the functions through which Tasks 7 and 8 read and write names:

```rust
pub enum Place { Local(u16), Cell(u16), Global, ClassLocal, ClassFree(u16) }
impl Lowering {
    fn load_name(&mut self, position, name: &str, target: u16) -> Lowered;
    fn store_name(&mut self, position, name: &str, value: u16) -> Lowered;
    fn delete_name(&mut self, position, name: &str) -> Lowered;
    fn name_index(&mut self, name: &str) -> usize;      // Program::names
    fn site(&mut self, name: &str) -> Result<u16, CompileError>;   // a new site on every call
    fn function(&mut self, ...);  fn lambda(&mut self, ...);  fn class(&mut self, ...);  fn comprehension(&mut self, ...);
                                                        // empty here, called from statements.rs and expressions.rs
    fn enter_scope(&mut self, scope: ScopeId, ...);  fn leave_scope(&mut self) -> usize;   // the function's index
}
```

**Rules:**
- In a class body, a name that the body assigns or deletes falls back to the global. A name that it only reads falls back to the enclosing function's variable, then to the global.
- A comprehension in a class body does not see the names of the class. Only its first iterable does.
- A function inside a class that mentions `super` or `__class__` captures `__class__`.
- Names such as `__x` are mangled in a class whose name has a character other than `_`. Keyword names in calls are not mangled.
- `:=` in a comprehension of a class body is a `SyntaxError`.
- `del x` in a loop makes `x` possibly unset at the start of the loop, so a read there needs `CheckLocal`.

- [ ] **Step 1: Write failing tests** for the table: 25 small programs, one per rule and per combination of nested function, class, comprehension, `global` and `nonlocal`, and each `SyntaxError` about them with CPython's message and line.
- [ ] **Step 2: Implement.** Programs of step 1 compile to the same instructions as before.
- [ ] **Step 3: Run** `mise run check`. Expected: pass.
- [ ] **Step 4: Commit** `feat(compiler): find out what every name means`.

### Task 7: Compiler, statements and expressions

**Files:** `lower/{statements,expressions}.rs`, `literals.rs`, `crates/kringel-compiler/tests/{statements,expressions}.rs`, `tests/unsupported/`

**Interfaces:**
- Consumes: Tasks 1 and 6. Names go only through Task 6's functions.
- Produces: bytecode for `for` with `else`, `del`, `assert`, annotated assignment, all assignment targets including nested unpacking and stars, several targets, all augmented assignments on names, attributes and items, chained comparisons, `is`, `in`, every operator, displays with `*` and `**`, subscripts and slices, attributes, f-strings with nested specifications and `=`, `:=`, bytes, floats, `...`, and calls with every kind of argument.

**Rules:**
- Evaluation order follows CPython. `f(x)[g()] += h()` calls `f`, `g` and `h` once each, in this order.
- `x + (x := 1)` uses the old `x`. An operand that is a local variable is copied first if a later operand assigns it.
- A chained comparison gives the value of the comparison that decided, not `False`.
- A call on an attribute without keywords or stars uses `LoadMethod` and `CallMethod`. A call with `**` collects all its keywords with `KeywordsUpdate`.
- `for` leaves its variable as it was if there are no items. More than 255 targets before or after a star are rejected.
- In a module or class body, every annotation is evaluated, and after the value. Only those of simple names are stored in `__annotations__`. In a function none is evaluated.
- Constant tuples and negative numbers become constants. Nothing else is folded. Equal constants are shared only if type and bits are equal, so `0.0`, `-0.0`, `1` and `True` stay apart, also inside tuples.
- `f'{x}'` formats without a conversion. `f'{x=}'` uses `!r`, but `f'{x=:>5}'` does not.

- [ ] **Step 1: Write failing tests** that check the instructions of one short program per form and per rule, and the line and message of each `SyntaxError` that CPython raises for a wrong target.
- [ ] **Step 2: Implement.** Remove the matching files from `tests/unsupported`.
- [ ] **Step 3: Run** `mise run check`. Expected: pass.
- [ ] **Step 4: Commit** in at least three parts.

### Task 8: Compiler, functions and classes

**Files:** `lower/{functions,classes}.rs`, `crates/kringel-compiler/tests/{functions,classes}.rs`, `tests/unsupported/`

**Interfaces:**
- Consumes: Tasks 1 and 6. Task 6 already calls the functions of these files, so `statements.rs` and `expressions.rs` stay as they are.
- Produces: bytecode for nested functions, closures, `lambda`, defaults, all parameter kinds, annotations, decorators, class statements and list, set and dictionary comprehensions.

**Rules:**
- A captured parameter becomes a cell at the start of the function, with `MakeCell a, 1`. Every other captured variable gets `MakeCell a, 0`.
- Comprehensions run inside the surrounding function, as in CPython 3.12. Their variables get their own registers. A captured one gets a new cell each time the comprehension starts, and not for each item.
- A class body is a function with one parameter, the namespace. It sets `__module__`, `__qualname__` and `__doc__`. If a function inside captures `__class__`, the body stores the cell as `__classcell__`.
- `super()` is an ordinary call. Task 15 makes it find its arguments.
- Decorators, defaults, annotations and bases are evaluated in CPython's order.
- The first string of a body is its doc string.

- [ ] **Step 1: Write failing tests** for the instructions of one short program per form and per rule, and for each `SyntaxError` about parameters.
- [ ] **Step 2: Implement.** Remove the matching files from `tests/unsupported`.
- [ ] **Step 3: Run** `mise run check`. Expected: pass.
- [ ] **Step 4: Commit** in at least three parts.

### Task 9: Types and built-in code

**Files:**
- Create: `vm.rs`, `native.rs`, `protocol.rs`, `types/mod.rs`, `interpreter/{run,load,call}.rs`, and one file per built-in type with an empty method list
- Modify: `error.rs`, `builtins.rs`, `crates/kringel-bytecode/src/built_ins.rs`
- Create: `crates/kringel-cli/tests/cases.rs`, `scripts/run_cases.py`, `tests/cases/basics.py`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces: the API below. Tasks 10 to 16 build on it, so its names and rules must be final.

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
pub enum NativeKind { Function, Method(TypeId), ClassMethod(TypeId), StaticMethod }   // only methods bind self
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
    pub fn call_keywords(&mut self, callee: Value, arguments: &[Value], keywords: Value) -> Result<Value, Raised>;
    pub fn call_special(&mut self, value: Value, method: Special, arguments: &[Value]) -> Result<Option<Value>, Raised>;
    pub fn fold(&mut self, iterable: Value, state: Value,
                step: fn(&mut Vm, Value, Value) -> Result<ControlFlow<Value, Value>, Raised>) -> Result<Value, Raised>;
    pub fn with_roots<R>(&mut self, values: &[Value], body: impl FnOnce(&mut Vm) -> Result<R, Raised>) -> Result<R, Raised>;
    pub fn maybe_collect(&mut self);                            // for long loops whose values are all roots
    pub fn with_stack<R>(&mut self, body: impl FnOnce(&mut Vm) -> Result<R, Raised>) -> Result<R, Raised>;
                                                                // RecursionError if the Rust stack is nearly used up
    pub fn check_stop(&self) -> Result<(), Raised>;             // for long loops in built-in code
    pub fn reserve(&self, bytes: usize) -> Result<(), Raised>;  // MemoryError above 4 GiB
    pub fn intern(&mut self, name: &str) -> Symbol;
    pub fn symbol_name(&self, name: Symbol) -> &str;            pub fn symbol_value(&self, name: Symbol) -> Value;
    pub fn type_of(&self, value: Value) -> TypeId;              pub fn type_object(&self, id: TypeId) -> &TypeObject;
    pub fn type_name(&self, value: Value) -> &str;
    pub fn is_instance(&self, value: Value, of: TypeId) -> bool; pub fn is_subclass(&self, id: TypeId, of: TypeId) -> bool;
    pub fn alloc_as<T: HeapType>(&mut self, object: T, id: TypeId) -> Value;   // exact type or subclass
    pub fn output(&mut self) -> &mut dyn Write;
    pub fn enter_repr(&mut self, value: Value) -> bool;         pub fn leave_repr(&mut self, value: Value);   // "[...]"
}

// protocol.rs, all as methods of Vm
fn truth(value) -> Result<bool>;           fn len(value) -> Result<usize>;
fn iter(value) -> Result<Value>;           fn next(iterator) -> Result<Option<Value>>;
fn equal(a, b) -> Result<bool>;            fn less(a, b) -> Result<bool>;        // equal: as inside collections
fn hash(value) -> Result<i64>;             fn contains(container, item) -> Result<bool>;
fn repr(value) -> Result<Value>;           fn str(value) -> Result<Value>;       fn ascii(value) -> Result<Value>;
fn get_item(object, key);  fn set_item(object, key, value);  fn delete_item(object, key);
fn get_attr(object, name: Symbol);  fn set_attr(object, name, value);  fn delete_attr(object, name);
fn binary(op, left, right);  fn in_place(op, left, right);  fn compare(op, left, right);  fn unary(op, value);
fn format(value, spec: Value) -> Result<Value>;
fn index(value) -> Result<Value>;                       // __index__, always an exact int
fn index_clamped(value) -> Result<i64>;                 // for slices and find: too large becomes the limit
fn index_or(value, error: ErrorKind) -> Result<isize>;  // IndexError for a[i], OverflowError for 'a' * n
fn as_int(value) -> Option<IntRef<'_>>;  fn as_float(value) -> Option<f64>;     // also for subclasses

// types/mod.rs
pub enum Special { Len, Iter, Next, Eq, ... }                  // one per special method in the design
pub struct TypeSpec { pub id: TypeId, pub name: &'static str, pub base: Option<TypeId>,
                      pub methods: &'static [NativeSpec], pub static_methods: &'static [NativeSpec],
                      pub class_methods: &'static [NativeSpec], pub properties: &'static [PropertySpec],
                      pub new: Option<NativeSpec>, pub can_be_base: bool, pub hashable: bool }
pub struct PropertySpec { pub name: &'static str, pub get: NativeCode, pub set: Option<NativeCode> }
pub struct TypeObject { name, bases, mro, subclasses, attributes, specials: [Value; Special::COUNT],
                        root_shape, has_default_new: bool, ... }

// error.rs
pub enum Raised { Error { kind: ErrorKind, message: String }, Stopped }   // step 3 adds an exception object
```

**Rules for memory:**
- **Arguments** stay in the caller's registers if they fit without rearranging. Otherwise binding writes them above all frames. `stack_end` covers these registers too, so that no new frame overwrites them and a collection finds them.
- **`no_collection`** is a counter in `Vm`. `call`, `call_keywords`, `call_special` and every function in `protocol.rs` raise it while they run, whether the callee is Python or Rust. So does `fold` while it runs `step`. A collection happens only at zero, in the main loop or in `fold` between two steps. `Engine::run` sets it to zero at the start.
- **The main loop** calls special methods through functions of its own that do not raise the counter. This is allowed only for an instruction that makes one call and keeps every value in registers. An instruction with several steps, such as `In` over an iterator, `FormatValue`, `Unpack`, `UnpackRest`, `MakeClass` and dictionary access with keys that have their own `__eq__`, raises the counter or makes every value a root. After every such call it reads its register pointer again, because the stack may have moved.
- **Roots** from `with_roots` end with it, also after an error. `Engine::run` starts with none.
- **`fold`** keeps the iterator, the state and the item in registers of its own. After it, use only its result, your arguments and values from `with_roots`.
- **`step`** is a plain function pointer, so it cannot capture other values.
- **The Rust stack** has a budget of 1 MB, measured from where `Engine::run` started. Every nested main loop and every built-in function that calls itself runs in `with_stack`. Miri has no real stack addresses, so `with_stack` counts there and allows a depth of 50.

**Rules for behaviour:**
- **`Raised::Stopped`** passes through built-in code like an error. No built-in function may swallow it.
- **`equal`** is the comparison that collections use: identical values are equal, and only then does it ask `compare`. The operators `==` and `!=` always use `compare`, so `nan == nan` is false and `[nan] == [nan]` can be true.
- **`call_special`** passes the object itself to Python functions and to built-in methods. An entry with `__get__`, such as a `staticmethod`, is bound first. Any other callable gets only the arguments.
- **Special methods:** a `None` entry means "not supported", as `__hash__ = None` does. A change to a class updates the tables of all its subclasses.
- **Operators:** if the right operand's type is a real subclass of the left one's, its reflected method goes first. For arithmetic only if it overrides that method, for comparisons always. Built-in sequences answer `NotImplemented` for types they do not know, so that `[1] + x` reaches `x.__radd__`. `object.__ne__` inverts `__eq__`.
- **Binding:** a positional-only name may also appear in the extra keywords.
- **Fast paths:** functions in `protocol.rs` handle exact built-in types with a `match` before they use the table. The `match` calls functions that this task declares in each type file, such as `types::str::hash` and `types::dict::get_item`. So Tasks 11 to 14 fill in their own files and leave `protocol.rs` alone. `hash` never puts its result on the heap.
- **Iteration** falls back to `__getitem__` with 0, 1 and so on until `IndexError`, unless `__iter__` is `None`.
- **All types** are registered as globals here and leave the list of missing built-ins, also those whose methods come later. So do `len`, `iter`, `next`, `repr`, `hash`, `sorted`, `isinstance`, `callable`, `NotImplemented` and `Ellipsis`.
- **Size:** errors are created in `#[cold]` helpers such as `Raised::type_error(...)`. Shared operator code is `#[inline(never)]`. The engine uses no `BTreeMap`.

**Case files:** each file in `tests/cases/` holds many programs, separated by lines with `# ---`. `cases.rs` compiles and runs each one in its own engine, and `run_cases.py` runs all of them in one CPython process. Both record the output and, for an error, `Type: message`. Every case runs a second time with `collect_always`. A case that starts with `# type only` compares just the exception type. A case that starts with `# waits for: name` must fail with `NotImplementedError` or a compile error, so that a task cannot forget to switch it on. This replaces one file per error, because `try` does not exist yet.

- [ ] **Step 1: Write failing tests** with built-in functions and types that exist only in the tests: each kind of parameter and each wrong call. Arguments with keywords that survive a nested call and a collection. A Rust function that is called through `call` and uses `fold`, while its caller holds values. `fold` that collects. A stop request inside `call`, `fold` and `step`. A built-in function that calls itself through Python until `RecursionError` on a 2 MB thread. A stack that moves during a call from the main loop.
- [ ] **Step 2: Implement.** `codes` becomes `Vec<Box<Code>>`, and a function refers to its code by index. Caches will live in a separate `Vec` in `Vm`, because code never changes after loading. Each frame stores the register for its result and its flags, instead of looking at the instruction before `next`.
- [ ] **Step 3: Add the case runner** and move the error programs of `tests/python` into `tests/cases/basics.py`.
- [ ] **Step 4: Run** `mise run check` and `mise run miri`. Expected: pass. `fib` and `loop` need at most 3% more instructions than after Task 2.
- [ ] **Step 5: Commit** in at least four parts: types, built-in functions, protocols, case runner.

### Task 10: Instructions, calls and plain classes

**Files:** `interpreter/{run,load,call}.rs`, `types/{function,attribute,class}.rs`, `tests/cases/{calls,plain_classes}.py`

**Interfaces:**
- Consumes: Tasks 7, 8 and 9.
- Produces: every instruction of Task 1. After this task, only the methods of built-in types and the finer points of classes are missing.
  - **Calls:** all argument kinds, cells, closures, bound methods, and the attributes of functions (`__name__`, `__qualname__`, `__doc__`, `__defaults__`, `__kwdefaults__`, `__annotations__`, `__dict__`, `__wrapped__`), with writing where CPython allows it.
  - **Classes:** bases, method resolution order, instances, `__init__`, attributes of classes and instances, methods, all special methods through the table, `__eq__` without `__hash__`, and propagation to subclasses. Descriptors, metaclasses, `super` and caches belong to Task 15.

**Rules:**
- The main loop itself handles: loads, moves and jumps. Two small integers, two floats, or one of each for `+ - * / // %`, their in-place forms and comparisons. `ForIter` over ranges, lists and tuples. `GetItem` and `SetItem` for exact lists and tuples with a small integer, and for exact dictionaries with a string or small integer. Calls of simple Python functions, of built-in functions, and of classes with `has_default_new`. Everything else is in `#[inline(never)]` functions.
- So that the tasks of row 5 can test alone, this task adds a simple version of what they all need: `repr` of every built-in type, `hash` of numbers and strings, `sorted` and `list.append`, and the constructors without arguments, also for subclasses. Tasks 11 to 14 replace them in their own files.
- This task also implements stepping through every built-in iterator: ranges, lists, tuples, strings, bytes, dictionaries and their views, sets, and `__getitem__`. Tasks 11 to 14 need it for their cases.
- `/` with a zero on the right leaves the fast path, also for `0.0` and `-0.0`.
- `__init__` and `__call__` run in ordinary frames without a nested main loop. The frame of `__init__` starts at the register of the class, which then holds the new instance as `self`. A copy waits in one extra register after the frame's last one, so `self = 1` inside `__init__` does not matter. A flag tells the frame that this register exists, and the frame's end counts it. A result other than `None` raises `TypeError: __init__() should return None, not 'int'`.
- The compiler gives `CallSpread` any iterable in `r[b+1]` for a call with a single `*x`. The engine turns it into a tuple at the call, after the keywords, as CPython does. Correct the comment in `kringel-bytecode`.
- For `KeywordsUpdate a`, the called function is in `r[a-2]`. Messages name it with its module: `__main__.f() got multiple values for keyword argument 'a'`. For a class statement, `r[a-2]` holds the name of the class as a string, and the message starts with `__build_class__()`. Keys that are not strings fail only at the call.
- `task-7-programs.py` and `task-8-programs.py` in the SDD workspace become case files of this task.
- The main loop names every instruction, so the shared `_` arm of Task 1 and its cost disappear. Rare instructions share one arm and one function outside the main loop. The name indexes of `DeleteAttr` and of the namespace instructions are linked at load time. The documentation of `VerifiedProgram` lists what the engine still has to check. An unlinked name index would be an invalid memory access, so a test covers each instruction that has one. Names of parameters can repeat in a damaged file. Constant tuples can share entries, so the engine builds one object per constant and never expands a tuple.
- The engine checks at runtime that `SetClosure` gives the right number of cells, that a cell register holds a cell and that a class body still has its namespace. A damaged file leads to an error.

- [ ] **Step 1: Write failing cases:** each kind of parameter, each error message of a wrong call (missing, too many, unexpected, repeated, positional-only by keyword), `def f(a, /, **kw)` called with `a` twice, closures that share a variable, `nonlocal`, an unset free variable, defaults that are shared between calls, `f(*a, **b)` with any iterable and mapping, a decorator with arguments, keyword calls whose result goes to the last register, comprehensions with captured variables inside a loop, in-place operators on an object with `__iadd__` that two names share, classes with inheritance, and each special method on a small class.
- [ ] **Step 2: Write failing engine tests** with damaged programs for each runtime check, and a memory test: a `__call__` that creates 200,000 lists stays under 10 MB.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** all checks. Expected: pass. `fib` and `loop` need at most 5% more instructions than in step 1.
- [ ] **Step 5: Commit** in at least three parts.

### Task 11: Lists, tuples, ranges and iteration

**Files:** `types/{list,tuple,range,slice,iterators}.rs`, `tests/cases/{lists,tuples,ranges}.py`

**Interfaces:**
- Consumes: Tasks 9 and 10.
- Produces: the constructors, all public methods, `__reversed__`, `repr`, comparison and hashing of `list`, `tuple`, `range` and `slice`, and `Vm::sort(&mut self, items: Vec<Value>, key: Option<Value>, reverse: bool) -> Result<Vec<Value>, Raised>` for `sorted`.

**Rules:**
- `sort` uses Rust's sort only for lists of small integers or of strings. Everything else uses a stable merge sort in this file that accepts any answers. Items and keys are roots, and `sort` calls `maybe_collect` between two keys and between two comparisons.
- The list is empty while it is sorted. If a callback changes it, even back to empty, the end raises `ValueError: list modified during sort`. After an error, the list has all its items again.
- `x in items` with a small integer or a string compares equal and unequal items of the same kind without a call. It needs 678 instructions for `3 in (1, 2, 3, 4)` today, PocketPy 520. Goal: under 200. Long searches still ask for requests to stop.
- `list.append` looks up its list once, not twice.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of every method and operator, for `xs += ys` on a list that two names share, for `xs.sort(key=tuple)` on nested lists, for a key function that is written in Rust and uses `fold`, for iteration through `__getitem__`, and for Review Focus 1, 2, 3 and 5.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** all checks. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 12: Dictionaries and sets

**Files:** `types/{dict,set}.rs`, `table.rs`, `tests/cases/{dicts,sets}.py`

**Interfaces:**
- Consumes: Tasks 4, 9 and 10.
- Produces: the constructors, all public methods, `repr` and comparison of `dict`, `set` and `frozenset`, `hash` of `frozenset`, the dictionary views with their set operators, `reversed`, and `__missing__` for subclasses.

**Rules:**
- A lookup asks `Table::candidate`, then compares `stored_key == wanted_key`. Identical values, two strings and two small integers need no call. After a comparison that ran Python code, it checks `version` for both answers. If the table changed, it calls `check_stop` and starts again.
- During iteration, another size raises `RuntimeError: dictionary changed size during iteration`. The iterator also counts down the entries that it still expects, starting with the size at its creation. If it finds an entry after the last expected one, it raises `RuntimeError: dictionary keys changed during iteration`. It never looks at `version`: CPython allows `del d[3]; d[4] = 4` inside a loop, and `try_reserve` may change the version. A set has the first error with its own message. In addition, the table counts how often entries have moved, and the iterator compares that count. If entries moved during the loop, it raises `RuntimeError: dictionary keys changed during iteration` or `RuntimeError: Set changed during iteration`, because it would skip or repeat entries without an error otherwise. CPython lets such a loop over a set go on, so the README lists this difference.
- An operation that replaces the whole table, such as `s &= other`, uses `Table::replace`, which goes on from the old version. A plain assignment, `mem::take` or `mem::swap` could repeat a version, and a running lookup would then trust a stale result.
- `set.pop()` takes the last entry (`last_index`). Taking the first one again and again needs quadratic time.
- `Table::remove` leaves a gap at the end, and only taking the last entry (`popitem`, `set.pop`) drops such gaps, as in CPython. Today `remove` drops them too, so `for k in d: del d[k]; d[k + 1] = 1` ends without an error. This task may change `table.rs` for that. Taking all entries from the end still needs linear time.
- `try_reserve` counts only new keys.
- `dict.update` raises `RuntimeError: dict mutated during update` if the other dictionary changes during the update, also when its size stays the same.
- `copy()` calls neither `__hash__` nor `__eq__`.
- Merging into an empty dictionary, as `dict(d)`, `{**d}` and `f(**d)` do, copies the table and compares no keys, as in CPython.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of every method and operator, for keys with their own `__eq__` and `__hash__`, for equal keys of type `int`, `float` and `bool`, for keyword arguments named `self`, and for Review Focus 2 and 3. Print sets through `sorted`.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** all checks. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 13: Text

**Files:** `types/str.rs`, `tests/cases/{strings,formatting}.py`

**Interfaces:**
- Consumes: Tasks 3, 9 and 10.
- Produces: the constructor, all string methods from the design, `str.format`, `%`, comparison and hashing, and `repr` and `ascii` with Python's rules for escapes.

**Rules:**
- `str(1)` writes its digits to a buffer on the stack, and `a + b` creates its result in one allocation.
- `isspace`, `split`, `strip` and `splitlines` use Python's own lists of characters, which differ from Rust's. `isdecimal`, `isdigit` and `isnumeric` give three different answers.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of every method, each with ASCII and other text, for `str.format` with positions, names, attributes, indexes and nested specifications, for `'{self}'.format(self=1)`, for `%` with tuples and dictionaries, and for Review Focus 4 and 5.
- [ ] **Step 2: Add a test over all characters** that compares every `is...` test and case change with CPython 3.12, whose Unicode version is 15.0. Write down each difference that comes from Rust's newer tables.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** all checks. Expected: pass.
- [ ] **Step 5: Commit** in at least two parts.

### Task 14: Numbers and bytes

**Files:** `types/{int,float,bool,bytes}.rs`, `tests/cases/{numbers,bytes}.py`

**Interfaces:**
- Consumes: Tasks 3, 9 and 10.
- Produces: float arithmetic, exact comparison of floats with large integers, all integer operators, `int()`, `float()` and `bool()` with every kind of argument, the methods from the design, `__abs__`, `__divmod__`, `__round__`, `__pow__` with three arguments, hashing as in CPython, and `bytes` with its methods and operators.

**Rules:**
- `**`, `<<` and `*` check the size of the result first. Above 2^30 bits, and for powers above 2^29, they raise `MemoryError` without computing. A request to stop must work within about 250 ms, so products and divisions of very large integers run in pieces with `check_stop` between them.
- `10**400 / 10**400` is `1.0`. A quotient that does not fit into a float raises `OverflowError`.
- `2 ** -1` and other missing results say "a float result is not supported yet" until they work, and `bytes % x` says that it is not supported yet.
- `format(True, '')` is `'True'`, but `format(True, '>6')` is `'     1'`.
- The method list of `float` names its operators, so that `F(1.0) + 1` and `I(2) * 1.5` work for subclasses of `float` and `int`.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of everything above, extend `random_arithmetic_matches_cpython` to floats and all operators, and add Review Focus 5.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** all checks. Expected: pass.
- [ ] **Step 4: Commit** in at least two parts.

### Task 15: Classes in full

**Files:** `types/{shape,attribute,class}.rs`, `interpreter/run.rs` for the caches, `tests/cases/{classes,descriptors,metaclasses,subclasses}.py`

**Interfaces:**
- Consumes: Tasks 9 and 10.
- Produces: attribute caches, `object` and `type` with their methods, `property`, `classmethod`, `staticmethod`, `super`, `__slots__`, `__init_subclass__`, `__set_name__`, `__getattr__`, `__getattribute__`, `__setattr__`, `__delattr__`, metaclasses with `__prepare__`, three-argument `type()`, and subclasses of `int`, `float`, `str`, `bytes`, `list`, `tuple`, `dict`, `set` and `frozenset`.

**Rules for caches:**
- A cache entry belongs to one instruction and holds the shape, the class epoch and the result: a position in the instance, a function from the class, or a change from one shape to the next. It never holds class data that is not a function. Exact built-in types have shapes too, so `items.append` is cached.
- The class epoch is a `u64` for the engine. It changes when a class attribute is added or removed, or when the old or the new value is a Python or built-in function or has `__get__`, `__set__` or `__delete__`. So `Counter.total += 1` keeps all caches.
- The collector does not look at caches. An entry with an old epoch is never used.
- A cache lies in `Site`, inside the code that the main loop reads through a shared reference, so its fields are `Cell`s.
- `task-10a-neon-review.md` in the SDD workspace proposes the fast paths for `a.x`, `a.x = i` and method calls, with about 30 instructions each. Check every condition before you use one: deleted slots, objects with a table, subclasses of built-in types, `__getattribute__`, and a class attribute that becomes a descriptor.

**Rules for behaviour:**
- `type.__new__` takes `__classcell__` out of the namespace and fills it, then calls `__set_name__` in order, then `__init_subclass__`. If a metaclass drops `__classcell__`, `MakeClass` raises `RuntimeError`.
- `super()` without arguments reads the caller's frame: `__class__` from its free names, and its first positional parameter, also if that is in a cell. It raises `RuntimeError: super(): no arguments` and `super(): arg[0] deleted` like CPython.
- A metaclass may be any callable. `type.__call__` skips `__init__` if `__new__` returned something else.
- A data descriptor without `__get__` gives way to the instance attribute when reading.
- `__slots__` may be one string and may contain `__dict__`. A subclass without `__slots__` has a `__dict__`. Private names in it are mangled at runtime. Two bases with slots of their own raise `TypeError: multiple bases have instance lay-out conflict`.
- `cls.__dict__`, `x.__dict__` and `vars(x)` return a live view that rejects changes with a clear error.
- Changing `__bases__` or `__class__` raises `NotImplementedError`.
- `__new__` may be any descriptor, for example a `classmethod`. `class B(list): __new__ = object.__new__` works as in CPython.
- A name in the class wins over a method of the metaclass with the same name.
- `[].append` has the type `builtin_function_or_method`.
- Setting `__code__`, `__globals__`, `__builtins__` or `__type_params__` of a function, or `__weakref__` of an object, never creates an ordinary attribute without an error. It raises CPython's error, or says that it is not supported yet. The same goes for `len.__module__ = 5`.
- `C()(**{1: 2})` binds a `__call__` with `__get__` before it looks for the message (`wrong_keywords` in `interpreter/instructions.rs`).

- [ ] **Step 1: Write failing cases:** the class programs in `evidence/features.py`, the method resolution order of a diamond and of an impossible hierarchy, each descriptor kind against an instance attribute, subclasses of built-in types with only what row 4 provides, `super` in nested functions, class methods and `__init_subclass__`, a class attribute that changes after an instruction has cached it, a method that is replaced on the class, on a base class and on an instance, also after `del x.a`, and each rule above.
- [ ] **Step 2: Implement.**
- [ ] **Step 3: Run** all checks. Expected: pass. `methods` needs at most 60% of PocketPy's instructions.
- [ ] **Step 4: Commit** in at least three parts.

### Task 16: Built-in functions

**Files:** `builtins.rs`, `types/iterators.rs`, `crates/kringel-bytecode/src/built_ins.rs`, `tests/cases/builtins.py`

**Interfaces:**
- Consumes: Tasks 11 to 15.
- Produces: `abs all any ascii bin chr delattr dir divmod enumerate filter format getattr hasattr hex id issubclass map max min oct ord pow reversed round setattr sum vars zip`, complete versions of those from Task 9, and `print` with `sep`, `end` and `flush`. Each name leaves the list of missing built-ins.

- [ ] **Step 1: Write failing cases** for a normal, an edge and an error use of each function. No case may still wait for something from this step.
- [ ] **Step 2: Implement.** Functions that consume an iterable use `Vm::fold`.
- [ ] **Step 3: Run** all checks and the programs in `evidence/benchmarks`. Expected: pass, with CPython's output.
- [ ] **Step 4: Commit** in at least two parts.

### Task 17: Comparison with CPython

**Files:** `scripts/compare_random.py`, `tests/cases/`, `README.md`

- [ ] **Step 1: Extend the random programs** with floats, strings, collections, comprehensions, closures and small classes. Run 5,000 programs with four processes and three seeds.
- [ ] **Step 2: Check the design's list.** For each item under "Python support" that belongs to step 2, name the case that covers its normal, edge and error use, in `tests/cases/README.md`. Add the missing ones.
- [ ] **Step 3: Fix every difference,** or record it in the README with its reason.
  Known and accepted so far, for the README:
  - A `KeyError` from a mapping in `f(**m)` stays a `KeyError`.
  - A loop over a set or a dictionary raises an error if the program replaces items and the table is rebuilt during the loop.
  - A lookup in a dictionary does not end by itself if `__eq__` changes the same dictionary on every call. A request to stop ends it.
  - The order of a set, and so the item that `set.pop()` takes.
  - A sort of 64 items or more asks for other comparisons. With `nan`, the result can differ.
  - The hash of a very deep tuple raises a `RecursionError`.
  - There can be several empty tuples, and the iterator of a very long range is a `range_iterator`.
  - Integers above 2^30 bits, and powers above 2^29 bits, raise a `MemoryError`. So does `1 << 2**70`, where CPython raises an `OverflowError`.
  - The hash of NaN.
  - `type(list.__len__)` is `method_descriptor`, not `wrapper_descriptor`.
  - `x.__dict__` is a live `mappingproxy`, not a `dict`, and each read gives another one.
  - If a descriptor as `__eq__` raises an `AttributeError`, Kringel raises it, and CPython ignores it.
  - Nine letters whose case differs, because the Unicode tables of Rust are newer.
- [ ] **Step 3b: Remove outdated `# waits for:` lines** with `KRINGEL_STRICT_WAITS=1`, and make the strict rule the default again. During row 5, such a program may also succeed, so that parallel tasks do not have to edit each other's case files.
- [ ] **Step 3c: Run the random programs under AddressSanitizer,** with a collection at every place. In row 5, this found three uses of freed memory that Miri and all case programs had missed. `mise run asan` does it for the case programs, also in CI.
- [ ] **Step 4: Run** `python3.12 evidence/features.py`. Expected: every feature passes that needs no exceptions, generators or imports.
- [ ] **Step 5: Commit.**

### Task 18: Measurement and decision

- [ ] **Step 1: Run** `mise run measure --instructions` and look for a program above its limit.
- [ ] **Step 2: Optimize with Neon.** Each attempt has a written reason, one measurement and a record in `evidence/step-2-results.md`, including failures. Stop when every limit is met with 20% to spare, or after six attempts.
  Known candidates, in this order: free lists for objects up to 64 bytes (`malloc` and `free` are 56% of a small tuple and 72% of a small list), `f(*items)` without a tuple in between, the end of a `for` loop, the split of `execute_other`, and operators with a small constant.
- [ ] **Step 3: Run** `mise run measure`. The same build must pass three runs in a row.
- [ ] **Step 4: Write `evidence/step-2-results.md`** with the runs, the limits, the size of each crate, lines of code and what the result does not show.
- [ ] **Step 5: Neon reviews the finished step.** Fix what it finds, measure again if the runner changed, and commit.

## After this plan

If step 2 passes, step 3 gets its own plan and starts with the two points under [What step 3 must do first](2026-12-31-step-1-speed.md#what-step-3-must-do-first). `Raised` then gets a third form that holds a Python exception object.
