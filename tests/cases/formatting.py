# Fields by position.
print("{}".format(1), "{} {}".format("é", None), "{1} {0} {1}".format("a", "b"), "{01}".format(1, 2))
print("{{}} {{{0}}} }}{{".format(1), "".format(), "é{}中{}".format("ü", [1, "a"]))
# ---
# Fields by name.
print("{a} {b}".format(a=1, b="é"), "{self}".format(self=1), "{a}{}{b}{}".format(1, 2, a=3, b=4))
print("{ a }".format(**{" a ": 1}), "{a-b}".format(**{"a-b": 3}), "{0x}".format(**{"0x": 5}), "{-1}".format(**{"-1": 6}))
# ---
# Attributes and items.
class Point:
    def __init__(self, x):
        self.x = x


print("{0.x} {p.x.x} {0.x!r}".format(Point("é"), p=Point(Point(5))))
print("{0[1]} {0[2][k]} {d[a b]} {d[-1]}".format([1, 2, {"k": 3}], d={"a b": 4, "-1": 5}))
print("{.x} {[0]} {}".format(Point(1), [2], 3), "{0[k].x}".format({"k": Point(7)}), "{0[0]}".format("éa"))
print("{0[[]} {0[{]} {0[}]} {0[:]} {0[!]}".format({"[": 1, "{": 2, "}": 3, ":": 4, "!": 5}))
print("{0.__class__.__name__}".format("a"))
# ---
# Conversions.
class Both:
    def __str__(self):
        return "sé"

    def __repr__(self):
        return "ré"


print("{!s} {!r} {!a} {}".format(Both(), Both(), Both(), Both()), "{0!r:>6}|{0!s:<6}|{0!r:}".format("é"))
# ---
# Specifications for text.
for text in ("", "a", "é中", "long text"):
    for spec in ("", "5", "<5", ">5", "^5", "*^6", "é>6", ".2", "6.1", "05", "s", "^6.3s", "<<5"):
        print("[" + text.__format__(spec) + "]", ("[{:" + spec + "}]").format(text), f"{text:{spec}}")
print(f"{'é':>4}|{'abc':.2}|{'a':*^5}")
# ---
# Nested specifications.
print("{:{}}|".format("a", 5), "{:{}{}}|".format("a", ">", 5), "{0:{1}}|{0:{w}}|".format("é", 3, w=4))
print("{:{x}}|{}".format("a", "b", x="^5"), "{0!r:{1}}|".format("a", 5), "{:{}}|{:{}}|".format("a", 2, "b", 3))
# ---
# Objects with their own `__format__`.
class Money:
    def __format__(self, spec):
        return "<" + spec + ">"


class Plain:
    def __str__(self):
        return "plain"


print("{} {:a b} {:{}}".format(Money(), Money(), Money(), "é"), f"{Money():x}", "{}".format(Plain()), f"{Plain()}")
print("{} {}".format([1], (None,)), "{:}".format(None))
# ---
# `__format__` can use the engine again.
class Tree:
    def __init__(self, *items):
        self.items = items

    def __format__(self, spec):
        return "(" + spec.join(["{:{}}".format(item, spec) if item != 1 else "1" for item in self.items]) + ")"


