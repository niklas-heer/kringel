# bytes() of every kind of value.
class Index:
    def __index__(self): return 3
class Data:
    def __bytes__(self): return b"xy"
class Both(Index, Data): pass
class Items:
    def __getitem__(self, index): return [7, 8][index]
class B(bytes): pass
print(bytes(), bytes(3), bytes(True), bytes("\xe9", "utf-8"), bytes("\xe9", encoding="latin-1"))
print(bytes("a\xe9", "ascii", "ignore"), bytes([1, 2]), bytes((1, True, Index())), bytes(range(3)))
print(bytes(b"ab"), bytes(Index()), bytes(Data()), bytes(Both()), bytes(Items()), bytes({3: 4}), bytes(source=2))
print(B(b"ab"), type(B(b"ab")), B(3), B("a", "utf-8"), type(bytes(B(b"ab"))), B(Data()), type(B(Data())))
# ---
# bytes() of a long iterator.
def count(): return iter(range(200))
print(len(bytes(count())), bytes(count())[195:])
# ---
# `str` does not use the `__repr__` of a subclass.
class Own(bytes):
    def __repr__(self): return "own"
class Text(bytes):
    def __str__(self): return "text"
print(Own(b"a"), str(Own(b"a")), repr(Own(b"a")), [Own(b"a")], f"{Own(b'a')} {Own(b'a')!r}")
print(Text(b"a"), repr(Text(b"a")), Own(b"a").__str__(), bytes.__str__(Text(b"a")), str(b"a"))
print(hash(b""), hash(Own()), Own().__hash__(), hash(Own(b"a")) == hash(b"a"))
# ---
# Operators.
class B(bytes): pass
print(b"a" + b"b", b"ab" * 3, 2 * b"ab", b"a" * -1, b"a" * True, b"" * 2**62, b"ab" * 0)
print(type(B(b"a") + b"b"), type(B(b"a") * 2), B(b"a") == b"a", b"a" < b"b", b"a" == "a")
print(98 in b"abc", b"bc" in b"abc", b"" in b"", b"ac" in b"abc")
# ---
# Slices.
data = b"hello"
print(data[1:3], data[::-1], data[::2], data[5:], data[-3:-1], data[3:1], data[:], data[1:2**70])
print(data[0], data[-1], b""[:], data[4:0:-2])
class B(bytes): pass
print(type(B(b"abc")[:]), B(b"abc")[1:])
# ---
# find.
data = b"hello hello"
print(data.find(b"l"), data.find(b"l", 4), data.find(b"lo", -3), data.find(b"x"), data.find(108))
print(data.find(b""), data.find(b"", 11), data.find(b"", 12), data.find(b"l", None, 3), data.find(b"l", 0, 2))
print(data.find(b"hello", 1), data.find(b"hellohellohello"), b"aaab".find(b"aab"), data.find(b"l", 2**70))
# ---
# split.
print(b" a b  c ".split(), b"a,b,,c".split(b","), b"a--b".split(b"--"), b"aaa".split(b"aa"), b"".split(), b"".split(b","))
print(b" a b c ".split(None, 1), b"a,b,c".split(b",", 1), b"  a b ".split(maxsplit=0), b"a,b".split(sep=b",", maxsplit=-5))
print(b"a\x0bb\x0cc\x1cd".split(), b"a  ".split(None, 1), b"a b  ".split(None, 1), b" ".split())
# ---
# join.
class B(bytes): pass
print(b",".join([b"a", b"b"]), b"".join([]), b",".join((b"a",)), b"-".join(iter([b"a", B(b"b")])), b",".join({b"a": 1}))
print(type(B(b"").join([B(b"a")])))
# ---
# replace.
print(b"aXbX".replace(b"X", b"--"), b"aXbX".replace(b"X", b"", 1), b"aaa".replace(b"aa", b"b"), b"ab".replace(b"x", b"y"))
print(b"ab".replace(b"", b"-"), b"ab".replace(b"", b"-", 2), b"ab".replace(b"", b"-", 0), b"".replace(b"", b"x"), b"".replace(b"a", b"x"))
print(b"ab".replace(b"a", b"b", -7), b"ab".replace(b"a", b"b", True))
bmany = b"ab" * 60
print(bmany.replace(b"a", b"X"), bmany.replace(b"ab", b"Z"), bmany.replace(b"ab", b"Z", 40), bmany.replace(b"ab", b"Z", -3))
print(b"aaaaa".replace(b"aa", b"X"), b"aaaa".replace(b"aa", b"aaa", 1), b"\x00\xff\x80\xff".replace(b"\xff", b"\x01\x02"))
class B(bytes): pass
bw = B(b"hello")
print(type(bw.replace(b"z", b"y")), type(bw.replace(b"l", b"x", 0)), type(bw.replace(b"", b"")), type(bw.replace(b"l", b"x")))
# ---
# startswith and endswith.
data = b"hello"
print(data.startswith(b"he"), data.startswith((b"x", b"he")), data.startswith((b"he", "h")), data.startswith(()))
print(data.startswith(b"l", 2), data.startswith(b"l", 2, 1), data.startswith(b"", 5), data.startswith(b"", 6), data.startswith(b"lo", 3, 4))
print(data.endswith(b"lo"), data.endswith((b"x", b"lo")), data.endswith(b"l", 0, 4), data.endswith(b"", 6), data.endswith(b"l", None, -1))
print(data.endswith(b"hell", 1, 4), data.endswith(b"hello", -10), data.startswith(b"", 2, 1))
# ---
# strip.
print(b" a\t\x0b".strip(), b"xyaxy".strip(b"yx"), b"a".strip(None), b"a".strip(b""), b"a\x1c".strip(), b"  ".strip(), b"".strip())
# ---
# hex.
data = b"\x01\xab\xcd\xef\x00"
print(data.hex(), data.hex(":"), data.hex(":", 2), data.hex(":", -2), data.hex(b"-", 10), data.hex(":", 0), b"".hex(":"))
print(data.hex(sep=" ", bytes_per_sep=3), data.hex(bytes_per_sep=1), data.hex(":", -2**31), data.hex("\0"))
# ---
# fromhex.
class B(bytes): pass
print(bytes.fromhex("01ab"), bytes.fromhex(" 01 AB\t\ncd "), bytes.fromhex(""), B.fromhex("01"), type(B.fromhex("01")), b"".fromhex("02"))
# ---
# decode.
print(b"ab".decode(), b"\xc3\xa9".decode() == "\xe9", b"\xff".decode("latin-1") == "\xff", b"\xff".decode("ascii", "ignore"))
print(b"\xff".decode(errors="replace") == "\ufffd", b"a".decode(encoding="ascii"), b"".decode("nonsense"))
# ---
# raises: TypeError
bytes("a")
# ---
# raises: TypeError
bytes("a", errors="ignore")
# ---
# raises: TypeError
bytes(5, "utf-8")
# ---
# raises: TypeError
bytes(errors="x")
# ---
# raises: TypeError
bytes(b"a", "utf-8")
# ---
# raises: TypeError
bytes("a", 5)
# ---
# raises: TypeError
bytes("a", "utf-8", None)
# ---
# raises: LookupError
bytes("a", "x")
# ---
# raises: UnicodeEncodeError
bytes("\xe9", "ascii")
# ---
# raises: ValueError
bytes(-1)
# ---
# raises: MemoryError
bytes(2**62)
# ---
# raises: OverflowError
bytes(2**63)
# ---
# raises: ValueError
bytes([256])
# ---
# raises: ValueError
bytes([2**70])
# ---
# raises: TypeError
bytes(["a"])
# ---
# raises: TypeError
bytes(1.5)
# ---
# raises: TypeError
bytes(None)
# ---
# raises: TypeError
bytes(x=3)
# ---
# raises: TypeError
bytes(1, 2, 3, 4)
# ---
# raises: TypeError
b"a" + "b"
# ---
# raises: TypeError
b"a" * 1.5
# ---
# raises: TypeError
b"a" - b"b"
# ---
# raises: OverflowError
b"ab" * 2**62
# ---
# raises: OverflowError
b"ab" * 2**64
# ---
# raises: TypeError
"a" in b"a"
# ---
# raises: ValueError
256 in b"a"
# ---
# raises: IndexError
b"ab"[2]
# ---
# raises: TypeError
b"ab"["a"]
# ---
# raises: ValueError
b"ab"[::0]
# ---
# raises: TypeError
b"ab"[1:"a"]
# ---
# raises: TypeError
b"a".find("a")
# ---
# raises: ValueError
b"a".find(256)
# ---
# raises: TypeError
b"a".find("a", "b")
# ---
# raises: TypeError
b"a".find(sub=b"a")
# ---
# raises: ValueError
b"a".split(b"")
# ---
# raises: TypeError
b"a".split(",")
# ---
# raises: TypeError
b"a".split("", "a")
# ---
# raises: OverflowError
b"a".split(b",", 2**70)
# ---
# raises: TypeError
b"a".split(b",", 1, 2)
# ---
# raises: TypeError
b",".join(["a"])
# ---
# raises: TypeError
b",".join([b"a", 1])
# ---
# raises: TypeError
b",".join(5)
# ---
# raises: TypeError
b",".join("ab")
# ---
# raises: TypeError
b"a".replace("a", b"b")
# ---
# raises: TypeError
b"a".replace(b"a", 5, "x")
# ---
# raises: TypeError
b"a".replace(b"a", b"b", None)
# ---
# raises: TypeError
b"a".replace(b"a")
# ---
# raises: TypeError
b"a".startswith("a")
# ---
# raises: TypeError
b"a".startswith((b"x", "a"))
# ---
# raises: TypeError
b"a".startswith([b"a"])
# ---
# raises: TypeError
b"a".endswith(5)
# ---
# raises: TypeError
b"a".startswith(5, "a")
# ---
# raises: TypeError
b"a".strip("a")
# ---
# raises: TypeError
b"a".strip(1, 2)
# ---
# raises: ValueError
b"a".hex("::")
# ---
# raises: ValueError
b"a".hex("\xe9")
# ---
# raises: TypeError
b"a".hex(5)
# ---
# raises: TypeError
b"a".hex([1])
# ---
# raises: OverflowError
b"a".hex(":", 2**31)
# ---
# raises: TypeError
b"a".hex(":", "a")
# ---
# raises: ValueError
bytes.fromhex("0 1")
# ---
# raises: ValueError
bytes.fromhex("01a")
# ---
# raises: ValueError
bytes.fromhex("zz")
# ---
# raises: ValueError
bytes.fromhex("a \xe9")
# ---
# raises: TypeError
bytes.fromhex(b"01")
# ---
# raises: TypeError
bytes.fromhex(None)
# ---
# raises: TypeError
bytes.fromhex()
# ---
# raises: UnicodeDecodeError
b"\xff".decode()
# ---
# raises: LookupError
b"a".decode("x")
# ---
# raises: TypeError
b"a".decode(None)
# ---
# raises: TypeError
b"a".decode("utf-8", 5)
# ---
# raises: ValueError
b"a".decode("utf-8\0")
# ---
# raises: TypeError
class A:
    def __bytes__(self): return 5
