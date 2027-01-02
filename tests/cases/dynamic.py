code = compile('value * 2', 'twice.py', 'eval')
print(type(code).__name__, code.co_name, code.co_filename, code.co_firstlineno)
for n in (10, 21, 37):
    print(eval(code, {'value': n}))
print(eval('  1 + 2 '), eval(b'6 * 7'))
# ---
g = {'n': 11, '__name__': 'calc'}
local = {'n': 20}
body = compile("""'docs'
global total
total = n + 3
def read():
    return n + total
""", 'calc.py', 'exec')
exec(body, g, local)
read = local['read']
print(local['__doc__'], g['total'], read.__module__, read())
g['n'] = 19
print(read(), eval('n', g, local), eval('n', g))
exec('del n', g, local)
print(eval('n', g, local), '__builtins__' in g)
# ---
def outside(n):
    def inner(x):
        captured = n
        exec('z = x + n')
        x += 2
        return eval('x + z + captured')
    return inner

print(outside(11)(9))
class A:
    a = 40
    exec('b = a + 1')
    c = eval('b + 1')
print(A.a, A.b, A.c)
# ---
def suspended():
    x = 20
    exec('extra = x + 1')
    yield x
    x = 21
    yield eval('x + extra')

print(list(suspended()))
# ---
class Scope:
    def __init__(self):
        self.items = {}

    def __getitem__(self, key):
        return self.items[key]

    def __setitem__(self, key, value):
        self.items[key] = value

    def __delitem__(self, key):
        del self.items[key]

scope = Scope()
exec('x = start + 1', {'start': 41}, scope)
print(eval('x', {}, scope))
exec('del x', {}, scope)
print(scope.items)
# ---
def test(eval, exec, compile):
    return eval + exec + compile

print(test(1, 2, 3))
print(eval("eval('42')"))
try:
    exec("raise ValueError('bad')")
except ValueError as exc:
    print(type(exc).__name__, str(exc))
# ---
for action in (lambda: eval('1', []), lambda: exec('pass', {}, 1), lambda: eval('len([])', {'__builtins__': {}})):
    try:
        action()
    except Exception as exc:
        print(type(exc).__name__)
# ---
for mode, text in [('eval', 'x = 1'), ('exec', 'if True:\nprint(7)'), ('exec', 'x = 1\nif :\n    pass\n')]:
    try:
        compile(text, 'example.py', mode)
    except SyntaxError as exc:
        print(type(exc).__name__, exc.msg, exc.filename, exc.lineno, exc.offset, repr(exc.text))
# ---
try:
    eval('1\x00')
except SyntaxError as exc:
    print(exc.msg, exc.filename, exc.lineno)
