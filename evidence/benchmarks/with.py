class Counter:
    def __init__(self):
        self.count = 0

    def __enter__(self):
        return self.count

    def __exit__(self, kind=None, value=None, traceback=None):
        self.count += 1


def run():
    counter = Counter()
    total = 0
    for _ in range(50000):
        with counter as number:
            total += number
    return total, counter.count


print(run())
