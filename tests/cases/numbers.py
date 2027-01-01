# Arithmetic of floats, also with integers and booleans.
print(1.5 + 1, 1.5 - True, 2 * 1.5, 7 / 2, 7.5 // 2, -7.5 // 2, 7.5 % -2, -7.5 % 2)
print(0.1 + 0.2, 1e308 * 10, -1e308 * 10, 5e-324 / 2, 1e16 + 1)
print(+1.5, -1.5, -(0.0), - -0.0)
# ---
# The short and the long way of each float operator agree.
nan, inf = float("nan"), float("inf")
numbers = [0.0, -0.0, 1.5, -1.5, 7.0, -0.1, 1e308, 5e-324, inf, -inf, nan, 3, -4]
for left in numbers:
    for right in numbers:
        x = float(left)
        print(left + right, x.__add__(right), left - right, x.__sub__(right))
        print(left * right, x.__mul__(right), right - left, x.__rsub__(right))
        print(left < right, x.__lt__(right), left == right, x.__eq__(right))
        if right:
            print(left / right, x.__truediv__(right))
            print(left // right, x.__floordiv__(right))
            print(left % right, x.__mod__(right))
            print(x.__divmod__(right))
# ---
# Division of large integers rounds once.
print(10**400 / 10**400, (10**400 + 1) / 10**399, -10**400 / 10**100)
print(3 / 10**400, 0 / -5, -1 / 10**400, 2**63 / 3, (2**53 + 1) / 1, (2**54 + 3) / 1)
print((2**1024 - 2**970 - 1) / 1, 1 / 2**1074, 1 / 2**1075, 3 / 2**1075, 1 / 2**1076)
print(0 / 2**70, 0 / -2**70, 0 / 10**5000)
print((2**53 + 1) / 2**1100, (2**54 + 1) / 2**1076, True / 3)
# ---
# Shifts and bits.
print(1 << 100, -5 << 3, 0 << 2**70, 5 >> 1, -5 >> 1, 1 >> 2**70, -1 >> 2**70)
print(2**100 >> 99, -2**100 >> 101, -(2**100 + 1) >> 1, 2**100 >> 200, -2**100 >> 200)
print(1 << 47, 1 << 63, 1 << 64, -1 << 63, 2**63 >> 63, 5 >> 64, -5 >> 200)
print(5 & 3, -5 & 3, -5 | 3, -5 ^ 3, 2**100 & -1, -2**100 | 5, 2**100 ^ -2**70)
print(~5, ~-1, ~2**100, ~-2**100, ~True)
# ---
# Truth values keep their type with other truth values only.
print(True & False, True | False, True ^ True, True & 3, 1 | True, False ^ 2)
print(True.__and__(True), True.__rand__(False), True.__xor__(2), True.__or__(1.5))
print(int.__and__(True, True), int.__or__(True, False), int.__rxor__(True, False))
print(True + True, True << 1, -True, +True, True / True, True ** 2, int.__repr__(True))
# ---
# Powers.
print(2 ** 10, 2 ** 100, (-3) ** 41, 10 ** 30, 0 ** 0, 0 ** 5, (-1) ** 10**30, 1 ** 10**30)
print(2 ** -1, (-2) ** -3, 1 ** -5, (-1) ** -2, 10 ** -400, True ** -1, 6 ** 50, 12 ** 40)
print(2.0 ** 3, 2.5 ** 2, 4 ** 0.5, (-8.0) ** 3, 2.0 ** -1075, (-2) ** 2.0)
print(len(str(3 ** 5000)), 7 ** 77 % 1000)
# ---
# Powers of special floats.
nan, inf = float("nan"), float("inf")
print(1.0 ** nan, nan ** 0, nan ** 1, (-1) ** inf, (-1.0) ** -inf, 2 ** inf, 0.5 ** inf)
print(inf ** -1, (-inf) ** 3, (-inf) ** 0.5, (-inf) ** -3, (-inf) ** 2, inf ** 0.5)
print(0.0 ** 0, (-0.0) ** 3, (-0.0) ** 0.5, 0.0 ** inf, 2 ** -inf, 0.5 ** -inf, (-0.0) ** 2)
print((-1.0) ** (2**53 + 1), (-1.0) ** 1e300, (-1.0) ** 3, 0.0 ** -inf)
# ---
# Powers with a modulus.
print((2).__pow__(10, 1000), (2).__pow__(10, -1000), (-2).__pow__(3, 5), (-2).__pow__(3, -5))
print((2).__pow__(-1, 7), (2).__pow__(-3, -7), (2).__pow__(-1, 1), (2).__pow__(0, 1))
print((3).__pow__(10**50, 97), (3).__pow__(-10**50, 97), (2).__rpow__(3, 5), (2).__rpow__(3))
print((2).__pow__(3.0, 5), (2).__pow__(3, 5.0), (2).__pow__(3, None), (2.0).__pow__(3, None))
print((10**50).__pow__(10**50, 10**50 + 1), (0).__pow__(0, 5), (4).__pow__(0, 5))
# ---
# Absolute values, divmod and simple methods.
print((-5).__abs__(), (5).__abs__(), (-2**100).__abs__(), True.__abs__(), (-0.0).__abs__())
print((-1.5).__abs__(), float("-inf").__abs__(), float("nan").__abs__())
print((-7).__divmod__(2), (7).__rdivmod__(-20), (2**100).__divmod__(-3), (7).__divmod__(2.0))
print((7.5).__divmod__(-2), (7.5).__rdivmod__(20), (7.5).__divmod__("a"))
print((0).bit_length(), (-5).bit_length(), (2**100).bit_length(), True.bit_length())
print((1.5).is_integer(), (2.0).is_integer(), float("inf").is_integer(), (5).is_integer())
print(float("nan").is_integer(), (-0.0).is_integer(), 1e300.is_integer())
# ---
# Rounding of integers.
for number in [0, 5, 15, 25, 149, 150, 250, 350, -15, -25, -150, 12345678901234567890123, True]:
    print(number.__round__(), number.__round__(2), number.__round__(-1), number.__round__(-2),
          number.__round__(-5), number.__round__(-30))
print((5).__round__(2**70), (10**30).__round__(-29), (5 * 10**29).__round__(-30))
print((15 * 10**29).__round__(-30), (15 * 10**29 + 1).__round__(-30))
# ---
# Rounding of floats.
for number in [2.5, 3.5, -2.5, 0.5, -0.5, 1e30, 4503599627370495.5, 0.49999999999999994]:
    print(number.__round__(), number.__round__(None), number.__round__(0))
print((2.675).__round__(2), (1.005).__round__(2), (0.15).__round__(1), (0.25).__round__(1))
print((1234.5).__round__(-2), (1250.0).__round__(-2), (1350.0).__round__(-2), (-1250.1).__round__(-2))
print((5e307).__round__(-308), (1e308).__round__(-308), (-1.5).__round__(-400), (1.5).__round__(400))
print((5e-324).__round__(323), (5e-324).__round__(324), (1.5).__round__(2**70), (1.5).__round__(-2**70))
print(float("nan").__round__(2), float("-inf").__round__(2), (1e22).__round__(1), (0.0).__round__(-1))
# ---
# Integers as bytes.
print((5).to_bytes(), (256).to_bytes(2), (256).to_bytes(2, "little"), (0).to_bytes(0))
print((-1).to_bytes(signed=True), (-129).to_bytes(3, signed=True), (-128).to_bytes(1, signed=True))
print((-2**100).to_bytes(13, "little", signed=True), (2**100).to_bytes(length=14, byteorder="big"))
print((-1).to_bytes(0, signed=True), (127).to_bytes(1, signed=[1]), (-256).to_bytes(4, signed=True))
# ---
# Integers from bytes.
class Number(int): pass
class Data:
    def __bytes__(self): return b"\x01\x02"
print(int.from_bytes(b"\x01\x00"), int.from_bytes(b"\x01\x00", "little"), int.from_bytes(b""))
print(int.from_bytes(b"\xff", signed=True), int.from_bytes(b"\xff\x7f", "little", signed=True))
print(int.from_bytes(b"\x80" + b"\0" * 15, signed=True), int.from_bytes([1, 2]), int.from_bytes(Data()))
print(type(Number.from_bytes(b"\5")), Number.from_bytes(b"\5"), bool.from_bytes(b"\5"), (5).from_bytes(b"\7"))
# ---
# int() of text.
print(int("12"), int(" 12\n"), int("+5"), int("-5"), int("1_000"), int("\u0661\u0662"), int("\xa07"))
print(int("0x10", 16), int("0x10", 0), int("-0X1f", 0), int("0b101", 0), int("0o17", 0), int("0b1", 16))
print(int("0x_1f", 16), int("00", 0), int("0_0", 0), int("z", 36), int("Z", base=36), int("10", True + 1))
print(int(b"12"), int(b" 1f ", 16), int((b"9" * 4300).decode()) == 10**4300 - 1, int((b"f" * 5000).decode(), 16) == 16**5000 - 1)
print(int("123456789012345678901234567890"), int("-140737488355328"), int("9223372036854775808"), int())
# ---
# int() of numbers and objects.
class Index:
    def __index__(self): return 3
class Whole:
    def __int__(self): return Number(5)
class Number(int): pass
class Text(str):
    def __int__(self): return 42
print(int(1.9), int(-1.9), int(1e30), int(True), int(Index()), int(Whole()), type(int(Whole())))
print(int(Text("1")), int(Text("12"), 10), int("12", Index()), type(int(Number(5))))
print(Number("7"), type(Number("7")), Number(7.5), Number(), Number(2**70), Number("ff", 16) + 1)
# ---
# float() of text.
print(float("1.5"), float(" 1_0.5_0 "), float(".5"), float("5."), float("+.5e-3"), float("1E5"))
print(float("nan"), float("-inf"), float("iNfinity"), float("1e400"), float("1e-400"), float("-0"))
print(float("\u0661.\u0665"), float(b" 1.5 "), float((b"9" * 5000).decode()), float((b"0.1" + b"0" * 5000).decode()))
# ---
# float() of numbers and objects.
class Index:
    def __index__(self): return 3
class Half(float): pass
class Object:
    def __float__(self): return Half(2.5)
class Text(str):
    def __float__(self): return 4.5
print(float(), float(True), float(2**70), float(Index()), float(Object()), type(float(Object())))
print(Half("1.5"), type(Half("1.5")), Half(Object()), Half(), float(Text("1")), type(float(Half(1))))
# ---
# bool() of every kind of value.
class No:
    def __bool__(self): return False
class Empty:
    def __len__(self): return 0
print(bool(), bool(0.0), bool(-0.0), bool(float("nan")), bool(2**70), bool(b""), bool(b"0"))
print(bool(No()), bool(Empty()), bool(""), bool([0]), bool(None), bool(No))
# ---
# Subclasses give plain numbers.
class I(int): pass
class F(float): pass
print(F(1.0) + 1, 1 + F(1.0), I(2) * 1.5, 1.5 * I(2), I(7) / 2, F(7) // I(2), F(7) % 4, F(2) ** 3)
print(type(F(1) + 1), type(-F(1)), type(+F(1)), type(I(2) + I(3)), type(+I(2)), type(I(-2).__abs__()))
print(-I(2), ~I(2), I(2) ** -1, I(6) & 3, I(1) << 3, type(I(5).__round__()), type(F(1.5).__round__(1)))
print(F(1.5) == 1.5, I(2) == F(2), hash(F(2.5)) == hash(2.5), F(1.5), I(3), {I(1): 1}[1.0])
# ---
# Own operators of a subclass come first.
class F(float):
    def __radd__(self, other): return "radd"
    def __pow__(self, other): return "pow"
class I(int):
    def __lshift__(self, other): return "lshift"
print(1.5 + F(1), F(1) + 1.5, F(2) ** 2, I(1) << 2, 1 << I(1))
# ---
# Floats and large integers compare exactly.
print(10**400 < float("inf"), 10**400 > 1e308, 2**53 + 1 == 2.0**53, 2**53 + 1 > 2.0**53)
print(hash(2.0**100) == hash(2**100), hash(1.5), hash(-1.0), hash(float("inf")), hash(2**61 - 1))
# ---
# Formatting.
class I(int): pass
print((True).__format__(""), (True).__format__(">6"), (False).__format__("x"), (True).__format__(".2f"), f"{True:d}")
print((5).__format__("05"), (10**50).__format__(","), (-5).__format__("#b"), (5).__format__(".2f"), (2**70).__format__("x"))
print((1.5).__format__(".2f"), (1.5).__format__(">8"), (1.5).__format__("%"), (1e10).__format__(","), (I(5)).__format__(">3"))
print(f"{2 / 3:.3f} {255:#06x} {1234567.891:,.1f}")
# ---
# A format for floats converts an integer like `float`, but not a float.
class I(int):
    def __float__(self): return 2.5
class F(float):
    def __float__(self): return 2.5
print(f"{I(5):.1f} {I(5):e} {I(5):g} {I(5):.0%} {I(5):d} {I(5):x} {I(5):>3} {F(5):.1f}")
print(f"{I(10**400):.1f}")
# ---
# In-place operators.
a = 5
a /= 2
print(a)
a //= 1
a **= 3
print(a)
b = 6
b <<= 70
b >>= 69
b |= 1
b &= 9
b ^= 2
print(b)
# ---
# raises: TypeError
1 & 1.0
# ---
# raises: TypeError
1.5 << 1
# ---
# raises: TypeError
~1.5
# ---
# raises: TypeError
1.5 + "a"
# ---
# raises: TypeError
None * 1.5
# ---
# raises: TypeError
2.0 ** None
# ---
# raises: ValueError
1 << -1
# ---
# raises: ValueError
1 >> -2**70
# ---
# raises: ValueError
0 << -1
# ---
# raises: ZeroDivisionError
1 / 0
# ---
# raises: ZeroDivisionError
10**400 / 0
# ---
# raises: ZeroDivisionError
1.5 / 0
# ---
# raises: ZeroDivisionError
1.5 // 0
# ---
# raises: ZeroDivisionError
1.5 % 0
# ---
# raises: ZeroDivisionError
5 % 0.0
# ---
# raises: ZeroDivisionError
(1.5).__divmod__(0)
# ---
# raises: ZeroDivisionError
(5).__divmod__(0)
# ---
# raises: ZeroDivisionError
0 ** -1
# ---
# raises: ZeroDivisionError
(-0.0) ** -1.5
# ---
# raises: OverflowError
10**400 / 3
# ---
# raises: OverflowError
(2**1024 - 2**970) / 1
# ---
# raises: OverflowError
10**400 + 1.5
# ---
# raises: OverflowError
1.5 * 10**400
# ---
# raises: OverflowError
(10**400) ** -1
# ---
# raises: OverflowError
2 ** -10**400
# ---
# raises: OverflowError
2.0 ** 1024
# ---
# raises: OverflowError
(-1e200) ** 3
# ---
# raises: OverflowError
float(10**400)
# ---
# raises: ValueError
(2).__pow__(10, 0)
# ---
# raises: ValueError
(2).__pow__(-1, 4)
# ---
# raises: TypeError
(2.0).__pow__(3, 5)
# ---
# raises: TypeError
(5).__round__(None)
# ---
# raises: TypeError
(5).__round__(1.5)
# ---
# raises: TypeError
(1.5).__round__("a")
# ---
# raises: ValueError
float("nan").__round__()
# ---
# raises: OverflowError
float("inf").__round__()
# ---
# raises: OverflowError
(1.7e308).__round__(-308)
# ---
# raises: OverflowError
(256).to_bytes()
# ---
# raises: OverflowError
(-1).to_bytes()
# ---
# raises: OverflowError
(128).to_bytes(1, signed=True)
# ---
# raises: OverflowError
(-129).to_bytes(1, signed=True)
# ---
# raises: OverflowError
(1).to_bytes(0, signed=True)
# ---
# raises: OverflowError
(5).to_bytes(2**70)
# ---
# raises: MemoryError
(5).to_bytes(2**62)
# ---
# raises: ValueError
(5).to_bytes(-1)
# ---
# raises: ValueError
(300).to_bytes(1, "middle")
# ---
# raises: TypeError
(5).to_bytes(2, 5)
# ---
# raises: TypeError
(5).to_bytes("a")
# ---
# raises: TypeError
(5).to_bytes(2, "big", True)
# ---
# raises: TypeError
(5).bit_length(1)
# ---
# raises: ValueError
int.from_bytes(b"", "x")
# ---
# raises: ValueError
int.from_bytes([256])
# ---
# raises: TypeError
int.from_bytes("ab")
# ---
# raises: TypeError
int.from_bytes()
# ---
# raises: ValueError
int("")
# ---
# raises: ValueError
int("1__0")
# ---
# raises: ValueError
int("0x10")
# ---
# raises: ValueError
int("07", 0)
# ---
# raises: ValueError
int("0x", 16)
# ---
# raises: ValueError
int("12", 2)
# ---
# raises: ValueError
int("it's")
# ---
# raises: TypeError
int.__new__(bool, 1)
# ---
# raises: ValueError
int((b"x" * 300).decode())
# ---
# raises: ValueError
int(b"\xff")
# ---
# raises: ValueError
int("1\x1c")
# ---
# raises: ValueError
int((b"9" * 5000).decode())
# ---
# raises: ValueError
int((b"9" * 5000 + b"x").decode())
# ---
# raises: ValueError
int("1", 1)
# ---
# raises: ValueError
int(None, 99)
# ---
# raises: TypeError
int(5, 10)
# ---
# raises: TypeError
int(base=10)
# ---
# raises: TypeError
int(x=5)
# ---
# raises: TypeError
int("5", 1.5)
# ---
# raises: TypeError
int(None)
# ---
# raises: TypeError
int(1, 2, 3)
# ---
# raises: ValueError
int(float("nan"))
# ---
# raises: OverflowError
int(float("-inf"))
# ---
# raises: ValueError
float("")
# ---
# raises: ValueError
float("1__0")
# ---
# raises: ValueError
float((b"x" * 300).decode())
# ---
# raises: ValueError
float(b"x")
# ---
# raises: ValueError
float("1 2")
# ---
# raises: TypeError
float(None)
# ---
# raises: TypeError
float(1, 2)
# ---
# raises: TypeError
float(x=1)
# ---
# raises: TypeError
bool(1, 2)
# ---
# raises: ValueError
f"{1.5:d}"
# ---
# raises: ValueError
f"{5:s}"
# ---
# raises: ValueError
f"{True:s}"
# ---
# raises: OverflowError
f"{10**400:.1f}"
# ---
# raises: TypeError
class A:
    def __int__(self): return 1.5
int(A())
# ---
# raises: TypeError
class A:
    def __float__(self): return 1
float(A())
# ---
# raises: ValueError
class I(int): pass
f'{I(5):s}'
# ---
# The parts of a number. An instance of a subclass has exact ones.
class I(int): pass
class F(float): pass
for x in (5, -2**70, True, I(3)):
    print(x.real, x.imag, x.numerator, x.denominator, type(x.real), type(x.numerator))
for x in (1.5, -0.0, float("inf"), F(2)): print(x.real, x.imag, type(x.real))
print(int.real.__get__(True), float.imag.__name__, int.real, float.real)
class G(float): real = 3
x = G(1)
x.real = 4
print(x.real, x.imag, G.real)
# ---
# raises: AttributeError
class F(float): pass
setattr(F(1.5), "real", 1)
# ---
# raises: AttributeError
class I(int): pass
I(5).denominator = 2
# ---
# raises: AttributeError
class F(float): pass
del F(1.5).imag
# ---
# raises: AttributeError
print((1.5).numerator)
