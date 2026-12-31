def function(first, second):
    return first


def start():
    values = [1, 2]
    return function(
        *values,
        3,
    )


print("before")
result = [
    1,
    start(),
]
