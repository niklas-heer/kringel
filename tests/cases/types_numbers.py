# A subclass of `float` calculates like `float`.
# waits for: calculating with a 'float'
class Meters(float):
    pass


print(Meters() + 1)
# ---
# waits for: calculating with a 'float'
class Meters(float):
    pass


print(7 - Meters())
# ---
# waits for: calculating with a 'float'
class Meters(float):
    pass


print(-Meters())
# ---
# raises: TypeError
class Meters(float):
    pass


Meters() + "a"
