# `find` and its relatives count characters, not bytes.
for text in ("abcabc", "aéb中aéb中", "\U0001f600x\U0001f600x", ""):
    for part in ("", "a", "b", "bc", "b中", "é", "x", "x\U0001f600", "abcabcabc"):
        print(text.find(part), text.rfind(part), text.count(part), part in text)
# ---
# The bounds of a search are like those of a slice.
text = "aéaéaé"
for start in (None, 0, 1, 3, 6, 7, -1, -4, -99, 2 ** 70):
    for end in (None, 0, 2, 5, 6, 99, -1, -5, -99, -2 ** 70):
        print(
            text.find("é", start, end), text.rfind("é", start, end), text.count("é", start, end),
            text.find("", start, end), text.rfind("", start, end), text.count("", start, end),
            text.startswith("aé", start, end), text.endswith("é", start, end),
            text.startswith("", start, end),
        )
# ---
# `count` does not count parts that overlap.
print("aaaaa".count("aa"), "aaaa".count("aaa"), "ééé".count("éé"), "abc".count("", 1), "é".count(""))
# ---
# `index` and `rindex` return positions of characters.
print("é中a".index("a"), "a中a".rindex("a"), "abc".index("", 3), "abcb".index("b", 2), "éa".rindex("é", 0, 1))
# ---
# A position can be any object with `__index__`, and `True`.
class Two:
    def __index__(self):
        return 2


print("abab".find("a", True), "ab" * Two(), Two() * "é", "abcd"[Two()], "abcd"[Two():], "a".ljust(Two()) + "|")
# ---
# `index` needs the part to be there.
# raises: ValueError
print("abc".index("d"))
# ---
# `index` needs the part to be there.
# raises: ValueError
print("abc".rindex("a", 1))
# ---
# `index` needs the part to be there.
# raises: ValueError
print("é".index("é", 1))
# ---
# `index` needs the part to be there.
# raises: ValueError
print("abc".index("", 4))
# ---
# The part must be a string.
# raises: TypeError
print("a".find(1))
# ---
# The part must be a string.
# raises: TypeError
print("a".count(None))
# ---
# The part must be a string.
# raises: TypeError
print("a".rindex(b"a"))
# ---
# The part must be a string.
# raises: TypeError
print(1 in "a")
# ---
# The part must be a string.
# raises: TypeError
print("a".find())
# ---
# The part must be a string.
# raises: TypeError
print("a".find("a", 1, 2, 3))
# ---
# The part must be a string.
# raises: TypeError
print("a".find("a", "b"))
# ---
# The part must be a string.
# raises: TypeError
print("a".find(1, "b"))
# ---
# The part must be a string.
# raises: TypeError
print("a".find("a", start=1))
# ---
# `startswith` and `endswith` accept a tuple.
for text in ("prefix", "préfix", ""):
    print(text.startswith("pr"), text.startswith(("x", "pré")), text.startswith(()), text.startswith(""))
    print(text.endswith("fix"), text.endswith(("é", "ix")), text.endswith(("", 1)), text.endswith("éfix"))
print("a".startswith(("a", 1)))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".startswith(1))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".endswith(["a"]))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".startswith((1, "a")))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".endswith(("b", None)))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".startswith())
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".startswith("a", []))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".startswith("a", start=1))
# ---
# Everything else is no prefix.
# raises: TypeError
print("a".startswith(1, 5))
# ---
# `split` at spaces ignores empty parts.
for text in ("", " ", "a", " a  b\tc\n", "é\u3000中\xa0x", "a\x1cb\x1fc\x85d", "a b c d", "\u200ba b"):
    for limit in (-1, 0, 1, 2, 9):
        print(text.split(None, limit), text.rsplit(maxsplit=limit))
    print(text.split(), text.rsplit(None))
# ---
# `split` with a separator keeps empty parts.
for text in ("", ",", "a", "a,b,,c,", ",,,", "é,中,\U0001f600", "a--b---c--"):
    for separator in (",", ",,", "--", "é", "\U0001f600"):
        for limit in (-1, 0, 1, 2):
            print(text.split(separator, limit), text.rsplit(separator, limit))
        print(text.split(separator), text.rsplit(sep=separator))
