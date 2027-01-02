"""Filesystem operations for the opt-in script host."""
import sys

name = "nt" if sys.platform == "win32" else "posix"
sep = "\\" if name == "nt" else "/"
linesep = "\r\n" if name == "nt" else "\n"


def fspath(path):
    if isinstance(path, str):
        return path
    method = getattr(type(path), "__fspath__", None)
    if method is not None:
        value = method(path)
        if isinstance(value, str):
            return value
    raise TypeError("expected a string or text path")


def _call(operation, *args):
    try:
        return operation(*args)
    except RuntimeError as error:
        raise OSError(str(error)) from None


def getcwd():
    return _call(_cwd)


def listdir(path="."):
    return _call(_entries, "." if path is None else fspath(path))
