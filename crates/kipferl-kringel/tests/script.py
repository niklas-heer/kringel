import sys
import __main__

assert __file__ == sys.argv[0]
assert __main__ is sys.modules["__main__"]
assert __main__.__file__ == __file__
print(__file__, sys.argv[1])