# ---
# Wrong arguments of `split`.
# raises: ValueError
print("a".split(""))
# ---
# Wrong arguments of `split`.
# raises: ValueError
print("a".rsplit(""))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".split(1))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".split(b"a"))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".split(None, "x"))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".split(1, "x"))
# ---
# Wrong arguments of `split`.
# raises: OverflowError
print("a".split(None, 2 ** 70))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".split("a", 1, 2))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".split("a", limit=2))
# ---
# Wrong arguments of `split`.
# raises: TypeError
print("a".rsplit("a", None))
# ---
# `splitlines` knows more ends of lines than `\\n`.
for text in ("", "a", "a\n", "a\nb", "a\r\nb\rc\n\n", "a\vb\fc\x1cd\x1de\x1ef\x1fg", "é\x85中\u2028x\u2029", "\r\n", "\n\r"):
    print(text.splitlines(), text.splitlines(True), text.splitlines(keepends=0), text.splitlines("yes"))
# ---
# Wrong arguments of `splitlines`.
# raises: TypeError
print("a".splitlines(1, 2))
# ---
# Wrong arguments of `splitlines`.
# raises: TypeError
print("a".splitlines(keep=1))
# ---
# `partition` splits at the first place, `rpartition` at the last one.
for text in ("", "a.b.c", "abc", ".", "é中é", "aaa"):
    for separator in (".", "é", "aa", "中é"):
        print(text.partition(separator), text.rpartition(separator))
# ---
# Wrong arguments of `partition`.
# raises: ValueError
print("a".partition(""))
# ---
# Wrong arguments of `partition`.
# raises: ValueError
print("a".rpartition(""))
# ---
# Wrong arguments of `partition`.
# raises: TypeError
print("a".partition(1))
# ---
# Wrong arguments of `partition`.
# raises: TypeError
print("a".rpartition(None))
# ---
# Wrong arguments of `partition`.
# raises: TypeError
print("a".partition())
# ---
# `strip` removes spaces or a set of characters.
for text in ("", "  a b  ", "\t\x1c\x85é\u3000", "xxaxx", "éxé", "\u200b a"):
    print([text.strip(), text.lstrip(), text.rstrip()])
    print([text.strip("x"), text.lstrip("éx"), text.rstrip("xé"), text.strip(""), text.strip(None)])
# ---
# Wrong arguments of `strip`.
# raises: TypeError
print("a".strip(1))
# ---
# Wrong arguments of `strip`.
# raises: TypeError
print("a".lstrip(b""))
# ---
# Wrong arguments of `strip`.
# raises: TypeError
print("a".rstrip(["a"]))
# ---
# Wrong arguments of `strip`.
# raises: TypeError
print("a".strip("a", "b"))
# ---
# Wrong arguments of `strip`.
# raises: TypeError
print("a".strip(chars="a"))
# ---
# `removeprefix` and `removesuffix` remove one part at most.
for text in ("", "aab", "baa", "éaé", "a"):
    for part in ("", "a", "é", "aab", "xaab"):
        print([text.removeprefix(part), text.removesuffix(part)])
# ---
# Wrong arguments of `removeprefix`.
# raises: TypeError
print("a".removeprefix(1))
# ---
# Wrong arguments of `removeprefix`.
# raises: TypeError
print("a".removesuffix(b""))
# ---
# Wrong arguments of `removeprefix`.
# raises: TypeError
print("a".removeprefix(None))
# ---
# Wrong arguments of `removeprefix`.
# raises: TypeError
print("a".removesuffix())
# ---
# `join` accepts every iterable of strings.
print(",".join([]), ",".join(["a"]), ",".join(("a", "é", "")), "é".join("abc"), "".join({"x": 1, "y": 2}))
print("-".join(["中", "b", "", "中"]), len("é".join("a" * 1000)))


class Letters:
    def __getitem__(self, index):
        return "abc"[index]


class Word(str):
    pass


print("".join(Letters()), type("".join([Word("a")])), type(Word(",").join(["a", "b"])))
# ---
# `join` gets its strings from an iterator that creates them.
class Numbers:
    def __getitem__(self, index):
        return "abcdefghi"[index] + str(index)


print(" ".join(Numbers()))
# ---
# `join` accepts nothing else.
# raises: TypeError
print(",".join(1))
# ---
# `join` accepts nothing else.
# raises: TypeError
print(",".join([1]))
# ---
# `join` accepts nothing else.
# raises: TypeError
print(",".join(["a", "b", None]))
# ---
# `join` accepts nothing else.
# raises: TypeError
print(",".join(["a", b"b"]))
# ---
# `join` accepts nothing else.
# raises: TypeError
print(",".join())
# ---
# `join` accepts nothing else.
# raises: TypeError
print(",".join([], []))
# ---
# `replace` replaces parts that do not overlap.
for text in ("", "aaaa", "abcabc", "éaéa", "中"):
    for old in ("", "a", "aa", "é", "abc", "中"):
        for new in ("", "b", "é", "long 中"):
            print([text.replace(old, new), text.replace(old, new, 1), text.replace(old, new, 0), text.replace(old, new, 3)])
