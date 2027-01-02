# Case programs

Each file holds small programs with `# ---` between them. The test `cases` runs every program in CPython 3.12 and in Kringel, and compares the output and the error. Nobody writes the expected output by hand.

```sh
cargo test -p kringel-cli --test cases
```

Every program runs a second time with a garbage collection at every possible place. This finds values that the collector does not know about.

## Comments with a meaning

- `# raises: TypeError`: the program ends with this error.
- `# type only`: the message of the error can be different.
- `# waits for: name`: Kringel does not support `name` yet and must stop there. When it works, the test fails until you remove the line.

## What the programs cover

The [prototype design](../../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md) lists what Kringel must support. This table names one example for normal use, one for an edge case and one for an error. Search for the text in the file to find the program. There are many more programs for each row.

Successful imports need a module registered by the host. The [VM tests](../../crates/kringel-vm/src/tests/modules.rs) check registered values, repeated imports, child modules and isolation between engines. The Python cases use missing names so the same programs run in CPython without any installed packages.

| Part | Normal | Edge | Error |
|---|---|---|---|
| `eval` | dynamic.py `eval(code, {'value': n})` | dynamic.py `eval('x + extra')` after a yield | dynamic.py `eval('1', [])` |
| `exec` | dynamic.py `exec(body, g, local)` | dynamic.py `class Scope` supplies the locals | dynamic.py `exec('pass', {}, 1)` |
| `compile` | dynamic.py `'twice.py'` | dynamic.py `'calc.py'` with a docstring and a global assignment | dynamic.py `except SyntaxError as exc` |
| Generators | generators.py `The first send starts the body` | generators.py `A handler stays active across a yield` | generators.py `A yield during close` |
| Generator expressions | generators.py `A generator expression takes the first iterator` | generators.py `The class namespace supplies only the outer iterable` | generators.py `Invalid first iterable` |
| Context managers | context_managers.py `with Manager() as value` | context_managers.py `Lookup uses the type` | context_managers.py `An exit failure cancels a pending return` |
| Pattern matching | patterns.py `match subject()` | patterns.py `A false guard keeps its captures` | patterns.py `C.__match_args__ = (3,)` |
| Delegation | delegation.py `Two delegates preserve a tuple` | delegation.py `A forwarded throw can yield` | delegation.py `Missing throw injects the original exception` |
| Coroutines | coroutines.py `A custom awaitable yields twice` | coroutines.py `A handled exception stays active` | coroutines.py `async def broken()` |
| Async context managers | coroutines.py `async def run(fail)` | coroutines.py `Failure of a later entry` | coroutines.py `The error for a bad return value` |
| Imports | imports.py `except ImportError as error` | imports.py `The import failure stays active` | imports.py `from kringel_missing_module import path` |
| Exception objects | exceptions: `ZeroDivisionError('x')` | exceptions: `class Combination(ValueError, TypeError)` | exceptions: `class BrokenKey` |
| Exception handling | handlers: `Two handlers, else and finally` | handlers: `The pending error survives inner handlers` | handlers: `Invalid raises` |
| Type hints | annotations: `Built-in subscriptions and argument tuples` | annotations: `The first matching member wins` | annotations: `isinstance(1, list[str] \| int)` |
| Functions with every kind of argument | calls: `Every kind of parameter, filled in every way` | calls: `A positional-only name can come again as a keyword` | calls: `Too many arguments and a keyword-only one` |
| Closures | calls: `Closures share the variable and not its value` | calls: `Every run in a loop has its own variable` | calls: `A free variable that was deleted` |
| Decorators | calls: `A decorator with arguments` | calls: `Decorators come before the default values` | calls: `A variable keeps its value if its decorator fails` |
| Lambdas | calls: `lambda with default values and stars` | calls: `A lambda can capture the variables of a comprehension` | calls: `A lambda in a message` |
| Classes, also with several bases | plain_classes: `The order of the bases with a diamond` | plain_classes: `A class changes while its method runs` | plain_classes: `Bases without a common order` |
| `super()` | classes: `` `super` follows the order of the object, not of the class `` | classes: `` `super` in nested functions and comprehensions `` | classes: `` `self` in a cell, assigned again, or with another name `` |
| Properties | descriptors: `A property with all three functions, through decorators` | descriptors: `` `__getattr__` runs for an AttributeError from a property `` | descriptors: `A property without a setter, with its name` |
| Descriptors | descriptors: `Every kind of descriptor against an attribute of the instance` | descriptors: `` `__get__` in an instance of the descriptor does not count `` | descriptors: `A class method of something that is no descriptor` |
| Metaclasses | metaclasses: `A metaclass sees and changes the class` | metaclasses: `The most special metaclass wins` | metaclasses: `` If a metaclass drops `__classcell__`, there is an error `` |
| Subclasses of built-in types | subclasses: `A subclass of each built-in type` | subclasses: `Exact types stay exact` | subclasses: `` Arguments that `object` does not want `` |
| Comprehensions | calls: `Several for and if` | calls: `A comprehension in a class body does not see the class` | calls: `The target of a comprehension with the wrong number of items` |
| Unpacking | statements: `A star takes the items that are left as a list` | statements: `Unpacking a variable to itself` | statements: `An iterable with too few items has its own message` |
| Slicing | expressions: `Slices of everything` | lists: `` `__index__` can change the list. The length after that counts `` | lists: `x[::0]` |
| f-strings | expressions: `An f-string converts and formats its values` | expressions: `Text with a format that comes from a part` | expressions: `` `__format__` must return a string `` |
| `format` | formatting: `Fields by position` | formatting: `Nested specifications` | formatting: `Mistakes in a format` |
| `%` with a string | formatting: `` `%` with one value, a tuple and nothing `` | formatting: `` `%` asks the values for their numbers and texts `` | formatting: `` Mistakes with `%` `` |
| Loops and the rest of the statements | statements: `A loop over every kind of iterable` | statements: `` `else` runs only if the loop did not end with `break` `` | statements: `` `del` of a missing global name fails `` |
| `int` and `bool` | numbers: `Division of large integers rounds once` | expressions: `Integers around the borders of their short form` | expressions: `An integer floor division by zero` |
| `float` | numbers: `Arithmetic of floats, also with integers and booleans` | numbers: `Floats and large integers compare exactly` | expressions: `A float division by zero` |
| `str` | strings: `` `split` with a separator keeps empty parts `` | strings: `` `find` and its relatives count characters, not bytes `` | strings: `` `index` needs the part to be there `` |
| `bytes` | bytes: `bytes() of every kind of value` | bytes: `bytes() of a long iterator` | bytes: `` CPython replaces a `TypeError` of `__iter__` `` |
| Text as UTF-8, ASCII and Latin-1 | strings: `` `encode` turns text into bytes `` | strings: `` The error handler `backslashreplace` `` | strings: `` Wrong arguments of `encode` `` |
| `list` | lists: `` `extend` with all kinds of iterables `` | lists: `The list is empty while it is sorted` | lists: `.remove(` |
| `tuple` | tuples: `` `count` and `index` `` | tuples: `A tuple can contain itself through a list` | tuples: `.index(` |
| `dict` | dicts: `All ways to create a dictionary` | dicts: `` `__eq__` that clears the dictionary during a lookup `` | dicts: `` `update` notices a change of the other dictionary `` |
| `set` and `frozenset` | sets: `All ways to create a set` | sets: `` `&=` replaces the table while a lookup runs `` | sets: `The operators need two sets` |
| `range` | ranges: `Slices of a range are ranges` | ranges: `Equal ranges have the same hash, and it is that of CPython` | ranges: `.index(` |
| Built-in functions | builtins: `` `max` uses only `>` and `min` only `<` `` | builtins: `The separator comes before the next argument runs any code` | builtins: `` Only an `AttributeError` counts as a missing attribute `` |

