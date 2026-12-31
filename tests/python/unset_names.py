# These names are only unset on paths that do not run.
def set_on_one_path(flag):
    if flag:
        value = "set"
    if flag:
        return value
    return "not read"


print(set_on_one_path(1), set_on_one_path(0))


def set_in_loop(n):
    while n > 0:
        last = n
        n -= 1
    return last


print(set_in_loop(3))


def never_calls():
    return missing


def not_reached(flag):
    if flag:
        return "early"
    return missing


print(not_reached(1), 0 and missing, 1 or missing, 1 if True else missing)

if False:
    never = 1
print("the name is not read")


def set_by_else(flag):
    while flag:
        flag = 0
    else:
        value = "from else"
    return value


print(set_by_else(1), set_by_else(0))
