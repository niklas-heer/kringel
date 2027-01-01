# A custom awaitable yields twice and returns a value through nested awaits.
class Pause:
    def __await__(self):
        x = yield "start"
        y = yield None
        return x, y

def decorate(f):
    print("decorate")
    return f

@decorate
async def inner(n=7):
    pair = await Pause()
    return pair, n

async def outer():
    return await inner(n=8)

c = outer()
print(type(c).__name__, c.__name__, c.cr_running, c.cr_suspended, c.cr_await)
print(c.send(None), c.cr_suspended, type(c.cr_await).__name__)
print(c.send(2))
try:
    c.send(3)
except StopIteration as e:
    print(e.args, e.value)
print(c.cr_await, c.cr_suspended)
for action in [c.send, c.throw]:
    try:
        action(ValueError)
    except RuntimeError as e:
        print(e.args)
print(c.close())
# ---
# The await wrapper is an iterator and forwards send, throw and close.
class Pause:
    def __await__(self):
        try:
            yield 1
        except KeyError:
            return 42
        finally:
            print("cleanup")

async def task():
    return await Pause()

for close in [True, False]:
    c = task()
    it = c.__await__()
    print(type(it).__name__, iter(it) is it, next(it))
    try:
        if close:
            it.close()
        else:
            it.throw(KeyError)
    except StopIteration as e:
        print(e.value)
    try:
        next(it)
    except RuntimeError as e:
        print(e.args)
# ---
class Pause:
    def __init__(self, value):
        self.value = value
    def __await__(self):
        return (yield self.value)

class Manager:
    async def __aenter__(self):
        return await Pause("enter")
    async def __aexit__(self, kind, error, trace):
        print(kind, trace is not None)
        result = await Pause("exit")
        if error is not None:
            try:
                raise
            except ValueError as e:
                print(e is error, e.args)
        return result

async def run(fail):
    async with Manager() as value:
        print("body", value)
        if fail:
            raise ValueError("first")
        return 12
    return 17

for fail, suppress in [(False, False), (True, True), (True, False)]:
    c = run(fail)
    print(c.send(None), c.send(3))
    try:
        c.send(suppress)
    except (StopIteration, ValueError) as e:
        print(type(e).__name__, e.args)
# ---
class Pause:
    def __await__(self):
        yield "ready"

async def inner():
    try:
        await Pause()
    finally:
        print("closed")

async def outer(c):
    await c

c = inner()
x = outer(c)
print(x.send(None))
try:
    outer(c).send(None)
except RuntimeError as e:
    print(e.args)
print(x.close())
# ---
async def f():
    return 3

def g(c):
    yield from c

c = f()
for action in [iter, next, lambda c: next(g(c)), lambda c: c.send(3)]:
    try:
        action(c)
    except TypeError as e:
        print(e.args)
print(c.close())
# ---
class Invalid:
    def __await__(self):
        return []

class Nested:
    def __await__(self):
        return c

async def run(obj):
    await obj

c = run(1)
for obj in [[], Invalid(), Nested()]:
    try:
        run(obj).send(None)
    except TypeError as e:
        print(e.args)
c.close()
# ---
async def broken():
    raise StopIteration(4)

try:
    broken().send(None)
except RuntimeError as e:
    print(e.args, e.__cause__.value, e.__context__ is e.__cause__)
# ---
# raises: TypeError
async def run():
    async with object():
        print("unexpected")

run().send(None)
# ---
# Failure of a later entry invokes the first exit once, with the original error.
class Manager:
    def __init__(self, value):
        self.value = value
    async def __aenter__(self):
        print("enter", self.value)
        if self.value == 2:
            raise ValueError("second")
        return self.value
    async def __aexit__(self, kind, error, trace):
        print("exit", self.value, error.args)
        raise KeyError("exit")

async def run():
    async with Manager(1), Manager(2):
        print("unexpected")

try:
    run().send(None)
except KeyError as e:
    print(e.args, e.__context__.args)
# ---
# A handled exception stays active through repeated suspension.
class Pause:
    def __await__(self):
        yield "pause"

async def run():
    try:
        raise KeyError("original")
    except KeyError:
        await Pause()
        await Pause()
        raise

c = run()
print(c.send(None), c.send(None))
try:
    c.send(None)
except KeyError as e:
    print(e.args)
# ---
# A native coroutine can return immediately through a wrapper.
async def one():
    return 1

def wrap(c):
    return (yield from c.__await__())

try:
    next(wrap(one()))
except StopIteration as e:
    print(e.value)
# ---
# The error for a bad return value identifies which method a manager must fix.
class Entry:
    def __aenter__(self):
        return 12
    async def __aexit__(self, *args):
        pass
class Exit:
    async def __aenter__(self):
        return 12
    def __aexit__(self, *args):
        return None

async def run(manager, fail):
    async with manager as value:
        if fail:
            raise ValueError(value)
        return value

for obj in (Entry(), Exit()):
    for fail in (True, False):
        try:
            run(obj, fail).send(None)
        except TypeError as error:
            print(error, type(error.__context__).__name__)
# ---
# An exception raised by __await__ is distinct from failure to provide the method.
class Bad:
    def __await__(self):
        raise KeyError(3)
class Invalid:
    def __await__(self):
        return 42
class Manager:
    def __init__(self, obj):
        self.obj = obj
    def __aenter__(self):
        return self.obj
    async def __aexit__(self, *args):
        pass

async def run(obj):
    async with Manager(obj):
        print("unexpected")
for obj in (Bad(), Invalid()):
    try:
        run(obj).send(None)
    except Exception as error:
        print(type(error).__name__, error.args, type(error.__cause__).__name__, type(error.__context__).__name__)
