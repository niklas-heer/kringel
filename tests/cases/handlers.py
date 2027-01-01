# Two handlers, else and finally.
for value in (0, 1, 2):
    try:
        if value == 0:
            raise ValueError("zero")
        if value == 1:
            raise KeyError("one")
    except KeyError as error:
        print("key", error.args)
    except ValueError as error:
        print("value", error.args)
    else:
        print("ok", value)
    finally:
        print("done", value)
# ---
# Each explicit raise of the same instance adds a location.
class Problem(BaseException):
    pass


problem = Problem(17)
problem.detail = []
for i in range(2):
    try:
        try:
            raise problem
        except Problem as caught:
            caught.detail.append(i)
            raise
    except BaseException as again:
        print(again is problem, again.detail, again.args)
        tb = again.__traceback__
        while tb:
            print(tb.tb_lineno)
            tb = tb.tb_next
# ---
# The callback grows the stack before the handler uses a cached property.
class View:
    @property
    def answer(self):
        return 42


def deep(depth):
    if depth:
        return deep(depth - 1)
    try:
        raise KeyError("key")
    except KeyError:
        raise ValueError("value")


view = View()
for depth in (1, 80):
    try:
        raise IndexError(depth)
    except IndexError as outer:
        try:
            list(map(deep, [depth]))
        except ValueError as error:
            print(view.answer, error.args, error.__context__.args)
            print(error.__context__.__context__ is outer)
            tb = error.__traceback__
            lines = []
            while tb:
                lines.append(tb.tb_lineno)
                tb = tb.tb_next
            print(lines)
# ---
# Exception types run in order, and only on a failure.
def choose(value):
    print("test", value)
    if value == 2:
        raise LookupError("in match")
    return (ValueError, KeyError) if value else TypeError


for value in (0, 1, 2):
    try:
        try:
            if value:
                raise KeyError("missing")
        except choose(0):
            print("first")
        except choose(value):
            print("second")
        except:
            print("last")
        else:
            raise TypeError("in else")
    except Exception as error:
        print(type(error).__name__, error, error.__context__)
# ---
# An invalid member invalidates even a tuple that already matched.
try:
    try:
        raise ValueError("bad")
    except (ValueError, 0):
        print("wrong")
except TypeError as error:
    print(error, type(error.__context__).__name__)
# ---
# The pending error survives inner handlers in a shared finally.
def run(fail):
    try:
        if fail:
            raise KeyError("pending")
        return 13
    finally:
        try:
            raise ValueError("inner")
        except ValueError as inner:
            print(inner.__context__)
        raise TypeError("replacement")


for flag in (False, True):
    try:
        run(flag)
    except TypeError as error:
        print(error.__context__)
# ---
# A bare raise sees its caller through a normal cleanup slot.
def again():
    try:
        return 1
    finally:
        raise


try:
    raise LookupError("first")
except LookupError as outer:
    try:
        again()
    except LookupError as error:
        print(outer is error, error.__traceback__.tb_lineno)
        print(error.__traceback__.tb_next.tb_lineno, error.__traceback__.tb_next.tb_next)
    try:
        raise outer
    except LookupError as error:
        print(error.__traceback__.tb_lineno, error.__context__)
# ---
# Explicit causes and suppression preserve the implicit context.
for cause in (None, ValueError, ValueError("cause")):
    try:
        try:
            1 // 0
        except ZeroDivisionError:
            raise TypeError("outer") from cause
    except TypeError as error:
        print(repr(error.__cause__), type(error.__context__).__name__, error.__suppress_context__)
# ---
# Reusing an earlier exception must not close a context cycle.
first = LookupError()
second = ValueError()
try:
    try:
        try:
            raise first
        except LookupError:
            raise second
    except ValueError:
        raise first
except LookupError:
    print(first.__context__ is second, second.__context__)
# ---
# Return expressions run once. Cleanup may replace the result or suppress an error.
def take(value):
    print("take", value)
    return [value]


def f(value):
    try:
        try:
            if value == 2:
                raise KeyError(value)
            return take(value)
        finally:
            print("inner", value)
            if value:
                return take(-value)
    finally:
        print("outer", value)


for i in range(3):
    print(f(i))
    try:
        raise
    except RuntimeError as error:
        print(error, error.__context__)
# ---
# A loop inside a try stays inside. Exiting the outer loop crosses two finalizers.
for i in range(5):
    try:
        try:
            for j in range(2):
                if j:
                    break
                print(i, j)
            if i == 0:
                continue
            if i == 3:
                break
            raise ValueError(i)
        finally:
            print("inner", i)
            if i == 1:
                continue
    except ValueError as error:
        print(error.args)
    finally:
        print("outer", i)
else:
    print("unexpected")
try:
    print(error)
except NameError:
    print("deleted")
