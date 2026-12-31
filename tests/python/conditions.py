def size(n):
    if n < 0:
        return "negative"
    elif n == 0:
        return "zero"
    elif n < 10:
        if n % 2 == 0:
            return "small and even"
        return "small and odd"
    else:
        return "large"


print(size(-5), size(0), size(4), size(5), size(10), size(2 ** 100))

if 1:
    print("a number is enough")
if 0:
    print("this must not run")
if None:
    print("this must not run")
elif "":
    print("this must not run")
else:
    print("else")

# Without a matching branch, nothing happens.
if False:
    pass
elif False:
    pass

print("yes" if 1 < 2 else "no", "yes" if 1 > 2 else "no")
print("a" if False else "b" if False else "c")
print((1 if True else 2) + (3 if False else 4))
print(1 if True else 2 + 100)


def only_one_side(flag):
    result = print("left") if flag else print("right")
    return result


print(only_one_side(1), only_one_side(0))

if not 1 == 2 and (3 > 2 or 1 // 0):
    print("short")
if True: print("in one line"); print("and again")
