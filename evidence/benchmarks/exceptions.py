def run():
    total = 0
    for i in range(50000):
        try:
            raise ValueError(i)
        except ValueError as error:
            total += error.args[0]
    return total


print(run())