print("aaa".replace("a", "b", -5), "aaa".replace("a", "b", True))
# Many matches (>32 spills offsets), overlapping, emoji UTF-8, and subclass unchanged.
many = "ab" * 60
print(many.replace("a", "X"), many.replace("ab", "Z"), many.replace("ab", "Z", 40), many.replace("ab", "Z", -3))
print("aaaaa".replace("aa", "X"), "aaaa".replace("aa", "aaa", 1), "aaaa".replace("aa", "aaa", 0))
emoji = "\U0001f600a\U0001f600\U0001f600中"
print(emoji.replace("\U0001f600", "é"), emoji.replace("", "|"), emoji.replace("", "|", 2), emoji.replace("", "|", 0))
# Repetitive prefixes trigger the Two-Way fallback after partial matches, for both ASCII and UTF-8.
print(("a" * 30 + "b" + "a" * 30 + "b").replace("aaab", "X"))
print(("é" * 25 + "中" + "é" * 25 + "中").replace("éé中", "Y"))
class Word(str):
    pass
sw = Word("hello")
print(type(sw.replace("z", "y")), type(sw.replace("l", "x", 0)), type(sw.replace("l", "l")), type(sw.replace("", "")), type(sw.replace("l", "x")))
# ---
# Wrong arguments of `replace`.
# raises: TypeError
print("a".replace("a"))
# ---
# Wrong arguments of `replace`.
# raises: TypeError
print("a".replace("a", 1))
# ---
# Wrong arguments of `replace`.
# raises: TypeError
print("a".replace(None, "a"))
# ---
# Wrong arguments of `replace`.
# raises: TypeError
print("a".replace("a", "b", "c"))
# ---
# Wrong arguments of `replace`.
# raises: OverflowError
print("a".replace("a", "b", 2 ** 70))
# ---
# Wrong arguments of `replace`.
# raises: TypeError
print("a".replace("a", "b", count=1))
# ---
# Wrong arguments of `replace`.
# raises: TypeError
print("a".replace("a", "b", 1, 2))
# ---
# Padding counts characters.
for text in ("", "a", "ab", "é中", "\U0001f600"):
    for width in (-1, 0, 1, 2, 3, 4, 5, 8):
        print([text.center(width), text.ljust(width), text.rjust(width), text.zfill(width)])
        print([text.center(width, "é"), text.ljust(width, "\U0001f600"), text.rjust(width, "*")])
print("-5".zfill(5), "+5".zfill(5), "--5".zfill(5), "-é".zfill(4), "-".zfill(3), " -5".zfill(5))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".center())
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".center("a"))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".center(5, "ab"))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".ljust(5, ""))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".rjust(5, 1))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".center(5, None))
# ---
# Wrong arguments of the padding methods.
# raises: OverflowError
print("a".rjust(2 ** 70))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".zfill("a"))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".zfill())
# ---
# Wrong arguments of the padding methods.
# raises: OverflowError
print("a".zfill(2 ** 70))
# ---
# Wrong arguments of the padding methods.
# raises: TypeError
print("a".zfill(None))
# ---
# `expandtabs` starts a new column after each line.
for text in ("", "\t", "a\tb", "abc\td\n\te\r\tf", "é\t中\t", "12345678\t9", "\t\t"):
    print([text.expandtabs(), text.expandtabs(4), text.expandtabs(0), text.expandtabs(-1), text.expandtabs(tabsize=1)])
# ---
# Wrong arguments of `expandtabs`.
# raises: TypeError
print("a".expandtabs("a"))
# ---
# Wrong arguments of `expandtabs`.
# raises: OverflowError
print("a".expandtabs(2 ** 70))
# ---
# Wrong arguments of `expandtabs`.
# raises: TypeError
print("a".expandtabs(1, 2))
# ---
# Wrong arguments of `expandtabs`.
# raises: TypeError
print("a".expandtabs(size=1))
# ---
# Changes of case.
for text in ("", "a", "hello World", "ÀÉ straße", "ǆ ǅ Ǆ", "ŉ ﬁ ﬃ", "İı", "ΑΣ ΑΣΑ Σ ΑΣ. σς Α\u0301Σ\u0301", "they're 3rd-x A1b", "ა Ა", "ᾳ ᾼ ᾷ", "中\U0001f600", "\U00010400\U00010428"):
    print([text.upper(), text.lower(), text.capitalize(), text.title(), text.swapcase()])
