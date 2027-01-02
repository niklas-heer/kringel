print([eval('x') for x in range(3)])
try:
    eval('x')
except NameError:
    print('gone')
# ---
def f():
    x = 20
    [x for x in range(3)]
    return eval('x')

print(f())
# ---
def nested(x):
    read = eval
    print([(read('x'), [read('x') for x in range(read('x'))], read('x'))
           for x in (2, 3)])
    print({eval('x'): eval('x + y') for x, y in [(3, 5), (4, 6)]})
    print(sorted({eval('x') for x in range(4) if eval('x % 2')}))
    return read('x')

print(nested(20))
# ---
def saved():
    x = 20
    exec('extra = 10')
    try:
        [eval('extra // x') for x in (2, 0)]
    except ZeroDivisionError:
        print(eval('x + extra'))
    pairs = [(lambda: x, eval('x')) for x in (1, 2)]
    print([(get(), value) for get, value in pairs])
    print([eval('item') for item in (3, 4)])
    try:
        eval('item')
    except NameError:
        print('gone')

saved()
# ---
x = 10
class C:
    x = 20
    offset = 30
    values = [eval('x + offset') for x in range(eval('x // 10'))]
    after = eval('x')

print(C.values, C.after, eval('x'))
# ---
g = {'x': 10, 'offset': 20}
local = {'x': 30, 'offset': 40}
print(eval("[eval('x + offset') for x in range(2)]", g, local))
print(g['x'], local['x'])
# ---
y = 7
def repeated():
    y = 30
    for _ in range(2):
        print([eval('x + y') for x in [1] if eval('y') == 7 for y in [2]])
    print(eval('y'))

repeated()
# ---
def both_tests():
    x = 20
    n = 1
    while n >= 0 and [eval('x') for x in [n]][0]:
        print(eval('x'))
        n -= 1

both_tests()
print(compile('[x for x in range(2)]', 'loop.py', 'eval').co_varnames)
# ---
def outside(x):
    def inside():
        print(x, [eval('x') for x in range(2)], eval('x'))
        [exec('last = item') for item in (3, 4)]
        print(eval('last'))
    inside()

outside(30)
