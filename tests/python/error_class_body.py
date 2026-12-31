class Base:
    def __init__(self):
        self.value = self.compute()


print("before")


class Derived(
    Base,
):
    first = 1

    def compute(self):
        return [
            item.missing
            for item in (1, 2)
        ]

    class Inner:
        created = Base.__init__

    second = len(
        "a",
    ) + Inner.missing
