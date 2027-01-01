# raises: TypeError
# Wrong arguments of methods that have no other program with an error.
d = {1: 2}
print(d.clear(), d, d.copy())
d.clear(1)
# ---
# raises: TypeError
print({}.copy(), {1: [2]}.copy())
{}.copy(1)
# ---
# raises: TypeError
s = {1, 2}
print(s.clear(), s, s.copy())
s.clear(1)
# ---
# raises: TypeError
s = {(1, 2)}
t = s.copy()
t.add(3)
print(s, len(t))
s.copy(1)
# ---
# raises: TypeError
s = {1, 2, 3}
print(s.difference_update(), s.difference_update([1], (2,)), s)
s.difference_update([1], 5)
# ---
# raises: TypeError
# The items before the wrong one are gone.
class A:
    def __iter__(self): return iter([1, [], 2])
s = {1, 2}
class B:
    def __hash__(self): return len(s)
s.difference_update([1, B()])
print(s)
s.difference_update(A())
# ---
# raises: TypeError
s = frozenset([1])
print(s.copy() is s)
s.copy(1)
# ---
# raises: TypeError
print('ab'.capitalize(), 'ÉA'.capitalize(), ''.capitalize(), 'ǆa'.capitalize(), 'ßA'.capitalize())
'a'.capitalize(1)
# ---
# raises: IndexError
print('{} {}'.format(1, 2), '{1}{0}{1}'.format('a', 'b'), '{x[0]}{x[1]!r:>4}'.format(x='ab'), ''.format(1))
'{} {}'.format(1)
# ---
# raises: KeyError
'{a}'.format(1)
# ---
# raises: ValueError
'{} {1}'.format(1, 2)
# ---
# raises: AttributeError
'{0.nope}'.format(1)
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isalnum()])
'a'.isalnum('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isalpha()])
'a'.isalpha('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isascii()])
'a'.isascii('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isdecimal()])
'a'.isdecimal('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isidentifier()])
'a'.isidentifier('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.islower()])
'a'.islower('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isnumeric()])
'a'.isnumeric('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isprintable()])
'a'.isprintable('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isspace()])
'a'.isspace('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.istitle()])
'a'.istitle('b')
# ---
# raises: TypeError
print([x for x in ['', 'a', 'A1', '12', '²', '½', 'é', ' ', '\n', 'aB', 'Ab Cd', '中', '_x', '1x', 'ǅ', '\x7f', '٣'] if x.isupper()])
'a'.isupper('b')
# ---
# raises: TypeError
print('ÀB'.lower(), 'İ'.lower(), 'ΑΣ'.lower(), ''.lower())
'a'.lower(1)
# ---
# raises: TypeError
print('aé中é'.rfind('é'), 'aa'.rfind(''), 'aa'.rfind('a', 0, -1), 'a'.rfind('b'), ''.rfind('', 1))
'a'.rfind(1)
# ---
# raises: TypeError
print('aBßǅ'.swapcase(), ''.swapcase())
'a'.swapcase(1)
# ---
# raises: TypeError
print((1.0).is_integer(), (1.5).is_integer(), float('inf').is_integer(), float('nan').is_integer(), (-0.0).is_integer(), 1e300.is_integer())
1.0.is_integer(1)
# ---
# raises: TypeError
staticmethod()
# ---
# raises: TypeError
classmethod(1, 2)
# ---
# raises: TypeError
# A static method of something that cannot be called.
class A:
    f = staticmethod(5)
print(A.f, A().f)
A.f()
