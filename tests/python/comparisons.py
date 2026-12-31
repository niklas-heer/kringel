def compare(left, right):
    print(left == right, left != right, left < right, left <= right, left > right, left >= right)


compare(1, 2)
compare(2, 2)
compare(3, 2)
compare(-1, 1)
compare(0, -0)

# Booleans are integers.
compare(True, 1)
compare(False, 1)
compare(True, False)
compare(True, 2 ** 70)

compare(2 ** 70, 2 ** 70)
compare(2 ** 70, 2 ** 71)
compare(-(2 ** 70), 2 ** 70)
compare(1, 2 ** 70)

# Kringel cannot order strings yet.
print("a" == "b", "a" == "a", "a" == "A", "" == "a", "abc" == "ab", "\u00e9" == "e\u0301")
print("a" != "b", "a" != "a", "a" != "A", "" != "a", "abc" != "ab", "\u00e9" != "\xe9")

# Values of different types are never equal, but this is not an error.
print(1 == "1", 1 != "1", None == 0, None != 0, None == None, None != None)
print("" == False, "" == None, print == print, print == 1, compare == compare, compare != print)

# The result is a value.
smaller = 1 < 2
print(smaller, smaller == True, smaller + 1, (1 < 2) == (2 < 3), not 1 == 2)
