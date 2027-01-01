# The first send starts the body, the second completes it.
def g(n=3):
    print("start")
    value = yield n
    return (value, n)

it = g()
print("created")
print(it.send(None))
try:
    it.send(7)
except StopIteration as e:
    print(e.args, e.value)
print(next(it, "done"))
# ---
# Unreachable yields still classify the scope. Nested scopes do not.
def empty():
    return 17
    yield

def outer():
    def inner():
        yield 1
        yield
    return inner, (lambda x: (yield x))

inner, other = outer()
print(list(inner()), list(other(3)))
it = empty()
print(type(it).__name__, iter(it) is it, it.__name__, it.__qualname__)
try:
    it.__next__()
except StopIteration as e:
    print(e.args, e.value)
try:
    next(it)
except StopIteration as e:
    print(e.args, e.value)
# ---
# A generator expression takes the first iterator immediately and captures cells.
class Source:
    def __iter__(self):
        print("iter")
        return iter([1, 2, 3])

def inner(x):
    print("inner", x)
    return range(x)

def outer():
    factor = 2
    it = ((last := factor * (x + y)) for x in Source() if x != 2 for y in inner(x))
    print("made")
    print(next(it), last)
    factor = 10
    print(list(it), last)
    return (lambda: i for i in range(3))

a, b, c = outer()
print(a(), b(), c())
print([(x := n) for n in (k for k in range(2))], x)
print(list((z := n) for n in range(4)), z)
# ---
# Assignment and binding happen before first resume.
class C:
    def g(self, n=3, *rest, x=1, **more):
        print("entered")
        yield n, rest, x, more
    @property
    def a(self):
        yield self
    @a.setter
    def a(self, value):
        yield value
        print("unreachable")

c = C()
bound = c.g
items = [bound(), c.g(n=4), c.g(*[5, 6], **{"x": 7, "y": 8})]
print("ready")
for it in items:
    print(list(it))
print([list(it) for it in map(bound, [1, 2])])
def read_write(c):
    saved = c
    c.a = 3
    return saved is c, next(c.a) is c

print(read_write(c), read_write(c))
class Bad:
    def __init__(self):
        yield
try:
    Bad()
except TypeError as e:
    print(e)
try:
    bound(1, n=2)
except TypeError:
    print("bind error")
# ---
# A handler stays active across a yield and across direct loop iteration.
def g():
    try:
        raise ValueError(5)
    except ValueError as saved:
        yield saved
        raise

it = g()
exc = next(it)
try:
    for obj in it:
        print("unexpected")
except ValueError as e:
    print(e is exc, e.args)
try:
    raise KeyError(9)
except KeyError as current:
    it = g()
    inner = next(it)
    print(inner.__context__ is current)
    it.close()
    try:
        raise
    except KeyError as e:
        print(e is current)
# ---
# Throw into a protected yield by instance, class and legacy arguments.
def g():
    while True:
        try:
            yield "ready"
        except ValueError as e:
            yield e
        finally:
            print("finally")

it = g()
print(next(it))
exc = ValueError(1)
print(it.throw(exc) is exc)
print(next(it), it.throw(ValueError).args)
print(next(it), it.throw(ValueError, ("x", 3), None).args)
print(next(it), it.throw(Exception, exc) is exc)
print(it.close(), it.close(), next(it, "done"))
try:
    it.throw(exc)
except ValueError as e:
    print(e is exc)
# ---
# Throw at the definition line. Invalid throws leave a new generator usable.
def g():
    try:
        yield 1
    except BaseException:
        print("caught")

it = g()
for args in [(1,), (ValueError(2), 3), (ValueError, None, 4)]:
    try:
        it.throw(*args)
    except TypeError as e:
        print(e)
try:
    it.send("bad")
except TypeError as e:
    print(e)
exc = StopIteration(4)
try:
    it.throw(exc)
except StopIteration as e:
    print(e is exc, e.args, e.__traceback__.tb_next.tb_lineno)
print(next(it, "done"))
it = g()
print(it.close(), next(it, "done"))
# ---
# Re-entering does not disturb the running frame.
def callback():
    for method, args in [(next, (it,)), (it.throw, (ValueError,)), (it.close, ())]:
        try:
            method(*args)
        except ValueError as e:
            print(e, it.gi_running)

def g():
    callback()
    yield 1
    yield 2

it = g()
print(it.gi_running, it.gi_suspended)
print(next(it), it.gi_running, it.gi_suspended)
print(list(it), it.gi_suspended)
# ---
# A yield during close leaves the frame suspended.
def g():
    try:
        yield "start"
    except GeneratorExit:
        yield "ignored"
        yield "kept"
    finally:
        print("end")

it = g()
print(next(it))
try:
    it.close()
except RuntimeError as e:
    print(e)
print(next(it), it.close())
# ---
# StopIteration that escapes is the cause of RuntimeError.
def g():
    yield 1
    raise exc

exc = StopIteration(7)
try:
    for item in g():
        print(item)
except RuntimeError as e:
    print(e, e.__cause__ is exc, e.__context__ is exc)
it = g()
print(next(it))
try:
    it.throw(exc)
except RuntimeError as e:
    print(e, e.__cause__ is exc)
print(next(it, "done"))
# ---
# Explicit exhaustion through next and forwarding iterators keeps the whole exception.
class End(StopIteration):
    pass
