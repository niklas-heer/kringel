"""Keep the script's globals and exit handling separate from the host."""
import sys


def _remember(name, module):
    sys.modules[name] = module


def _start(source, filename, script):
    namespace = sys.modules["__main__"].__dict__
    if hasattr(sys, "_file"):
        namespace["open"] = _TextFile
    if script:
        namespace["__file__"] = filename
    try:
        exec(compile(source, filename, "exec"), namespace)
    except SystemExit as error:
        if not error.args or error.args == (None,):
            return 0
        if len(error.args) == 1 and isinstance(error.args[0], int):
            return error.args[0] & 255
        sys.stderr.write(str(error) + "\n")
        return 1
    return 0


def _io(operation, handle, text=""):
    try:
        return sys._file(operation, handle, text)
    except RuntimeError as error:
        raise OSError(str(error)) from None


class _TextFile:
    def __init__(self, file, mode="r", *, encoding=None):
        if mode not in ("r", "w") or encoding not in (None, "utf-8"):
            raise ValueError("only UTF-8 text mode r and w are supported")
        self.name = sys.modules["os"].fspath(file)
        self.mode = mode
        self.closed = False
        self._handle = _io(mode, 0, self.name)[0]

    def _check(self):
        if self.closed:
            raise ValueError("I/O operation on closed file")

    def __enter__(self):
        self._check()
        return self

    def __exit__(self, kind, value, traceback):
        self.close()

    def close(self):
        if not self.closed:
            _io("close", self._handle)
            self.closed = True

    def read(self):
        self._check()
        return _io("read", self._handle)[1].replace("\r\n", "\n").replace("\r", "\n")

    def write(self, text):
        self._check()
        _io("write", self._handle, text)
        return len(text)
