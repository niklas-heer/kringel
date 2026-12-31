# A `set` in a set stands for the frozenset with the same items.
# waits for: the hash of a 'frozenset'
class Tags(set):
    pass


print({1} in {frozenset([1])}, Tags([1]) in {frozenset([1])}, {2} in {frozenset([1])})
# ---
# waits for: the hash of a 'frozenset'
class Tags(set):
    pass


print(Tags([1]) in {1}, {1} in {1})
# ---
# Only a missing hash is replaced.
# raises: ZeroDivisionError
class Tags(set):
    def __hash__(self):
        return 1 // 0


Tags() in {1}
# ---
# A set with a hash of its own is not replaced.
class Tags(set):
    def __hash__(self):
        return 1


print(Tags([1]) in {1, 2})
# ---
# raises: TypeError
{1} in {1: 2}
# ---
# raises: TypeError
{1} in {1: 2}.keys()
