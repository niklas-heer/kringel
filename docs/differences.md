# Differences from CPython

Kringel follows CPython 3.12. If it does not support something yet, it stops with the message "... is not supported yet". This page lists the other cases: programs that run in both engines and behave differently. We know these differences and accept them.

[Random programs](../scripts/compare_random.py) search for more of them. If you find one that is not on this page, it is a bug. The known bugs are in the list `OPEN` in [errors.py](../scripts/random_programs/errors.py).

The random programs do not compare source lines and marks in tracebacks, suggestions, the text of a `SyntaxError`, warnings and the order of a `set`.

## Numbers and text

| What | CPython | Kringel | Reason |
|---|---|---|---|
| Integers with more than 2^30 bits | as long as the memory is enough | `MemoryError` | A short program must not take all memory. |
| `1 << 2**70` | `OverflowError` | `MemoryError` | The same check finds both mistakes. |
| `nan` from two calculations | two objects, so `x in {y}` is false and the hashes differ | one value, so `x in {y}` is true | A float is stored without an object. |
| `"%s %s" % (x, y)` with a fixed text | works like `f"{x!s} {y!s}"`: turns `x` into text before it reads `y`, and calls `__str__` of a result whose class is a subclass of `str` | reads `x` and `y` first and takes the result as it is, as CPython does if the text is in a variable | You only see it if a `__str__` or `__repr__` has side effects. |
| `chr(0xD800)`, half of a surrogate pair | a string with one character | "not supported" | Kringel stores strings as UTF-8, which has no such characters. |
| `upper`, `isalpha` and similar methods | tables of Unicode 15.0 | newer tables | They come with the Rust compiler. Only letters that are newer than Unicode 15.0 differ. |

## Comparing and hashing

| What | CPython | Kringel | Reason |
|---|---|---|---|
| `[a] < [b]`, if `a < b` returns something other than a boolean | returns that object | returns `True` or `False` | Only few programs need the object, and the code is smaller. This also applies to tuples. |
| Hash of a string | changes with every start | always the same | Programs start faster and give the same result each time. Do not use it against attackers who can choose the keys. |
| A key with a negative hash | can call `__eq__` up to 13 times for one other key | calls it once | The tables search in another order. |
| Copying a `dict` that once had more keys, with `{**d}` or `dict(d)` | can call `__eq__` of the keys again | never does | The keys are known to be different. |
| A key whose hash changes while it is in a `dict` or `set` | is sometimes still found | is not found | CPython can pass the old place by chance. |
| `__eq__` of a key calls `clear()` of the same `dict`, while another key is added | 3.11 and 3.12 can lose the new key | keeps it, like 3.13 | This is a mistake in CPython that 3.13 no longer has. |
| A comparison, `repr`, `hash` or `iter`, if the special method is a descriptor whose `__get__` raises an error | ignores the error and goes on as if the method did not exist | raises the error | An error should not get lost. |
| `f(**x)`, if `keys` or `__getitem__` of `x` raises a `KeyError` | raises `TypeError: f() got multiple values for keyword argument` | raises the `KeyError` | The message of CPython names the wrong cause. |
| Sorting, if `__lt__` returns `NotImplemented` | calls `__lt__` twice before it asks the other side | calls it once | The second call gives the same answer. |
| Sorting lists of 64 or more items | | sometimes asks for other comparisons | The result is the same if the comparisons make sense. With `nan`, it can have another order. |

## Collections

| What | CPython | Kringel | Reason |
|---|---|---|---|
| Order of a `set`, also in its text and in `pop` | by hash | by the time of adding | Python promises no order. Kringel uses the same table for both types. |
| A loop removes an item of a `set` and adds it again | usually goes on | can raise `RuntimeError: Set changed during iteration` | The items have moved, and the loop could miss one. |
| A loop over a `dict` replaces keys with `popitem` or `del` | sometimes goes on | raises `RuntimeError: dictionary keys changed during iteration` | as above |
| `x[key] = y` and `del x[key]`, if `x` is a `tuple`, `str`, `bytes`, `range`, `set`, a view of a `dict` or an object of a Python class without this operation | calls `__index__` of the key first. So `del A()[2**70]` raises `IndexError` | raises the `TypeError` at once | The program makes a mistake in both. For other types, such as `5[key] = 2`, both do the same. |
| `__length_hint__` of a Python class | `list(x)` and others call it | nobody calls it | It only helps to reserve memory. |
| Two empty tuples | one object | can be two objects | You only see it with `is` and `id`. |

