def callback(value):
    try:
        raise KeyError(value)
    except KeyError as cause:
        raise ValueError(value) from cause


try:
    list(map(callback, [2]))
except ValueError:
    raise
finally:
    print("cleanup")
