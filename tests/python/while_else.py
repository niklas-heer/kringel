# `else` runs when the condition becomes false, but not after `break`.
i = 0
while i < 3:
    print(i)
    i += 1
else:
    print("finished", i)

while i < 10:
    if i == 5:
        break
    i += 1
else:
    print("this must not run")
print(i)

while False:
    print("this must not run")
else:
    print("no round")


def find_divisor(n):
    divisor = 2
    while divisor * divisor <= n:
        if n % divisor == 0:
            break
        divisor += 1
    else:
        return "prime"
    return divisor


print(find_divisor(2), find_divisor(97), find_divisor(91), find_divisor(100))


def leaves_with_return():
    while True:
        return "returned"
    else:
        return "this must not run"


print(leaves_with_return())

# A `break` in the `else` part leaves the outer loop.
outer = 0
while outer < 5:
    outer += 1
    inner = 0
    while inner < outer:
        inner += 1
    else:
        print("inner", inner)
        if inner == 3:
            break
else:
    print("this must not run")
print(outer)