# ---
# The tests of characters.
for text in ("", "a", "A", "aB", "Ab Cd", "1", "a1", "²", "½", "一", "Ⅷ", "ⅷ", "٣", " ", "\t\x1c", "\u3000", "é", "ǅ", "ǅa", "Ⓐ", "a\u0301", "\n", "\xa0", "_", "_a1", "1a", "a b", "中", "ª", "A1", "a\u200b"):
    print(
        text.isalpha(), text.isalnum(), text.isdecimal(), text.isdigit(), text.isnumeric(), text.isspace(),
        text.islower(), text.isupper(), text.istitle(), text.isascii(), text.isprintable(), text.isidentifier(),
    )
# ---
# These methods take no arguments.
# raises: TypeError
print("a".upper(1))
# ---
# These methods take no arguments.
# raises: TypeError
print("a".isdigit(1))
# ---
# These methods take no arguments.
# raises: TypeError
print("a".title(x=1))
# ---
# These methods take no arguments.
# raises: TypeError
print(str.upper())
# ---
# These methods take no arguments.
# raises: TypeError
print(str.upper(1))
# ---
# `encode` turns text into bytes.
print("aé中".encode(), "aé".encode("latin-1"), "abc".encode("ascii"), "aé".encode("ascii", "ignore"))
print("aé中".encode(errors="replace", encoding="latin-1"), "".encode("ascii"))
# ---
# Wrong arguments of `encode`.
# raises: UnicodeEncodeError
print("é".encode("ascii"))
# ---
# Wrong arguments of `encode`.
# raises: UnicodeEncodeError
print("é中".encode("latin-1"))
# ---
# Wrong arguments of `encode`.
# raises: TypeError
print("a".encode(1))
# ---
# Wrong arguments of `encode`.
# raises: TypeError
print("a".encode("utf-8", 1))
# ---
# Wrong arguments of `encode`.
# raises: TypeError
print("a".encode(None))
# ---
# Wrong arguments of `encode`.
# raises: LookupError
print("a".encode("nothing"))
# ---
# Wrong arguments of `encode`.
# raises: TypeError
print("a".encode("utf-8", "strict", 1))
# ---
# Wrong arguments of `encode`.
# raises: LookupError
print("é".encode("ascii", "nothing"))
# ---
# `+` and `*`.
print("a" + "b", "é" + "", "" + "中", "ab" * 3, 3 * "é", "a" * 0, "a" * -1, "a" * True, "" * 2 ** 62)
text = "a"
text += "é"
text *= 3
print(text, len(text), len("é" * 10000), len("ab" * 5000), ("é" * 10000)[9999])
# ---
# A long text grows in a loop.
text = ""
for i in range(2000):
    text += str(i)
    if i % 500 == 0:
        text += "é"
print(len(text), text.count("9"), text[-5:], text.find("1999"))
# ---
# Wrong operands.
# raises: TypeError
print("a" + 1)
# ---
# Wrong operands.
# raises: TypeError
print(1 + "a")
# ---
# Wrong operands.
# raises: TypeError
print("a" * 2.0)
# ---
# Wrong operands.
# raises: TypeError
print("a" * "b")
# ---
# Wrong operands.
# raises: TypeError
print("a" * None)
# ---
# Wrong operands.
# raises: TypeError
print("a" - "b")
# ---
# Wrong operands.
# raises: OverflowError
print("a" * 2 ** 70)
# ---
# Wrong operands.
# raises: TypeError
print("a" < 1)
# ---
# Wrong operands.
# raises: TypeError
print("a".__add__(1))
# ---
# Wrong operands.
# raises: TypeError
print(None + "a")
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("a" * 2 ** 62)
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("é" * 2 ** 62)
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("a".center(2 ** 62))
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("a".ljust(2 ** 62, "é"))
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("a".rjust(2 ** 62))
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("a".zfill(2 ** 62))
# ---
# A text that would be too large raises an error before it takes memory.
# raises: MemoryError
print("a" * 2 ** 62)
# ---
# The length of a repeated text must fit into a number.
# raises: OverflowError
print("ab" * 2 ** 62)
# ---
# A slice counts characters.
for text in ("", "a", "abcdef", "é中a\U0001f600b"):
    for start in (None, 0, 1, 3, -1, -3, 99, -99):
        for stop in (None, 0, 2, 4, -1, -2, 99, -99):
            print([text[start:stop], text[start:stop:2], text[start:stop:-1], text[start:stop:-3], text[start:stop:99]])
