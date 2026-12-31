print()
print("")
print("text")
print("several", 1, True, None, "values")
print("", "")
print(" spaces ", "\ttab")
print("two\nlines", "carriage\rreturn", "null\0byte")
print('single', "double", '''triple
line''', "con" "cat" 'enated')
print("quotes: ' \" \\ \a\b\f\v")
print(r"raw \n text", "\x41\u00e9\U0001F368\N{BULLET}\101")
print("ä é ß 漢字 🥨 e\u0301")
print("continued \
line")
print(None, True, False, 0, -0, -1, 10 ** 25)
print(print)
print(print("inner"))
print(
    "over",
    "several",
    "lines",
)


def write(count):
    while count > 0:
        print("line", count)
        count -= 1


# More than one buffer of output.
write(2000)
