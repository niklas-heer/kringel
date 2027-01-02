e = ZeroDivisionError('x')
print(e.args, e.__traceback__, e.__context__, e.__cause__, e.__suppress_context__)
print(ZeroDivisionError.__mro__, isinstance(e, ArithmeticError), issubclass(GeneratorExit, Exception))
e.note = [42]
print(vars(e), repr(e))
# ---
class Failure(BaseException):
    def __init__(self, value):
        self.detail = value
    def __str__(self):
        return 'custom ' + self.detail
e = Failure('test')
print(e.args, str(e), repr(e), isinstance(e, Exception))
e.args = [1, 2]
print(e.args, repr(e))
# ---
e = StopIteration(33, 44)
print(e.value, e.args)
e.value = 55
print(e.args)
e.args = (66,)
print(e.value, e.args)
print(KeyError('abc'), KeyError(1, 2), repr(Exception(1)), repr(Exception()))
# ---
e = ValueError()
e.__cause__ = KeyError(3)
e.__context__ = TypeError()
print(e.__cause__, e.__suppress_context__, repr(e.__context__))
e.__cause__ = None
print(e.__suppress_context__, e.with_traceback(None) is e)
# ---
e = UnicodeDecodeError('utf-8', b'\xff', 0, 1, 'bad')
print(e, e.args, e.encoding, e.object, e.start, e.end, e.reason)
e.reason = 'other'
print(e)
print(UnicodeEncodeError('ascii', 'é', 0, 1, 'bad'))
# ---
e = NameError('missing', name='x')
print(e.name, e.args)
e = AttributeError('missing', name='x', obj=[])
print(e.name, e.obj, e.args)
e = ImportError('bad', name='m', path='p')
print(e.name, e.path, e.msg, e.args)
print(SystemExit(1, 2).code, SystemExit().code)
# ---
# raises: TypeError
ValueError().__cause__ = 1
# ---
# raises: TypeError
ValueError().__traceback__ = 1
# ---
class Combination(ValueError, TypeError):
    pass
e = Combination("both")
print(e.args, isinstance(e, ValueError), isinstance(e, TypeError))
print(issubclass(BrokenPipeError, ConnectionError))
# ---
# raises: TypeError
class Conflict(NameError, AttributeError):
    pass
# ---
e = ImportError("bad", name="mod", path="/pkg", name_from="x")
print(e.name_from, e.args, e)
e.name_from = "y"
print(e.name_from)
e = OSError(100, "bad", "one", None, "two")
print(e.args, e.errno, e.strerror, e.filename, e.filename2, e)
print(hasattr(e, "characters_written"))
e.characters_written = 12
print(e.characters_written)
# ---
e = OSError(100, "bad", "one")
print(e, getattr(e, "winerror", "missing"))
if hasattr(e, "winerror"):
    e.winerror = 7
    print(e, e.winerror)
    del e.winerror
    print(e, e.winerror)
e = OSError(100, "bad", "one", None)
print(e, getattr(e, "winerror", "missing"))
# ---
e = ValueError('x')
e.add_note('one')
e.add_note('two')
print(e.__notes__)
e = StopIteration(3)
del e.value
print(e.value, e.args)
# ---
# raises: TypeError
del Exception().args
# ---
# raises: TypeError
UnicodeEncodeError('utf-8', 'text', 1, 2, 'reason').start = 'start'
# ---
# raises: KeyError
class BrokenKey:
    def __repr__(self):
        return 1 / 0
{}[BrokenKey()]
# ---
# Only the exact OSError constructor chooses a subclass from errno.
class Custom(OSError):
    pass
for kind in (OSError, ConnectionError, Custom):
    try:
        raise kind(32, "oops", "file")
    except BrokenPipeError as error:
        print("pipe", error.errno, error.args, error.filename)
    except OSError as error:
        print(type(error).__name__)
print(type(OSError(32)).__name__)
# ---
# Failing descriptors and hooks keep their exception and gain lookup details.
class A:
    @property
    def x(self):
        raise failure
class B:
    def __getattr__(self, name):
        raise failure
for a in (A(), B()):
    for failure in (AttributeError("gone"), AttributeError("gone", name="custom"), AttributeError(obj=2), AttributeError(name=None)):
        try:
            a.x
        except AttributeError as error:
            print(error is failure, error.name, error.obj is a, error.obj == 2)
    failure = AttributeError("gone")
    try:
        getattr(a, "x")
    except AttributeError as error:
        print(error is failure, error.name, error.obj is a)
# ---
for filename in ('pkg/demo.py', r'pkg\demo.py', r'pkg/one\two.py'):
    print(SyntaxError('bad input', (filename, 2, 4, 'x =\n')))
# ---
print(TabError.__mro__)
class MissingBlock(IndentationError):
    pass
for cls in (SyntaxError, IndentationError, TabError, MissingBlock):
    e = cls('bad input', ('pkg/demo.py', 2, 4, 'x =\n', 2, 5))
    print(e, repr(e), e.args, vars(e))
    print(e.msg, e.filename, e.lineno, e.offset, repr(e.text))
    print(e.end_lineno, e.end_offset, e.print_file_and_line)
    e.msg = 'changed'
    e.print_file_and_line = 1
    del e.filename
    print(e, e.args, e.print_file_and_line)
    try:
        raise e
    except SyntaxError as caught:
        print(caught is e)
# ---
for e in (SyntaxError(), SyntaxError('bad'), SyntaxError('bad', ['x.py', None, 1, None])):
    print(e, e.msg, e.filename, e.lineno, e.offset, e.text, e.end_lineno, e.end_offset)
for count in (3, 5, 7):
    try:
        SyntaxError('bad', range(count))
    except TypeError as error:
        print(error)
# ---
# raises: TypeError
class Conflict(SyntaxError, OSError):
    pass
