g = {}
exec('class C: pass', g)
print(g['C'].__module__, eval('__name__', {}), g['__builtins__']['__name__'])
print('__name__' in g)
# ---
original = {'x': 7}
g = {'__builtins__': original}
exec('def f(): return x', g)
g['__builtins__'] = {'x': 9}
print(g['f']())
original['x'] = 12
print(g['f'](), eval('x', g))
g['x'] = 15
print(g['f']())
# ---
g = {'__builtins__': {'x': 1}, '__name__': 'first'}
code = compile('def f(): return x', 'twice.py', 'exec')
exec(code, g)
first = g['f']
g['__builtins__'] = {'x': 2}
g['__name__'] = 'second'
exec(code, g)
del g['__builtins__']
del g['__name__']
print(first.__module__, first(), g['f'].__module__, g['f']())
# ---
g = {}
exec("def f(): return __name__\n__name__ = 'later'\ndef h(): return __name__", g)
g['__name__'] = 'current'
print(g['f'].__module__, g['h'].__module__, g['f'](), g['h']())
# ---
g = {'__builtins__': {'x': 3}}
exec("""def values():
    yield x
    yield x
def outer():
    return x, (lambda: x)
""", g)
values = g['values']()
print(next(values))
g['__builtins__'] = {'x': 4}
x, inner = g['outer']()
print(next(values), x, inner())
# ---
g = {'__builtins__': {'x': 5}}
exec("__builtins__ = {'x': 6}\ny = x\ndef read(): return x", g)
print(g['y'], g['read']())
# ---
g = {'__builtins__': {'x': 1, 'eval': eval}}
exec("""def f(local):
    return eval('x + local'), x, eval('x', {})
""", g)
g['__builtins__'] = {'x': 5}
print(g['f'](10))
# ---
def first(): pass
__name__ = 'custom'
def second(): pass
del __name__
def third(): pass
print(first.__module__, second.__module__, third.__module__)
