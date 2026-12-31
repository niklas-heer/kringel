# Small integers with + - * // % ** and the assignments that use them.
print(7 + 5, 7 - 5, 7 * 5, 7 // 5, 7 % 5, 7 ** 5)
print(1 + 2 * 3, (1 + 2) * 3, 10 - 3 - 2, 2 ** 3 ** 2, -2 ** 2, (-2) ** 2)

# Division rounds down, and the remainder has the sign of the divisor.
print(7 // 2, -7 // 2, 7 // -2, -7 // -2)
print(7 % 2, -7 % 2, 7 % -2, -7 % -2)
print(0 // 5, 0 % 5, 0 // -5, 0 % -5, 6 // 3, -6 % 3)
print(0 ** 0, 0 ** 5, 1 ** 100, (-1) ** 101, 5 ** 0)
print(-5, - -5, -0, - - -5)

# Booleans count as 0 and 1.
print(True + True, True * 7, False - True, -True, 5 // True, 5 % True, True ** False)

total = 10
total += 5
total -= 3
total *= 4
total //= 5
total **= 3
total %= 100
print(total)


def in_function(value):
    value += 1
    value *= value
    value -= 3
    value //= 2
    value %= 7
    return value


print(in_function(4), in_function(-9), in_function(True))
print(0x1F, 0o17, 0b101, 1_000_000)