class It:
    def __iter__(self):
        return self
    def __next__(self):
        raise exc

def stop(x):
    raise exc

for it in [It(), map(stop, [1]), map(str, It()), filter(bool, It()), enumerate(It()), zip(It())]:
    exc = End(33, "more")
    try:
        next(it)
    except StopIteration as e:
        tb = e.__traceback__
        print(e is exc, e.value, e.args, tb.tb_lineno, tb.tb_next.tb_lineno)
    print(next(it, "done"))
try:
    next(map(stop, [1]))
except StopIteration as e:
    print(e is exc, e.value, e.args)
# ---
# A pending return and a pending exception survive a yield in finally.
def g(fail):
    try:
        if fail:
            raise ValueError(9)
        return ("a", 3)
    finally:
        yield "cleanup"

for fail in (True, False):
    it = g(fail)
    print(next(it))
    try:
        next(it)
    except Exception as e:
        print(type(e).__name__, e.args)
# ---
# Each consumer can collect between items.
def g(n):
    for i in range(n):
        yield [i]

a, b, c = g(3)
print(a, b, c)
a, *b, c = g(4)
print(a, b, c)
print(sorted(g(4), reverse=True))
print(sum(x[0] for x in g(6)))
print(list(map(lambda x, y: (x, y), g(3), filter(bool, g(4)))))
print(dict((i, [i]) for i in range(3)))
print(list(zip(g(2), g(2))))
# ---
# raises: TypeError
# Invalid first iterable fails when the generator expression is created.
it = (x for x in 3)
# ---
# Throw restores the generator's active exception before setting context.
def g():
    try:
        raise LookupError("inner")
    except LookupError as inner:
        try:
            yield
        except BaseException as e:
            print(type(e).__name__, e.__context__ is inner)

for closing in [True, False]:
    it = g()
    next(it)
    try:
        raise OSError("outer")
    except OSError:
        try:
            if closing:
                it.close()
            else:
                it.throw(KeyError)
        except StopIteration:
            pass
# ---
# A generator can complete with a single tuple argument through map.
def g():
    if False:
        yield
    return (3, 5)
try:
    next(map(str, g()))
except StopIteration as e:
    print(e.args, e.value)
# ---
# A descriptor can run Python during iteration, even with overlapping inputs.
class Next:
    def __get__(self, obj, cls):
        def step():
            return next(obj.items)
        return step
class Sequence:
    __next__ = Next()
    def __init__(self):
        self.items = ([k] for k in range(3))
    def __iter__(self):
        return self

a, b, c = Sequence()
print(a, b, c, list(Sequence()))
print(dict((k for k in [x, [x]]) for x in range(3)))
# ---
# Legacy throw reuses the supplied instance and traceback.
def g():
    try:
        yield
    except LookupError as caught:
        print(caught is value, caught.__traceback__.tb_next is original)

it = g()
next(it)
try:
    raise ValueError(2)
except ValueError as saved:
    original = saved.__traceback__
value = KeyError("test")
try:
    it.throw(LookupError, value, original)
except StopIteration as e:
    print(e.args)
# ---
# The class namespace supplies only the outer iterable.
n = 9
class C:
    n = 2
    items = (n * x for x in range(n))
print(list(C.items))
def f():
    x = 10
    it = ((x, y) for y in range(2))
    x = 30
    return it
print(list(f()))
# ---
# The loader must still see that the first argument of super lives in a cell.
class Base:
    def label(self):
        return "base"

class Derived(Base):
    def generate(self):
        capture = lambda: self
        yield capture() is self
        yield super().label()

print(list(Derived().generate()))
# ---
# Loop control crosses two exits in the reverse order of entry.
events = []
class Manager:
    def __init__(self, label):
        self.label = label
    def __enter__(self):
        events.append(("enter", self.label))
        return self
    def __exit__(self, kind, value, tb):
        events.append(("exit", self.label, kind is None))

for number in range(4):
    with Manager(number), Manager("inner"):
        if number == 0:
            continue
        if number == 1:
            break
print(events)
# ---
# Closing a suspended generator runs the manager inside its active handler.
class Manager:
    def __init__(self, fail):
        self.fail = fail
    def __enter__(self):
        return 12
    def __exit__(self, kind, value, tb):
        print(kind is GeneratorExit, value.__traceback__ is tb)
        if self.fail:
            raise RuntimeError("exit")
def work(fail):
    try:
        raise KeyError(3)
    except KeyError:
        with Manager(fail) as number:
            yield number

for fail in (False, True):
    job = work(fail)
    print(next(job))
    try:
        print(job.close())
    except RuntimeError as error:
        print(error.args, type(error.__context__).__name__)
    print(next(job, "closed"))
# ---
# A generator inside a mapping pattern keeps the subject alive across a guard.
def parse(data):
    match data:
        case {"name": name, "items": [first, *rest]} if (yield name):
            yield first
            yield rest
        case _:
            yield "other"

for choice in (True, False):
    g = parse({"name": "day", "items": [3, 5, 7]})
    print(next(g), g.send(choice), list(g))
# ---
# A throw before entry reports the first decorator line, even with multiple decorators.
def decorate(f):
    return f
@decorate
@decorate
def gen():
    yield 1
@decorate
async def job():
    return 2
for task in (gen(), job()):
    try:
        task.throw(ValueError())
    except ValueError as error:
        print(error.__traceback__.tb_next.tb_lineno)