## Objects and classes

| What | CPython | Kringel | Reason |
|---|---|---|---|
| `x.__dict__` and `vars(x)` of an object | a `dict` that changes the object | a `mappingproxy` that shows it | Objects have no dictionary inside. Use `setattr` to change one. |
| `type(list.__len__)` | `wrapper_descriptor` | `method_descriptor` | There is only one kind of method in Rust. |
| A function supplied by a native module | `builtin_function_or_method` | `rust_function` for a Rust callback | A Rust closure owns its state. Calling the same mutable closure while it is active raises `RuntimeError`. |
| `type(iter("a"))` | `str_ascii_iterator` | `str_iterator` | There is one iterator for all strings. |
| `x.__dir__()` of a built-in type | another order | | `dir(x)` sorts the names, so it is the same. |
| A class that nobody uses any more | goes away | stays until the engine ends | A class is small, and instructions remember where its attributes are. |
| `super.__new__(super)` | an empty `super` object, which `__init__` fills | does the same as `super()`, so it raises `RuntimeError` outside of a method | Only `super(...)` itself is useful, and it is faster in one step. |

## Generator cleanup

CPython often closes a suspended generator as soon as the last reference disappears. Kringel can wait until garbage collection or `Engine::close`. Call `g.close()` if the timing matters, for example to leave a `with` block before the next statement.

A Rust handle keeps the generator reachable until the last clone drops. A host can then call `Engine::collect` to run pending cleanup. This returns the first cleanup failure to Rust. Automatic collection reports cleanup errors on standard error.

At shutdown, Kringel closes suspended generators even if a global still holds them. It closes the outer generator first so that a `yield from` can catch errors from the child. If the running program has reached its recursion limit, Kringel defers queued cleanup until a frame is available. If cleanup keeps creating more suspended generators, Kringel stops after 16 rounds and reports an error.

A host stop request skips cleanup so that a Python `finally` block cannot prevent a stop. If a Python exception is already pending, the host receives its type, traceback and exception chain. Kringel reads stored text directly and uses `<exception formatting stopped>` when it cannot produce a message without calling Python.

## Error messages

The class of an error and its message are the same in both, except for the cases on this page. These parts differ:

| What | CPython | Kringel | Reason |
|---|---|---|---|
| Traceback | shows each source line and marks a part of it with `^^^^` | shows only the file, the line number and the function | A compiled file does not contain the source. |
| Suggestions | `NameError: name 'lenght' is not defined. Did you mean: 'length'?` | the same without "Did you mean" | They are not needed to understand the error, and they need more code. |
| Text of a `SyntaxError` | for `print "a"`: "Missing parentheses in call to 'print'. Did you mean print(...)?" | "Simple statements must be separated by newlines or semicolons" | Kringel uses another parser. Both refuse the same programs. |
| `SyntaxWarning`, for example for `x is 1` | is shown | is not shown | Kringel has no warnings yet. |

## Limits

| What | CPython | Kringel | Reason |
|---|---|---|---|
| `repr`, `==` or `hash` of a list with thousands of others inside each other | works up to 10,000 levels or more | `RecursionError`, in a release build after about 3,600 levels | Kringel must not run out of stack inside another program. |
| Nested calls through built-in functions, such as `__repr__` inside `repr` | counts them in its own way | can reach the limit earlier or later | The limit for plain calls of functions is 1,000 in both. |
| One object of more than 4 GiB | possible | `MemoryError` | Lengths fit into 32 bits, and a typing mistake cannot freeze the computer. |
| Creating classes repeatedly | unused classes can be collected | `MemoryError` after 65,536 types, including built-ins | Each class gets a 16-bit identifier for the life of the engine. Running the same class statement again creates another class. |
| `repr` or `hash` of a long collection whose items create garbage | frees it at once | frees it at the end | The garbage collector cannot run in the middle. |

## Dynamic compilation

The Rust host chooses whether to include the compiler. Without it, calling `eval`, `exec` or `compile` raises `RuntimeError`. Programs can still assign those names.

With the compiler, `compile` accepts the `eval` and `exec` modes. Interactive `single` mode, nonzero flags and optimization levels above zero are unsupported. Source bytes must be UTF-8. Kringel creates code objects for expressions and statement suites. It does not expose a function's code object or accept closure cells through `exec`.

Each new source compilation creates a new program. The engine retains linked instructions and their globals until you drop it. For repeated work, compile once and reuse the code object with the same globals. You can pass different locals on every call.
