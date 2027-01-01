"""Tests of the random programs. They do not need Kringel."""
import builtins
import random
import unittest
import warnings

import compare_random
from compare_random import Result, compare
from random_programs import errors, values

# Types that Kringel does not have, and `super`, whose methods are those of other objects.
OTHER_TYPES = {"bytearray", "complex", "memoryview", "super"}


def program(number):
    return errors.create(random.Random(number), number)


class Errors(unittest.TestCase):
    def setUp(self):
        warnings.simplefilter("ignore")

    def test_every_method_and_function_is_called(self):
        """The names come from CPython, so this fails if a generator forgets one of them."""
        called = {}
        for place in errors.PLACES:
            source = random.Random(0)
            text = "\n".join(place.make(source, way) for way in errors.WAYS for _ in range(60))
            for name in place.name.split("/"):
                called[name] = text
        for owner in errors.RECEIVERS:
            inherited = set(dir(object)) if owner is not object else set()
            for name in set(dir(owner)) - inherited - errors.LEFT_OUT:
                self.assertIn(f".{name}", called.get(f"{owner.__name__}.{name}", ""), f"{owner.__name__}.{name}")
        for name, value in vars(builtins).items():
            is_error = isinstance(value, type) and issubclass(value, BaseException)
            if callable(value) and not is_error and name not in errors.LEFT_OUT:
                self.assertIn(f"{name}(", called.get(name, ""), name)

    def test_every_type_has_objects(self):
        known = {owner.__name__ for owner in errors.RECEIVERS}
        for name, value in vars(builtins).items():
            if isinstance(value, type) and not issubclass(value, BaseException) and not name.startswith("_"):
                self.assertIn(name, known | OTHER_TYPES)

    def test_every_program_ends_with_an_error(self):
        for number in range(len(errors.WAYS) * len(errors.PLACES)):
            names = {"print": errors.quiet_print, "__name__": "__main__"}
            source = program(number)
            self.assertIsNotNone(errors.error_of(source, names), source)
            self.assertIsNone(errors.SKIPPED.search(source), source)

    def test_same_number_gives_the_same_program(self):
        self.assertEqual([program(number) for number in range(50)], [program(number) for number in range(50)])


class Values(unittest.TestCase):
    def test_integer_in_place_of_a_set_can_receive_a_method_call(self):
        # Seed 1, program 182 used to emit 255.issubset(...).
        source = values.create(random.Random("1-182"))
        compile(source, "random_program.py", "exec")


class Comparison(unittest.TestCase):
    def test_half_of_the_programs_are_errors(self):
        turns = compare_random.in_turns(list(compare_random.DEFAULT_KINDS))
        self.assertEqual(turns.count("errors") * 2, len(turns))
        self.assertEqual(set(turns), set(compare_random.DEFAULT_KINDS))
        self.assertEqual(compare_random.in_turns(["sets"]), ["sets"])
        self.assertEqual(set(compare_random.in_turns(["errors"])), {"errors"})

    def test_deep_programs_must_have_the_same_output(self):
        deep = "RecursionError: maximum recursion depth exceeded"
        self.assertEqual(compare(Result("1\n2\n", deep), Result("1\n", deep), False), "deep in both")
        self.assertEqual(compare(Result("1\n2\n", deep), Result("1\n3\n", deep), False), "different")

    def test_type_and_message_of_an_error_count(self):
        error = Result("", "KeyError: 1")
        self.assertEqual(compare(error, Result("", "KeyError: 1"), False), "equal")
        self.assertEqual(compare(error, Result("", "KeyError: 2"), False), "different")
        self.assertEqual(compare(error, Result("", "IndexError: 1"), False), "different")
        self.assertEqual(compare(error, Result("", "TypeError: 'x' is not supported yet"), False), "unsupported")


if __name__ == "__main__":
    unittest.main()
