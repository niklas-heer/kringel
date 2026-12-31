def last(n):
    while n > 0:
        value = n
        n -= 1
    return value


print(last(2))
print(last(0))