bytes(A())
# ---
class A:
    def __iter__(self): print("iter"); return iter([1, 2])
    def __len__(self): print("len"); return 2
print(bytes(A()), int.from_bytes(A()))
# ---
# raises: TypeError
# CPython replaces a `TypeError` of `__iter__`.
class A:
    def __iter__(self): return 5
int.from_bytes(A())
# ---
# raises: ZeroDivisionError
class A:
    def __iter__(self): return 1 // 0
bytes(A())
# ---
# raises: ValueError
class A:
    def __iter__(self): return iter([1, 2])
    def __len__(self): return -1
bytes(A())
# ---
class A:
    def __iter__(self): print("iter"); return iter([b"a", b"b"])
    def __len__(self): print("len"); return 2
print(b"-".join(A()), b"-".join((b"x",)), b"-".join([b"x", b"y"]))
# ---
# raises: TypeError
# `join` replaces a `TypeError` of `__iter__` too.
class A:
    def __iter__(self): return len(5)
b"".join(A())
# ---
# raises: ZeroDivisionError
class A:
    def __iter__(self): return 1 // 0
b"".join(A())
# ---
# raises: TypeError
# An error of the iterator itself stays.
b"".join(map(len, [5]))
# ---
# `strip` with every byte, and slices with all kinds of steps.
every = bytes(range(256))
print(every.strip(every[:100] + every[200:]) == every[100:200], every.strip(every), every.strip(every[1:]))
print((b" \n" * 9 + b"a b" + b"\t\r\x0b\x0c " * 9).strip(), b"\x00\xff\x00".strip(b"\x00"), b"\xffa\xff".strip(b"\xfe\xff" * 50))
print(every[10:13], every[250:900], every[5:2], every[-3:], every[::100], every[200:3:-50], every[3:200:-1], every[-300:2])
