i = 0
while i < 10:
    i += 1
    if i % 2 == 0:
        continue
    if i > 7:
        break
    print(i)
print("after", i)

# Both belong to the innermost loop.
row = 0
while row < 4:
    row += 1
    column = 0
    while True:
        column += 1
        if column == row:
            continue
        if column > 4:
            break
        print(row, column)
    if row == 2:
        continue
    print("row", row)


# `continue` skips no `else`.
i = 3
while i:
    i -= 1
    continue
    print("this must not run")
else:
    print("else")


def first_square_above(limit):
    n = 0
    while 1:
        n += 1
        if n * n <= limit:
            continue
        break
        print("this must not run")
    return n * n


print(first_square_above(0), first_square_above(99), first_square_above(100))