Every method of the built-in types that the design asks for, and every built-in function, has at least one program for normal use and one for an error. Errors of methods that do not fit elsewhere are in `methods.py`. Longer programs that use many parts together, as everyday code does, are in `everyday.py`.

## Calls between Rust and Python

The [Rust tests](../../crates/kringel/tests) cover operations that require a host. The [VM tests](../../crates/kringel-vm/tests/engine.rs) use [stored programs](../../crates/kringel-vm/tests/programs/mod.rs) to check handles, suspension and interrupted cleanup without the compiler.

| Part | Normal | Edge | Error |
|---|---|---|---|
| Host calls | calls.rs passes arguments and reads results | calls.rs calls descriptors | calls.rs reports the path to a bad nested result |
| Handles | embed.rs calls a retained function | engine.rs drops the last generator handle on another thread | embed.rs rejects a handle from another engine |
| Callbacks | callbacks.rs binds positional and keyword arguments | callbacks.rs propagates a nested exception from a stored program | callbacks.rs rejects duplicate parameter names |
| Modules | modules.rs registers a module | modules.rs resumes a generator after a namespace change | modules.rs rejects a duplicate registration |
| Linked programs | modules.rs runs a body twice | engine.rs shares a slot between clones | modules.rs fills the last slot during a nested call |
| Step limit | limits.rs converts a list within budget | limits.rs counts each entry in a Rust callback result | limits.rs rejects the first instruction with a zero budget |
| Memory limit | limits.rs runs a module within budget | limits.rs frees space and retries | limits.rs rejects a budget too small for setup |
| Cleanup | engine.rs closes a suspended generator | engine.rs moves the engine to another thread before cleanup | engine.rs interrupts a loop in a finalizer |
