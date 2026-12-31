counter = 0
text = "outside"


def increase():
    global counter
    counter += 1
    return counter


def read():
    return text


def shadow():
    text = "inside"
    return text


def create():
    global created, also_created
    created = "new"
    also_created = created == "new"


increase()
increase()
print(counter, increase(), counter)
print(read(), shadow(), text)
text = "changed"
print(read())
create()
print(created, also_created)


def define():
    global defined

    def_value = 5
    defined = def_value


define()
print(defined)

# The right side reads the old value, even if a call changes it.
counter = 10
counter += increase()
print(counter)
counter = increase() + counter
print(counter)


def loop():
    global index
    index = 0
    while index < 3:
        index += 1
    return index


print(loop(), index)

# A module can replace a built-in function.
original = print


def print(value):
    original("replaced", value)


print(1)
