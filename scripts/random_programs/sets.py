"""Sets of plain integers and strings, with everything that changes or combines them.

Python promises no order for a set. So a program prints only sorted sets, sizes and answers, and
never the item that `pop` takes. The order of the items cannot change any result here.
"""
START = '''\
def show(x): return type(x).__name__, sorted(x, key=repr)
'''
CHANGES = ["update", "intersection_update", "difference_update", "symmetric_difference_update"]
RESULTS = ["union", "intersection", "difference", "symmetric_difference"]
ANSWERS = ["isdisjoint", "issubset", "issuperset"]
OPERATORS = ["|", "&", "-", "^"]
COMPARISONS = ["<", "<=", ">", ">=", "==", "!="]


class Generator:
    def __init__(self, random):
        self.random = random
        self.pick = random.choice
        # Few different items, so that two sets often share some.
        items = [*range(-2, 12), 2**70, -2**40]
        self.items = [repr(item) for item in self.pick([items, [*"abcdefg", "", "é", "ab"], [*range(5), *"abcd", None, (1, 2), 1.5, True]])]
        self.sets, self.fixed = ["a", "b", "c"], ["d"]

    def item(self):
        return self.pick(self.items)

    def several(self, most=6):
        return ", ".join(self.item() for _ in range(self.random.randint(0, most)))

    def any_set(self):
        """A variable or a new set."""
        return self.pick([*self.sets, *self.sets, *self.fixed, self.new_set()])

    def new_set(self):
        several = self.several()
        return self.pick([f"{{{several}}}" if several else "set()", f"set([{several}])", f"frozenset([{several}])", f"{{x for x in [{several}]}}", "set()", "a.copy()", "set(b)"])

    def iterable(self):
        several = self.several()
        return self.pick([self.any_set(), self.any_set(), f"[{several}]", f"({several},)" if several else "()", f"dict.fromkeys([{several}])", f"iter([{several}])", "range(4)", "'abc'", "a"])

    def statement(self):
        name, kind = self.pick(self.sets), self.random.randrange(16)
        if kind < 2:
            return [f"{name}.add({self.item()})"]
        if kind < 4:
            return [f"print({name}.discard({self.item()}))"]
        if kind == 4:
            item = self.item()
            return [self.pick([f"{name}.remove({item})", f"if {item} in {name}: {name}.remove({item})"])]
        if kind == 5:
            # The item stays secret, because it depends on the order.
            # On one line, no step gets lost when a failing statement is removed.
            return [f"x = {name}.pop(); print(x in {name}, len({name})); " + self.pick([f"{name}.add(x)", f"{name}.clear()", f"{name} |= {{x}}"])]
        if kind == 6:
            return [f"{name}.{self.pick(CHANGES)}({', '.join(self.iterable() for _ in range(self.pick([1, 1, 1, 2, 0])))})"]
        if kind == 7:
            return [f"{name} {self.pick(OPERATORS)}= {self.any_set()}"]
        if kind == 8:
            return [f"{name}.{self.pick(CHANGES)}({self.iterable()})"]
        if kind < 11:
            return [f"print(show({self.any_set()} {self.pick(OPERATORS)} {self.any_set()}))"]
        if kind == 11:
            return [f"print(show({self.any_set()}.{self.pick(RESULTS)}({', '.join(self.iterable() for _ in range(self.pick([1, 1, 2, 0])))})))"]
        if kind == 12:
            return [f"print({self.any_set()} {self.pick(COMPARISONS)} {self.any_set()}, {self.any_set()}.{self.pick(ANSWERS)}({self.iterable()}))"]
        if kind == 13:
            return [f"print({self.item()} in {self.any_set()}, {self.item()} not in {self.any_set()}, bool({self.any_set()}), hash({self.new_set()} and d) == hash(d))"]
        if kind == 14:
            keys = f"dict.fromkeys([{self.several()}])"
            return [f"print(show({keys}.keys() {self.pick(OPERATORS)} {self.any_set()}), {keys}.keys() {self.pick(COMPARISONS)} {self.any_set()}, {keys}.keys().isdisjoint({self.iterable()}))"]
        return [self.pick([
            f"{name}.clear()", f"{name} = {self.pick(self.sets)}", f"{name} = {self.new_set()}", f"{name} = set({self.iterable()})", f"{name} = {self.any_set()}.copy()", f"d = frozenset({self.iterable()})",
            f"{name} = {{*{self.iterable()}, *{self.iterable()}}}", f"{name} = {{x for x in {self.any_set()} if x in {self.any_set()}}}", f"print({name} is {self.pick(self.sets)}, len({name}))",
            f"for x in sorted({name}, key=repr): {name}.discard(x); {name}.add({self.item()})",
        ])]

    def program(self):
        lines = [f"a, b, c = {{{self.several(8)}, 1}}, set([{self.several()}]), {{{self.item()}}}".replace("{, ", "{"), f"d = frozenset([{self.several()}])"]
        for _ in range(self.random.randint(8, 20)):
            lines += self.statement()
            if self.random.random() < 0.6:
                lines.append("print(show(a), show(b), show(c))")
        return START + "\n".join([*lines, "print(show(a), show(b), show(c), show(d))"]) + "\n"


def create(random):
    return Generator(random).program()
