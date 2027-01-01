# A subclass of `float` calculates like `float`.
class Meters(float):
    pass


print(Meters() + 1)
# ---
class Meters(float):
    pass


print(7 - Meters())
# ---
class Meters(float):
    pass


print(-Meters())
# ---
# raises: TypeError
class Meters(float):
    pass


Meters() + "a"
