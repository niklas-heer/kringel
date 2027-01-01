"""Operators and comparisons between a class and its subclasses.

Python asks the right side first if its class is a subclass of the class of the left side and has
its own method. So each class here defines each method or not, and each method says who was asked.
Some answer with `NotImplemented`, so the other side has its turn.
"""
START = '''\
def show(x):
    if isinstance(x, (A, O)): return type(x).__name__
    return x
'''
OPERATORS = {"+": "add", "-": "sub", "*": "mul", "/": "truediv", "//": "floordiv", "%": "mod", "@": "matmul", "&": "and", "|": "or", "^": "xor", "**": "pow", "<<": "lshift", ">>": "rshift"}
COMPARISONS = {"<": "lt", "<=": "le", ">": "gt", ">=": "ge", "==": "eq", "!=": "ne"}
MIRRORED = {"lt": "gt", "gt": "lt", "le": "ge", "ge": "le", "eq": "ne", "ne": "eq"}
# What a class starts from, and the values that fit to it.
BASES = {"": ["1", "'a'", "None"], "int": ["3", "2.5", "True", "-1"], "float": ["1.5", "2"], "str": ["'a'", "'b'", "2"], "list": ["[1]", "[]", "2"], "tuple": ["(1,)", "()"], "dict": ["{1: 2}", "{}"]}
VALUES = {"": "", "int": "2", "float": "0.5", "str": "'ab'", "list": "[1, 2]", "tuple": "(1, 2)", "dict": "{1: 2}"}


def create(random):
    base = random.choice(["", "", "", *BASES])
    operators = random.sample(sorted(OPERATORS), 2)
    comparisons = random.sample(sorted(COMPARISONS), 2)
    names = [f"__{start}{OPERATORS[operator]}__" for operator in operators for start in ("", "r", "r", "i")]
    names += [f"__{name}__" for operator in comparisons for name in (COMPARISONS[operator], MIRRORED[COMPARISONS[operator]])]

    def methods(owner, chance):
        lines = []
        for name in dict.fromkeys(names):
            if random.random() > chance:
                continue
            if random.random() < 0.1:
                # `O` takes none: Kringel does not check yet that `o` fits to a method of `A`.
                lines.append(f"    {name} = {random.choice(['None', 'A.' + name if owner in ('B', 'C') and base else 'None'])}")
                continue
            result = random.choice(["NotImplemented", f"'{owner}{name}', show(o)", f"'{owner}{name}', show(o)", "self", "True", "[]"])
            if random.random() < 0.2 and owner in ("B", "C"):
                result = f"super().{name}(o)"
            lines.append(f"    def {name}(self, o): print('{owner}{name}', type(self).__name__, show(o)); return {result}")
        if any(name in line for line in lines for name in ("__eq__",)) and random.random() < 0.5:
            lines.append("    __hash__ = None")
        return lines or ["    pass"]

    lines = [START.rstrip("\n"), f"class A{f'({base})' if base else ''}:", *methods("A", 0.55), "class B(A):", *methods("B", 0.45), "class C(B):", *methods("C", 0.25), "class O:", *methods("O", 0.5)]
    value = VALUES[base]
    lines.append(f"a, b, c, o = A({value}), B({value}), C({value}), O()")
    variables = ["a", "b", "b", "c", "o"]
    for _ in range(random.randint(8, 16)):
        left, right = random.choice([*variables, *variables, *BASES[base]]), random.choice([*variables, *variables, *BASES[base]])
        operator = random.choice(operators)
        kind = random.random()
        if kind < 0.45:
            lines.append(f"print(show({left} {operator} {right}))")
        elif kind < 0.85:
            lines.append(f"print(show({left} {random.choice(comparisons)} {right}))")
        elif kind < 0.93:
            lines += [f"x = {left}", f"x {operator}= {right}", "print(show(x))"]
        else:
            lines.append(random.choice([f"print({left} in [{right}], [{left}] == [{right}], ({left}, 1) != ({right}, 1))", f"print([{left}, {right}].index({right}), [{right}].count({left}))", f"print(show(max({left}, {right})))"]))
    return "\n".join(lines) + "\n"