print("{:;}".format(Tree(1, Tree(1, 1), Tree())))
# ---
# Mistakes in a format.
# raises: IndexError
print("{}".format())
# ---
# Mistakes in a format.
# raises: KeyError
print("{a}".format())
# ---
# Mistakes in a format.
# raises: KeyError
print("{a}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{".format())
# ---
# Mistakes in a format.
# raises: ValueError
print("}".format())
# ---
# Mistakes in a format.
# raises: ValueError
print("a}b".format())
# ---
# Mistakes in a format.
# raises: ValueError
print("{0".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0!}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0!x}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0!rx}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0[}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0[]}".format([1]))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0.}".format([1]))
# ---
# Mistakes in a format.
# raises: AttributeError
print("{0.a}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0[a]b}".format({"a": 1}))
# ---
# Mistakes in a format.
# raises: TypeError
print("{0[-1]}".format([1, 2]))
# ---
# Mistakes in a format.
# raises: IndexError
print("{0[5]}".format([1, 2]))
# ---
# Mistakes in a format.
# raises: KeyError
print("{0[k]}".format({}))
# ---
# Mistakes in a format.
# raises: TypeError
print("{0[0]}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{}{1}".format(1, 2))
# ---
# Mistakes in a format.
# raises: ValueError
print("{1}{}".format(1, 2))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:{1}}".format(1, 2))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0:{1:{2}}}".format(1, 2, 3))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0:}}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0:{}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{99999999999999999999}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0[99999999999999999999]}".format([1]))
# ---
# Mistakes in a format.
# raises: IndexError
print("{5}".format(1))
# ---
# Mistakes in a format.
# raises: KeyError
print("{0 }".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{a{b}}".format(a=1, b=2))
# ---
# Mistakes in a format.
# raises: ValueError
print("{!".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{!r".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{0..a}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{!é}".format(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{!\n}".format(1))
# ---
# Mistakes in a format.
# raises: TypeError
print("{:>5}".format(None))
# ---
# Mistakes in a format.
# raises: TypeError
print("{:x}".format([]))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:d}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:5x}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:=5}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:+}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:,}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:#}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:.}".format("a"))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:5sx}".format("a"))
# ---
# Mistakes in a format.
# raises: TypeError
print("a".__format__(1))
# ---
# Mistakes in a format.
# raises: ValueError
print("{:{}}".format("a", "zz"))
# ---
# Mistakes in a format.
# raises: KeyError
print("{ok} {}".format(1))
# ---
# `format` takes only text as a specification.
# raises: TypeError
print(format("a", 1))
# ---
# The width of a field is limited by the memory.
# raises: MemoryError
print("{:4611686018427387904}".format("a"))
# ---
# `__format__` must return a string.
# raises: TypeError
class Bad:
    def __format__(self, spec):
        return 1


print("{}".format(Bad()))
# ---
# `%` with one value, a tuple and nothing.
print("%s" % 1, "%s %s" % ("é", None), "é%s中%d" % ("ü", 5), "%s" % (1,), "%s" % ((1, 2),), "%s" % [1, 2], "a%%b" % (), "%s%%" % 5)
print("" % (), "a" % [], "a" % {}, "a" % {"b": 1}, "%s" % {"a": 1}, "a" % range(3))


class Pair(tuple):
    pass


print("%s-%s" % Pair(("a", "b")))
# ---
# `%` with a mapping.
class Items:
    def __getitem__(self, key):
        return "<" + key + ">"


print("%(a)s %(b)5s|%(a)r %%" % {"a": "é", "b": 2}, "%(a(b))s %()s" % {"a(b)": 1, "": 2})
print("%(x)s %(y)s" % Items(), "%s %(a)s" % {"a": 1})
# ---
# `%` asks a mapping for a key that it does not have.
class Default(dict):
    def __missing__(self, key):
        return key + "!"


print("%(x)s" % Default())
# ---
# `%` with integers.
for number in (0, 5, -5, 255, -255, 2 ** 70, True):
    print([form % (number,) for form in "%d|%i|%u|%5d|%-5d|%05d|%-05d|%+d|% d|%+ d".split("|")])
    print([form % (number,) for form in "%.3d|%8.3d|%08.3d|%-8.3d|%+.3d|%.0d|%+08.3d".split("|")])
    print([form % (number,) for form in "%x|%X|%o|%#x|%#X|%#o|%#8x|%#08x|%#-8x|%#.4x|%#8.3x|%#08.3x|%+#x".split("|")])
print("%ld %hd %Ld" % (1, 2, 3))
# ---
# `%` with floats.
for number in (1.0, -3.14159, 1e100, 12345, True, 0.5, 1e999 - 1e999, 1e999, -1e999):
    print([form % (number,) for form in "%f|%.2f|%08.2f|%-8.2f|%+.1e|%g|%G|%#g|%.0f|%#.0f|%F|%E|% f|%012f".split("|")])
print("%d %i" % (1.9, -2.9))
# ---
# `%` with text.
for text in ("", "a", "é中", "longer"):
    print([form % (text,) for form in "%s|%5s|%-5s|%.2s|%5.1s|%05s|%+s|%#s|%.0s|%r|%a|%8r|%.2r|%-9a".split("|")])
