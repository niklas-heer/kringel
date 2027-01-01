def numbers(count):
    for i in range(count):
        yield i


def run():
    total = 0
    for value in numbers(100000):
        total += value
    return total


print(run())
