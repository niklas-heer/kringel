# Integers around the limits of 32, 48 and 64 bits, and far above them.
def around(value):
    print(value - 1, value, value + 1)
    print(-value - 1, -value, -value + 1)


around(2 ** 31)
around(2 ** 32)
around(2 ** 47)
around(2 ** 48)
around(2 ** 50)
around(2 ** 62)
around(2 ** 63)
around(2 ** 64)
around(2 ** 127)
around(2 ** 128)

big = 123456789012345678901234567890
print(big + big, big - big, big * big, big - (big - 1))
print(big // 7, big % 7, -big // 7, -big % 7, big // -7, big % -7)
print(big // big, big % big, 7 // big, 7 % big, -7 // big, -7 % big)
print(3 ** 200)
print((-3) ** 201)
print(-big, - -big, -(2 ** 63), -(-(2 ** 63)))

# Results that become small again.
print(2 ** 100 // 2 ** 99, 2 ** 100 - 2 ** 100 + 1, 2 ** 64 % 10)
print(big == big + 0, big == big + 1, big < big + 1, -big < big, big > 5, 5 > big)
print(2 ** 64 == 2 ** 64, 2 ** 64 != 2 ** 64, 2 ** 64 - 2 ** 64 == 0)
print(0xFFFFFFFFFFFFFFFFFFFF, -0x8000000000000000)

if big and not (big - big):
    print("only zero is false")


def factorial(n):
    return 1 if n < 2 else n * factorial(n - 1)


print(factorial(60))
total = 1
count = 0
while count < 300:
    total *= 3
    total += count
    count += 1
print(total)

# The longest number that Python prints.
print(10 ** 4299 % 7, 10 ** 4300 % 7)
print(10 ** 4299)
