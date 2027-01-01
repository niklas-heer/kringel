class Manager:
    def __enter__(self):
        print("enter")
        return 42

    def __exit__(self, kind, error, trace):
        print("exit", kind, error, trace)

with Manager() as value:
    print("body", value)
# ---
# Lookup uses the type. The exit bound before entry survives a class change.
log = []

class Method:
    def __init__(self, name):
        self.name = name

    def __get__(self, obj, owner):
        log.append(("bind", self.name, obj is manager, owner is Manager))
        def call(*args):
            log.append(("call", self.name, args))
            if self.name == "enter":
                owner.__exit__ = None
                return "value"
        return call

class Base:
    __enter__ = Method("enter")
    __exit__ = Method("exit")

class Manager(Base):
    def __getattribute__(self, name):
        raise AssertionError(name)

class Target:
    def __setattr__(self, name, value):
        log.append(("assign", name, value))

def make():
    log.append("make")
    return manager

manager = Manager()
manager.__enter__ = manager.__exit__ = None
target = Target()
with make() as target.attr:
    log.append("body")
print(log)
# ---
class NoEnter:
    def __exit__(self, *args):
        print("unexpected exit")

class NoExit:
    def __enter__(self):
        print("unexpected entry")

for obj in (NoEnter(), NoExit(), 3):
    try:
        with obj:
            print("unexpected body")
    except TypeError as error:
        print(error)
# ---
# The outer manager handles failures in both binding and entry.
class Outer:
    def __enter__(self):
        print("outer")

    def __exit__(self, kind, error, trace):
        print(kind.__name__, error)
        return True

class Binding:
    def __get__(self, obj, owner):
        raise ValueError("bind")

class Inner:
    def __enter__(self):
        print("enter")
        raise LookupError("entry")

    __exit__ = Binding()

with Outer(), Inner():
    print("unexpected body")
Inner.__exit__ = lambda *args: print("unexpected exit")
with Outer(), Inner():
    print("unexpected body")
# ---
class Manager:
    def __enter__(self):
        return [1]

    def __exit__(self, kind, error, trace):
        print(kind.__name__, error, trace.tb_lineno)
        return True

def unpack():
    with Manager() as (x, y):
        print("unexpected body")
    try:
        print(x)
    except UnboundLocalError:
        print("not assigned")
unpack()
# ---
class Manager:
    def __init__(self, name, suppress):
        self.name = name
        self.suppress = suppress

    def __enter__(self):
        print("enter", self.name)
        return self.name

    def __exit__(self, kind, error, trace):
        print("exit", self.name, kind, error, trace is not None)
        return self.suppress

for suppress in (True, False):
    with Manager("outer", True) as name, Manager(name + "-inner", suppress):
        raise KeyError(7)
    print("done")
# ---
# A false exit result preserves the original traceback and exception identity.
class Problem(Exception):
    pass

class Manager:
    def __enter__(self):
        pass

    def __exit__(self, kind, error, trace):
        print(kind is Problem, error is problem, trace is error.__traceback__)
        print(trace.tb_lineno, trace.tb_next.tb_lineno, trace.tb_next.tb_next)
        try:
            raise
        except Problem as active:
            print(active is error)
        return []

def fail():
    raise problem

problem = Problem(42)
try:
    with Manager():
        fail()
except Problem as caught:
    print(caught is problem, caught.__traceback__.tb_lineno, caught.__context__)
# ---
# Exit or truth testing can replace the error. Neither calls exit again.
class Result:
    def __bool__(self):
        print("truth")
        raise RuntimeError("truth")

class Manager:
    def __enter__(self):
        pass

    def __exit__(self, kind, error, trace):
        print("exit", kind, error)
        if fail:
            raise TypeError("exit")
        return Result()

for fail in (False, True):
    for normal in (True, False):
        try:
            with Manager():
                if not normal:
                    raise ValueError("original")
        except Exception as error:
            print(type(error).__name__, error, repr(error.__context__))
# ---
# Calls with three None arguments ignore even a result with a failing truth test.
class Manager:
    def __enter__(self):
        return self

    def __exit__(self, *args):
        print("exit", args)
        return self

    def __bool__(self):
        raise AssertionError("unexpected truth test")

def result(i):
    print("result", i)
    return [i]

def run(stop):
    for i in range(4):
        try:
            with Manager(), Manager():
                if i == 0:
                    continue
                if i == stop:
                    break
                if i == 2:
                    return result(i)
                for j in range(2):
                    break
                print("body", i)
        finally:
            print("finally", i)
    return "end"

print(run(1), run(3))
# ---
# Suppressing the inner error restores the previous handled exception.
class Manager:
    @staticmethod
    def __enter__():
        return 12

    @classmethod
    def __exit__(cls, kind, error, trace):
        print(cls is Manager, kind.__name__, error)
        return 1

try:
    raise KeyError(1)
except KeyError as original:
    with Manager() as value:
        raise ValueError(value)
    try:
        raise
    except KeyError as restored:
        print(restored is original)
# ---
# An exit failure cancels a pending return even when the outer exit suppresses it.
class Outer:
    def __enter__(self):
        pass

    def __exit__(self, kind, error, trace):
        print(kind.__name__, error, trace.tb_lineno, trace.tb_next.tb_lineno)
        return True

class Inner:
    def __enter__(self):
        pass

    def __exit__(self, *args):
        print("inner", args)
        raise ArithmeticError("exit")

def run():
    with (
        Outer(),
        Inner(),
    ):
        return "cancelled"
    return "after"

print(run())
# ---
# A previous exception stays active in a normal exit, even with no body instructions.
class Manager:
    def __enter__(self):
        pass
    def __exit__(self, kind, value, tb):
        try:
            raise
        except BaseException as current:
            print(kind, value, tb, type(current).__name__)
        return True

with Manager():
    pass
try:
    raise LookupError("original")
except LookupError:
    with Manager():
        pass
# ---
# A failing assignment to a property runs the exit before the body starts.
class Target:
    @property
    def answer(self):
        return 0
    @answer.setter
    def answer(self, value):
        raise KeyError(value)
class Manager:
    def __enter__(self):
        return 23
    def __exit__(self, kind, error, tb):
        print(kind is KeyError, error.args, error.__traceback__ is tb)
        return True

target = Target()
with Manager() as target.answer:
    print("unexpected")
print(target.answer)
# ---
# Suppressing a failure inside finally must preserve the pending return.
class Manager:
    def __enter__(self):
        pass
    def __exit__(self, kind, error, tb):
        return kind is KeyError
def finish():
    try:
        return 41
    finally:
        with Manager():
            raise KeyError("temporary")
print(finish())
# ---
# Returning a capture runs the exit. A failing guard goes through the same manager.
events = []
class Manager:
    def __init__(self, value):
        self.value = value
    def __enter__(self):
        return self.value
    def __exit__(self, kind, value, tb):
        events.append(kind.__name__ if kind else "normal")
        return kind is ZeroDivisionError

def read(data):
    with Manager(data) as subject:
        match subject:
            case {"values": [first, *rest]} if 10 // first:
                return first, rest
            case _:
                return "miss"
    return "suppressed"

for data in ({"values": [2, 4]}, {"values": [0]}, {}):
    print(read(data))
print(events)
