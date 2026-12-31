class Counter:
    def __init__(self):
        self.value = 0
    def add(self, amount):
        self.value += amount
        return self
def run():
    counter = Counter()
    for i in range(300000):
        counter.add(i)
    return counter.value
print(run())
