"""Process state for the experimental Kringel host."""
import sys as _self

version_info = (3, 12, 0, "final", 0)
version = "3.12.0 (Kringel prototype)"
path = []
modules = {"sys": _self}


class _Implementation:
    name = "kringel"
    version = version_info


class _Input:
    def readline(self):
        return _line()


class _Output:
    def __init__(self, write):
        self.write = write

    def flush(self):
        # The host flushes after every write.
        pass


implementation = _Implementation()
stdin = _Input()
stdout = _Output(_out)
stderr = _Output(_err)


def exit(status=None):
    raise SystemExit(status)


def getrecursionlimit():
    return 1000