print("abc"[2 ** 70:], "abc"[:2 ** 70], "abc"[::2 ** 70], "abc"[::-2 ** 70])
# ---
# One character.
text = "é中a\U0001f600"
print([text[i] for i in range(4)], [text[-i] for i in range(1, 5)], text[True], len(text))
print("abc"[0], "abc"[-1], list(text), list("abc"))
# ---
# Wrong positions.
# raises: IndexError
print("abc"[3])
# ---
# Wrong positions.
# raises: IndexError
print("abc"[-4])
# ---
# Wrong positions.
# raises: IndexError
print(""[0])
# ---
# Wrong positions.
# raises: IndexError
print("é"[1])
# ---
# Wrong positions.
# raises: TypeError
print("abc"["a"[0]])
# ---
# Wrong positions.
# raises: TypeError
print("abc"[1:"a"])
# ---
# Wrong positions.
# raises: ValueError
print("abc"[::0])
# ---
# Wrong positions.
# raises: IndexError
print("abc"[2 ** 70])
# ---
# Comparison goes by the numbers of the characters.
for left in ("", "a", "ab", "b", "é", "\uffff", "\U0001f600"):
    print([(left < right, left <= right, left == right, left != right, left > right, left >= right)
           for right in ("", "a", "abc", "é", "\U0001f600")])
print("a" == 1, "a" != None, "a" == b"a", hash("aé") == hash("a" + "é"), {"é": 1}["é"])
# ---
# `str` of any object, and `str` with an encoding.
print([str(), str(1), str(-2 ** 47), str(2 ** 63), str(None), str("é"), str(b"a"), str(object=5)])
print([str(b"a\xc3\xa9", "utf-8"), str(b"\xff", errors="replace"), str(b"\xe9", encoding="latin-1"), str(encoding="x")])


class Word(str):
    pass


word = Word(b"\xc3\xa9", "utf-8")
print(word, type(word), type(Word(5)), len(word), type(word + "a"), type(word[:]), type(word.strip()), type(str(word)))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str("a", "utf-8"))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(1, "utf-8"))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(None, "utf-8"))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(b"a", 1))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(b"a", "utf-8", 1))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(encoding=1))
# ---
# Wrong arguments of `str`.
# raises: LookupError
print(str(b"a", "nothing"))
# ---
# Wrong arguments of `str`.
# raises: UnicodeDecodeError
print(str(b"\xff", "utf-8"))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(1, 2, 3, 4))
# ---
# Wrong arguments of `str`.
# raises: TypeError
print(str(x=1))
# ---
# `repr` and `ascii` escape by the rules of Python.
for text in ("a'b", 'a"b', "a'\"b", "\\", "\n\r\t", "\x00\x1b\x7f", "é\xad\xa0", "\u200b\ud7ff\ue000", "\U0001f600\U000e0001", "e\u0301"):
    print(repr(text), text.__repr__(), "%a" % text, "{!a}".format(text))
# ---
# Methods of a subclass return plain strings.
class Word(str):
    def __str__(self):
        return "own"


word = Word("Ab")
print(type(word.strip()), type(word.replace("x", "y")), type(word.ljust(1)), type(word.center(9)), type(word * 1))
print(word.upper(), word.partition("x"), type(word.partition("x")[0]), word.split(), type(word.split()[0]))
print(type(word.expandtabs()), type(word.zfill(1)), type(word.removeprefix("x")), type(word[0:]), type(word.format()))
# ---
# `partition` returns the separator itself, also if its class is a subclass of `str`.
class Word(str):
    pass


comma = Word(",")
for text in ("a,b,c", "é,", Word("a,b")):
    first, last = text.partition(comma), text.rpartition(comma)
    print(first, last, [type(part) for part in first + last], first[1] is comma, last[1] is comma)
print("a".partition(comma), [type(part) for part in "a".partition(comma)])
# `split` returns the text itself if the separator is longer or has larger characters.
for text in ("", "a", "ab", "é", "éa", "中", "中b", "\U0001f600"):
    for separator in ("b", "ab", "bbb", "é", "中", "\U0001f600"):
        parts = Word(text).split(separator) + Word(text).rsplit(separator, 0)
        print(parts, [type(part) for part in parts])
