"""In-memory binary and text streams."""
SEEK_SET = 0
SEEK_CUR = 1
SEEK_END = 2


def _index(value):
    if isinstance(value, int):
        return value
    method = getattr(type(value), "__index__", None)
    if method is not None:
        result = method(value)
        if isinstance(result, int):
            return result
    raise TypeError("expected an integer")


class _Buffer:
    def __init__(self, initial):
        self._data = initial
        self._pos = 0
        self.closed = False

    def _check(self):
        if self.closed:
            raise ValueError("I/O operation on closed file")

    def __enter__(self):
        self._check()
        return self

    def __exit__(self, kind, value, traceback):
        self.close()

    def close(self):
        self.closed = True
        self._data = None

    def flush(self):
        self._check()

    def readable(self):
        self._check()
        return True

    writable = readable
    seekable = readable

    def tell(self):
        self._check()
        return self._pos

    def getvalue(self):
        self._check()
        return self._data

    def seek(self, offset, whence=0):
        self._check()
        offset = _index(offset)
        whence = _index(whence)
        if whence == SEEK_SET:
            if offset < 0:
                raise ValueError("negative position")
            self._pos = offset
        elif whence in (SEEK_CUR, SEEK_END):
            if offset and self._text:
                raise OSError("nonzero relative seek in text stream")
            start = self._pos if whence == SEEK_CUR else len(self._data)
            self._pos = max(0, start + offset)
        else:
            raise ValueError("invalid whence")
        return self._pos

    def truncate(self, size=None):
        self._check()
        size = self._pos if size is None else _index(size)
        if size < 0:
            raise ValueError("negative size")
        self._data = self._data[:size]
        return size

    def write(self, data):
        self._check()
        if not isinstance(data, str if self._text else bytes):
            raise TypeError("wrong stream data type")
        if data:
            start = self._pos
            end = start + len(data)
            padding = max(0, start - len(self._data))
            fill = "\0" if self._text else b"\0"
            self._data = self._data[:start] + fill * padding + data + self._data[end:]
            self._pos = end
        return len(data)

    def writelines(self, lines):
        self._check()
        for line in lines:
            self.write(line)

    def _read(self, size, line):
        self._check()
        size = -1 if size is None else _index(size)
        start = self._pos
        end = len(self._data) if size < 0 else min(start + size, len(self._data))
        if line:
            newline = "\n" if self._text else b"\n"
            found = self._data.find(newline, start, end)
            if found >= 0:
                end = found + 1
        self._pos = max(start, end)
        return self._data[start:end]

    def read(self, size=-1):
        return self._read(size, False)

    def readline(self, size=-1):
        return self._read(size, True)

    def __iter__(self):
        self._check()
        return self

    def __next__(self):
        line = self.readline()
        if not line:
            raise StopIteration
        return line

    def readlines(self, hint=-1):
        self._check()
        hint = -1 if hint is None else _index(hint)
        result = []
        total = 0
        for line in self:
            result.append(line)
            total += len(line)
            if hint > 0 and (total > hint or (not self._text and total == hint)):
                break
        return result


class StringIO(_Buffer):
    _text = True

    def __init__(self, initial_value=""):
        if initial_value is not None and not isinstance(initial_value, str):
            raise TypeError("expected str")
        super().__init__(initial_value or "")


class BytesIO(_Buffer):
    _text = False

    def __init__(self, initial_bytes=b""):
        if initial_bytes is not None and not isinstance(initial_bytes, bytes):
            raise TypeError("expected bytes")
        super().__init__(initial_bytes or b"")
