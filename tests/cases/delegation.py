# Two delegates preserve a tuple as one return value.
def leaf():
    x = yield None
    return (3, x)

def middle():
    return (yield from leaf())

def outer():
    pair = yield from middle()
    yield pair

g = outer()
print(next(g), g.send(4), list(g))
# ---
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
# ---
# raises: ValueError
class Manager:
    def __enter__(self):
        return self

    def __exit__(self, kind, error, trace):
        print(kind.__name__, error.args, trace is not None)
        return False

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
# ---
# A forwarded throw can yield and can complete the delegate.
def leaf():
    try:
        yield 1
    except KeyError as e:
        print(e.args)
        try:
            yield None
        except ValueError:
            return (2, 3)

def middle():
    return (yield from leaf())

def outer():
    x = yield from middle()
    yield x

g = outer()
print(next(g), type(g.gi_yieldfrom).__name__)
print(g.throw(KeyError("key")))
print(g.throw(ValueError), g.gi_yieldfrom)
print(list(g))
# ---
# Close runs the innermost cleanup first, even when it returns.
def child():
    try:
        yield "start"
    except GeneratorExit:
        print("child")
        return 42

def wrap(g, name):
    try:
        yield from g
        print("unexpected")
    finally:
        print(name)

for explicit in [True, False]:
    g = wrap(wrap(child(), "middle"), "outer")
    print(next(g))
    if explicit:
        print(g.close())
    else:
        exc = GeneratorExit("original")
        try:
            g.throw(exc)
        except GeneratorExit as caught:
            print(exc is caught)
    print(g.gi_yieldfrom)
# ---
def child(fail):
    try:
        yield 1
    finally:
        if fail:
            raise ValueError("exit")
        yield 2

def outer(g):
    try:
        yield from g
    except Exception as e:
        print(type(e).__name__, e.args)

for fail in [True, False]:
    inner = child(fail)
    g = outer(inner)
    print(next(g), g.close(), inner.gi_suspended)
    inner.close()
# ---
# Advance an ordinary iterator by each method.
class Source:
    def __iter__(self):
        print("iter")
        return self
    def __next__(self):
        print("next")
        return None
    def send(self, value):
        if value == 4:
            raise StopIteration((value, 5))
        return value
    def throw(self, *args):
        print(args)
        raise StopIteration("caught")
    def close(self):
        print("close")

def g():
    pair = yield from Source()
    yield pair

it = g()
print(next(it), it.send(3), it.send(4), list(it))
it = g()
print(next(it), it.throw(KeyError), list(it))
it = g()
print(next(it), it.close())
# ---
# Missing throw injects the original exception. Missing send raises AttributeError.
def g():
    try:
        yield from [1, 2]
    except KeyError as e:
        yield e.args
    except AttributeError as e:
        yield type(e).__name__

it = g()
print(next(it), it.throw(KeyError("missing")), list(it))
it = g()
print(next(it), it.send(5), list(it))
print(list(g()))
# ---
class Broken:
    def __iter__(self):
        return self
    def __next__(self):
        return 1
    def send(self, x):
        raise KeyError("send")
    def throw(self, e):
        raise TypeError("throw")
    def close(self):
        raise ValueError("close")

def outer():
    try:
        yield from Broken()
    except Exception as e:
        print(type(e).__name__, e.args)

for method in ["send", "throw", "close"]:
    g = outer()
    print(next(g))
    try:
        if method == "send":
            g.send(1)
        elif method == "throw":
            g.throw(KeyError)
        else:
            g.close()
    except StopIteration:
        print("done")
    print(g.gi_yieldfrom)
# ---
# Failed advancement leaves the assignment target intact.
class Broken:
    def __iter__(self):
        return self
    def __next__(self):
        raise ValueError("next")

def parent():
    old = 7
    try:
        old = yield from Broken()
    except ValueError as e:
        yield old, e.args

print(list(parent()))
# ---
# raises: TypeError
def g():
    yield from 42
next(g())
# ---
# Lookup can fail before the delegator resumes. The next send still works.
class Lookup:
    def __iter__(self):
        return self
    def __next__(self):
        return 3
    @property
    def throw(self):
        raise KeyError("lookup")
    @property
    def send(self):
        raise ValueError("lookup")

def wrap(inner, name):
    try:
        yield from inner
    except Exception as e:
        print(name, e.args)

for nested in [False, True]:
    child = wrap(Lookup(), "child")
    it = wrap(child, "parent") if nested else child
    print(next(it))
    try:
        it.throw(ValueError)
    except Exception as e:
        print(type(e).__name__, e.args)
    print(child.gi_suspended, next(child))
    try:
        child.send(4)
    except StopIteration:
        print("done")
# ---
# A close lookup failure does not replace GeneratorExit.
class Source:
    def __iter__(self):
        return self
    def __next__(self):
        return 1
    @property
    def close(self):
        raise ValueError("lookup")

def parent():
    try:
        yield from Source()
    except GeneratorExit:
        print("exit")

it = parent()
print(next(it), it.close())
