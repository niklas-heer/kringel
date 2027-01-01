# raises: ModuleNotFoundError
import kringel_missing_module
# ---
# raises: ModuleNotFoundError
from kringel_missing_module import path
# ---
try:
    import kringel_missing_module.child as item
except ImportError as error:
    print(type(error).__name__, error.name, error.path, error.msg, error.args)
# ---
name = "outer"
def f():
    try:
        from kringel_missing_module import x as name, y
    except ModuleNotFoundError:
        print("missing")
    return name

try:
    f()
except UnboundLocalError:
    print(name)
# ---
try:
    import kringel_missing_module, another_missing_module as item
except ModuleNotFoundError as error:
    print(error.name)
# ---
# The import failure stays active while both sides of yield from suspend.
def lookup():
    try:
        from kringel_missing_tools import run
    except ModuleNotFoundError as error:
        yield type(error).__name__
        try:
            raise
        except ModuleNotFoundError as again:
            return (again is error, 42)

def wrapper():
    match (yield from lookup()):
        case (True, value):
            yield value
        case _:
            yield "lost"

print(list(wrapper()))
# ---
# An async exit can pause before suppressing an import error.
class Pause:
    def __init__(self, value):
        self.value = value
    def __await__(self):
        return (yield self.value)

class Manager:
    async def __aenter__(self):
        return await Pause("enter")
    async def __aexit__(self, kind, value, tb):
        answer = await Pause(("exit", kind is ModuleNotFoundError, tb is not None))
        try:
            raise
        except ModuleNotFoundError as again:
            print(again is value)
        return answer

async def run():
    async with Manager() as item:
        print(item)
        import kringel_missing_tools
    return "suppressed"

for suppress in (True, False):
    task = run()
    print(task.send(None))
    print(task.send(12))
    try:
        task.send(suppress)
    except StopIteration as result:
        print(result.value)
    except ModuleNotFoundError:
        print("escaped")
# ---
# Suspending inside a guard keeps the captured values and active error.
class Decision:
    def __await__(self):
        return (yield "decide")

async def check():
    try:
        import kringel_missing_tools
    except ModuleNotFoundError as problem:
        match {"payload": [2, 4], "error": problem}:
            case {"payload": [x, y], "error": error} if await Decision():
                return x + y, error is problem
            case _:
                raise

for value in (True, False):
    task = check()
    print(task.send(None))
    try:
        task.send(value)
    except StopIteration as result:
        print(result.value)
    except ModuleNotFoundError:
        print("still active")