print("%c%c%c|%5c|%-5c|%05c|%.0c" % (65, "é", 0x1F600, "a", "b", "c", "d"))
# ---
# `*` takes a width from the values.
print("%*d|%-*d|%*d|%.*s|%.*s|%*.*s|" % (5, 3, 5, 3, -5, 3, 2, "abc", -1, "abc", 6, 1, "é"), "%*s|" % (True, ""))
print("%0*d" % (5, -3))
# ---
# `%` asks the values for their numbers and texts.
class Index:
    def __index__(self):
        return 65


class Int:
    def __int__(self):
        return 66


class Float:
    def __float__(self):
        return 1.5

    def __str__(self):
        return "Fé"

    def __repr__(self):
        return "Ré"


class Word(str):
    def __str__(self):
        return "word"


print("%d %x %c %d" % (Index(), Index(), Index(), Int()), "%s %r %a" % (Float(), Float(), Float()))
print("%s %r" % (Word("a"), Word("a")), Word("%s") % 1)
# ---
# `%` with a subclass of `int`.
class Number(int):
    def __str__(self):
        return "own"


print("%s %d %5x" % (Number(5), Number(5), Number(255)))
# ---
# `%` with a value that has only `__float__` or `__index__`.
class Float:
    def __float__(self):
        return 1.5


class Index:
    def __index__(self):
        return 65


print("%f %.1e %g" % (Float(), Float(), Index()))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%s" % (1, 2))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%s %s" % (1,))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%s %s" % 1)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%s" % ())
# ---
# Mistakes with `%`.
# raises: TypeError
print("" % 1)
# ---
# Mistakes with `%`.
# raises: TypeError
print("a" % "b")
# ---
# Mistakes with `%`.
# raises: TypeError
print("a" % None)
# ---
# Mistakes with `%`.
# raises: TypeError
print("a" % (1,))
# ---
# Mistakes with `%`.
# raises: TypeError
print("a" % int)
# ---
# Mistakes with `%`.
# raises: KeyError
print("%(a)s" % {"b": 1})
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a)s" % 1)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a)s" % "x")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a)s" % ({"a": 1},))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a)s" % [1])
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a)s %s" % {"a": 1})
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a)*d" % {"a": 1})
# ---
# Mistakes with `%`.
# raises: ValueError
print("%(a" % {"a": 1})
# ---
# Mistakes with `%`.
# raises: TypeError
print("%(a" % 1)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%d" % "a")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%i" % None)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%u" % b"1")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%x" % 1.5)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%X" % "a")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%o" % None)
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%d" % 1e999)
# ---
# Mistakes with `%`.
# raises: ValueError
print("%d" % (1e999 - 1e999))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%f" % "a")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%g" % None)
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%f" % 10 ** 400)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%c" % "ab")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%c" % "")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%c" % 1.5)
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%c" % -1)
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%c" % 0x110000)
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%c" % (2 ** 70))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%*d" % ("a", 3))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%*d" % (5,))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%*d" % 5)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%.*d" % (1.5, 3))
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%*d" % (2 ** 70, 3))
# ---
# Mistakes with `%`.
# raises: OverflowError
print("%.*d" % (2 ** 40, 3))
# ---
# Mistakes with `%`.
# raises: ValueError
print("%99999999999999999999d" % 3)
# ---
# Mistakes with `%`.
# raises: ValueError
print("%.9999999999d" % 3)
# ---
# Mistakes with `%`.
# raises: ValueError
print("%y" % 1)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%y" % ())
# ---
# Mistakes with `%`.
# raises: ValueError
print("%é" % 1)
# ---
# Mistakes with `%`.
# raises: ValueError
print("%" % 1)
# ---
# Mistakes with `%`.
# raises: ValueError
print("%5" % ())
# ---
# Mistakes with `%`.
# raises: TypeError
print("%*" % ())
# ---
# Mistakes with `%`.
# raises: TypeError
print("%5%" % ())
# ---
# Mistakes with `%`.
# raises: ValueError
print("%5%" % 1)
# ---
# Mistakes with `%`.
# raises: ValueError
print("%lld" % 1)
# ---
# Mistakes with `%`.
# raises: TypeError
print("%s %d %y" % ("a",))
# ---
# Mistakes with `%`.
# raises: TypeError
print("%d %y" % "a")
# ---
# Mistakes with `%`.
# raises: ValueError
print("é%b" % 1)
# ---
# Mistakes with `%`.
# raises: KeyError
print("%(a)y" % {})
# ---
# Mistakes with `%`.
# raises: ValueError
print("%(a)y" % {"a": 1})
# ---
# Mistakes with `%`.
# raises: ValueError
print("%d" % (10 ** 5000))
# ---
# Mistakes with `%`.
# raises: TypeError
print(1 % "a")
# ---
# Mistakes with `%`.
# raises: TypeError
print("%*y" % ("a", 1))
# ---
# Mistakes with `%`.
# raises: ValueError
print("%.99999999999y" % ())
# ---
# A result that is one whole string is the string itself, also if its class is a subclass.
class Word(str):
    pass