print([type(part) for part in "a,b".split(comma)], type("a".join([comma, comma])), type("a,b".replace(comma, comma)))
# ---
# `strip` with long sets of characters.
letters = "abcdefghijklmnopqrstuvwxyz"
for others in ("", "é", "中\U0001f600", "\x7f\x80\u07ff\uffff\U0010ffff"):
    characters = letters + others
    for text in ("", "a", "abcXcba", "X", "éaXaé", "中\U0001f600X\U0001f600", "\x7fX\x80", "\u07ffX\uffff", "\U0010ffffX", "ABC", "éé"):
        print("%a" % text.strip(characters), "%a" % text.lstrip(characters), "%a" % text.rstrip(characters))
print("aXb".strip("ab" * 50000), len(("a" * 50000).strip("b" * 50000 + "a")), len(("é" * 50000).strip("中" * 50000 + "é")))
# ---
# The error handler `backslashreplace`.
for text in ("", "a", "aé", "中\U0001f600b", "\x80\xff\u0100"):
    print(text.encode("ascii", "backslashreplace"), text.encode("latin-1", "backslashreplace"), text.encode("utf-8", "backslashreplace"))
print(len(("\U0001f600" * 5000).encode("ascii", "backslashreplace")))
for data in (b"", b"a", b"a\xffb", b"\xe4\xb8", b"\xe4\xb8\xadz\xc3", b"\xf0\x9f\x98\x80\x80"):
    print("%a" % (str(data, "utf-8", "backslashreplace")), "%a" % (str(data, "ascii", "backslashreplace")), "%a" % (str(data, "latin-1", "backslashreplace")))
# ---
# `+` for two strings, and everything next to it that is not two plain strings.
s, e, u = "ab", "", "é中"
print(s + s, s + e, e + s, e + e, u + s, s + u, u + u, len(u + s), (u + s)[1], len(s + u))
print((s + e) is s, (e + s) is s)
t = s
t += s
t += u
print(t, s, len(t), hash(t) == hash("ababé中"), t == "ababé中", {t: 1}["abab" + "é中"])
# ---
class T(str):
    def __add__(self, other): return "add"
    def __radd__(self, other): return "radd"
class U(str): pass
class I(str):
    def __iadd__(self, other): return "iadd"
a = "x"
print(a + T("y"), T("y") + a, T("y") + T("z"), a + U("y"), U("y") + a, type(U("y") + "").__name__, type("" + U("y")).__name__)
b = a
b += T("y")
c = I("y")
c += a
d = U("q")
d += a
print(b, c, d, type(d).__name__)
# ---
class R:
    def __radd__(self, other): return ("radd", other)
print("a" + R())
x = "a"
x += R()
print(x)
# ---
# raises: TypeError
"a" + 1
# ---
# raises: TypeError
x = "a"
x += b"b"
# ---
# raises: TypeError
1 + "a"
# ---
# `str(number)` has a short way for small integers.
print(str(0), str(7), str(-7), str(10), str(-10), str(99), str(100), str(1234567890), str(-1234567890))
for number in (2 ** 46, 2 ** 47 - 1, 2 ** 47, 2 ** 48, 2 ** 63, 2 ** 64, 2 ** 100):
    print(str(number), str(-number), str(number - 1), str(-number - 1), len(str(number)))
print(str(True), str(False), str(None), str(1.0), str(-0.0), str(), repr(str("a")), str([1]))
# ---
class N(int): pass
class M(int):
    def __str__(self): return "text"
class P(int):
    def __repr__(self): return "own"
print(str(N(5)), str(M(5)), str(P(5)), type(str(N(5))).__name__)
# ---
class S(str): pass
class T(str):
    def __new__(cls, value): return "new" + str(value)
class V(str):
    def __init__(self, value): self.value = value
print(S(5), type(S(5)).__name__, T(5), V(5), V(5).value, type(V(5)).__name__)
# ---
class Meta(type):
    def __call__(cls, *a): return ("called", *a)
class C(metaclass=Meta): pass
text = str
print(text(5), C(5), [str(i) for i in range(12)], str(*[5]), str(object=5))
def str(x): return ["own", x]
print(str(5), text(5))
# ---
# raises: TypeError
str(5, "utf-8")
# ---
# raises: UnboundLocalError
def f():
    str(x)
    x = 5
f()
# ---
# raises: UnboundLocalError
def f():
    s = "a" + x
    x = "b"
f()