# ---
# Rebinding or deleting an alias does not keep it alive.
def closure():
    try:
        raise ValueError(2)
    except Exception as alias:
        get = lambda: alias
        return alias, get


result, read = closure()
print(result.args)
try:
    read()
except NameError:
    print("deleted cell")


def change():
    global name
    try:
        raise KeyError()
    except Exception as name:
        name = 3
        raise RuntimeError()


name = 1
try:
    change()
except RuntimeError:
    try:
        print(name)
    except NameError:
        print("deleted global")


class C:
    try:
        raise KeyError()
    except LookupError as name:
        del name
    print("name" in vars())
# ---
# An exception alias is deleted on continue and break.
def local():
    for i in range(3):
        try:
            print(alias)
        except UnboundLocalError:
            print("unset")
        try:
            raise ValueError(i)
        except ValueError as alias:
            if i == 0:
                continue
            break
    return alias


try:
    local()
except UnboundLocalError:
    print("deleted")
# ---
# A handler cannot assume any assignment in the protected suite succeeded.
def locals_after_error(x):
    try:
        del x
        y = 1 // 0
    except ZeroDivisionError:
        try:
            print(x)
        except UnboundLocalError:
            print("no x")
        try:
            print(y)
        except UnboundLocalError:
            print("no y")


locals_after_error(1)
# ---
# Class lookup resumes after a failure in a nested comprehension.
class Scope:
    item = 9
    try:
        items = [[1 // j for j in range(i)] for i in (1,)]
    except ZeroDivisionError:
        print("item" in dir(), "item" in vars(), "i" in vars(), "j" in dir())
# ---
# Errors from a setter or an initializer must skip their normal return paths.
class Bad:
    def __init__(self, value):
        if value:
            raise ValueError(value)
        return 4


class Holder:
    bad = Bad

    @property
    def name(self):
        return "value"

    @name.setter
    def name(self, value):
        raise KeyError(value)


holder = Holder()
for i in (0, 1):
    for keyword in (False, True):
        try:
            if keyword:
                result = Bad(value=i)
            else:
                result = holder.bad(i)
        except Exception as error:
            tb = error.__traceback__
            print(type(error).__name__, error, tb.tb_lineno)
            print(tb.tb_next.tb_lineno if tb.tb_next else None)
    try:
        holder.name = i
    except KeyError as error:
        print(error.args, holder.name)
# ---
# Invalid raises report Python errors.
# raises: TypeError
raise 7
# ---
# raises: TypeError
raise ValueError from 3
# ---
# raises: RuntimeError
raise
# ---
# raises: KeyError
try:
    raise KeyError(5)
except ValueError:
    print("wrong")
finally:
    print("cleanup")
# ---
# Native calls, operator hooks and iteration all resume at the same handler.
class Fault:
    def __iter__(self):
        return self

    def __next__(self):
        raise KeyError("iter")

    def __add__(self, value):
        raise KeyError("add")

    def __getattr__(self, name):
        raise KeyError(name)


obj = Fault()
for i in range(5):
    try:
        if i == 0:
            obj + 3
        if i == 1:
            obj.missing()
        if i == 2:
            for x in obj:
                print(x)
        if i == 3:
            len()
        int("not a number")
    except (ValueError, TypeError, LookupError) as error:
        print(type(error).__name__, error.__traceback__.tb_lineno)
        if error.__traceback__.tb_next:
            print(error.__traceback__.tb_next.tb_lineno)
# ---
# Fallthrough and a suppressed error restore the previous handled exception.
try:
    raise ArithmeticError("outer")
except ArithmeticError as old:
    for i in range(2):
        try:
            if i:
                raise KeyError("inner")
        finally:
            try:
                raise
            except Exception as current:
                print(current is old, current.args)
            if i:
                break
    try:
        raise
    except Exception as current:
        print(current is old)
# ---
# A failing exception constructor replaces the error being raised.
class Broken(Exception):
    def __init__(self):
        raise RuntimeError("construct")


try:
    try:
        raise IndexError("original")
    except IndexError:
        raise ValueError from Broken
except RuntimeError as error:
    print(error.args, error.__context__.args)
# ---
# An exception raised while evaluating a keyword argument belongs to the caller.
def call(*, value):
    raise KeyError(value)


try:
    call(
        value=3
    )
except KeyError as error:
    print(error.__traceback__.tb_lineno, error.__traceback__.tb_next.tb_lineno)
try:
    call(
        value=1 // 0
    )
except ZeroDivisionError as error:
    print(error.__traceback__.tb_lineno, error.__traceback__.tb_next)
# ---
# Assigning a cause must preserve the exception evaluated first.
def f(exc):
    try:
        raise exc from (exc := TypeError("cause"))
    except ValueError as result:
        print(result.args, result.__cause__ is exc)


f(ValueError("result"))