class Shown:
    def __init__(self, text):
        self.text = text

    def __str__(self):
        return self.text

    def __repr__(self):
        return self.text

    def __format__(self, spec):
        return self.text


word = Word("abc")
print(type(word % ()), word % () is word, word % {} is word, type(Word("") % ()), type(Word("a%%") % ()), type(Word("%s") % 1))
shown, nothing = Shown(word), Shown(Word(""))
for template in ("%s", "%r", "%a", "%2s", "%3s", "%4s", "%-4s", "%.3s", "%.2s", "%.9s", "%+s", "% s", "%#s", "%05s", " %s", "%s ", "%%%s", "%s%%", "%ls"):
    print(template, type(template % shown), type(template % word), type(template % nothing), template % shown)
# CPython turns a template with a tuple behind it into an f-string, so these are variables.
template = "%s%s"
for values in (("", shown), (shown, ""), (nothing, shown), (shown, nothing), ("", "")):
    print(type(template % values), template % values)
print(type("%(a)s" % {"a": shown}))
for template in ("{}", "{!s}", "{!r}", "{:5}", " {}", "{} ", "{{{}", "{}}}", "{0}", "{:{}}"):
    print(template, type(template.format(shown, 1)), type(template.format(nothing, 1)), type(template.format(word, 1)))
print(type("{}{}".format("", shown)), type("{}{}".format(shown, "")), type("{}{}".format(nothing, shown)))
print(type("{:{}}".format(shown, shown)), type("{:{}}".format("a", Shown(Word("5")))))
# ---
# The precision of an integer has a limit.
# raises: OverflowError
print("%.2147483645d" % 1)
# ---
# The precision of an integer has a limit.
# raises: OverflowError
print("%.2147483647x" % 1)
# ---
# The precision of an integer has a limit.
# raises: OverflowError
print("%.*o" % (2147483645, 1))
# ---
# The precision of an integer has a limit.
# raises: TypeError
print("%.2147483645d" % "a")
# ---
# The precision of an integer has a limit.
# raises: TypeError
print("%.2147483645x" % 1.5)
# ---
# The precision of an integer has a limit.
# raises: OverflowError
print("%.*d" % (2147483648, 1))
# ---
# The width in `%` is limited by the memory.
# raises: MemoryError
print("%4611686018427387904d" % 3)
# ---
# The width in `%` is limited by the memory.
# raises: MemoryError
print("%*s" % (2 ** 62, "a"))
# ---
# An error in `__str__` passes through.
# raises: TypeError
class Bad:
    def __str__(self):
        return 5


print("%s" % Bad())
# ---
# `__str__` can fail.
# raises: ZeroDivisionError
class Bad:
    def __str__(self):
        return 1 // 0


print("a {} b".format(Bad()))
# ---
# The errors about an argument name `None` and not its type.
# raises: TypeError
format(1, None)
# ---
# raises: TypeError
(1).__format__(None)
# ---
# raises: TypeError
"a".__format__(None)
# ---
# raises: TypeError
object().__format__(None)
# ---
# raises: TypeError
object().__format__(1)
# ---
# `ascii` of nested and of long text.
print(ascii(["é", "\x00", "\U0001f600'", b"\xff", {"ü": ("ß",)}]), len(ascii("é" * 50000)), ascii("a" * 60000 + "ö")[-6:])
