class Base:
    def __init__(self, values):
        self.total = 0
        for value in values:
            self.total += self.convert(
                value,
            )


class Derived(Base):
    def convert(self, value):
        return {
            1: 10,
            2: 20,
        }[value]


print(Derived((1, 2)).total)
Derived(
    [1, 2, 3],
)
