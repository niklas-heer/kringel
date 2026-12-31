def factorial(n):
    return 1 if n == 0 else n * factorial(n - 1)


def is_even(n):
    return True if n == 0 else is_odd(n - 1)


def is_odd(n):
    return False if n == 0 else is_even(n - 1)


def ackermann(m, n):
    if m == 0:
        return n + 1
    if n == 0:
        return ackermann(m - 1, 1)
    return ackermann(m - 1, ackermann(m, n - 1))


def hanoi(count, source, target, other):
    if count == 0:
        return 0
    moves = hanoi(count - 1, source, other, target)
    print(source, target)
    return moves + 1 + hanoi(count - 1, other, target, source)


def depth(n):
    # Each call has its own local.
    own = n
    if n > 0:
        below = depth(n - 1)
        return below + 1 if own == n else "wrong"
    return 0


print(factorial(0), factorial(20), factorial(30))
print(is_even(10), is_even(7), is_odd(301))
print(ackermann(2, 5))
print(hanoi(3, "a", "c", "b"))

# The module body and 999 calls are the most that fit.
print(depth(998))
