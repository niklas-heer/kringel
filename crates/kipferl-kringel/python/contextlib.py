"""Manage cleanup and exception handling around a with block."""


class nullcontext:
    def __init__(self, enter_result=None):
        self.result = enter_result

    def __enter__(self):
        return self.result

    def __exit__(self, kind, value, traceback):
        pass


class closing(nullcontext):
    def __init__(self, thing):
        super().__init__(thing)

    def __exit__(self, kind, value, traceback):
        self.result.close()


class suppress(nullcontext):
    def __init__(self, *exceptions):
        super().__init__()
        self.exceptions = exceptions

    def __exit__(self, kind, value, traceback):
        return kind is not None and issubclass(kind, self.exceptions)


class _Manager:
    def __init__(self, generator):
        self.generator = generator

    def __enter__(self):
        try:
            return next(self.generator)
        except StopIteration:
            raise RuntimeError("generator didn't yield") from None

    def __exit__(self, kind, value, traceback):
        try:
            if kind is None:
                next(self.generator)
            else:
                self.generator.throw(value)
        except StopIteration as stop:
            return stop is not value
        except BaseException as error:
            if error is value or (isinstance(value, StopIteration) and error.__cause__ is value):
                return False
            raise
        self.generator.close()
        raise RuntimeError("generator didn't stop")


def contextmanager(func):
    def make(*args, **kwargs):
        return _Manager(func(*args, **kwargs))
    return make
