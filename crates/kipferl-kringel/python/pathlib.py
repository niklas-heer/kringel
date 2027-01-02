"""Native text paths and directory inspection."""
import os


class Path:
    def __init__(self, *parts):
        self._parts = os._parts([os.fspath(part) for part in parts])

    def __str__(self):
        return self._parts[0]

    __fspath__ = __str__

    def __repr__(self):
        return "Path(" + repr(str(self)) + ")"

    def __eq__(self, other):
        if not isinstance(other, Path):
            return NotImplemented
        return self._key() == other._key()

    def __hash__(self):
        return hash(self._key())

    def _key(self):
        return str(self).lower() if os.name == "nt" else str(self)

    def __truediv__(self, child):
        return Path(self, child)

    def __rtruediv__(self, parent):
        return Path(parent, self)

    def joinpath(self, *parts):
        return Path(self, *parts)

    @property
    def parent(self):
        return Path(self._parts[1])

    @property
    def name(self):
        return self._parts[2]

    @property
    def suffix(self):
        name = self.name
        dot = name.rfind(".")
        return name[dot:] if 0 < dot < len(name) - 1 else ""

    @property
    def stem(self):
        suffix = self.suffix
        return self.name[:-len(suffix)] if suffix else self.name

    def with_name(self, name):
        if not self.name or not name or Path(name).name != name:
            raise ValueError("invalid name")
        return self.parent / name

    def with_suffix(self, suffix):
        if suffix and (not suffix.startswith(".") or suffix == "."):
            raise ValueError("invalid suffix")
        return self.with_name(self.stem + suffix)

    def is_absolute(self):
        return self._parts[3]

    @classmethod
    def cwd(cls):
        return cls(os.getcwd())

    def resolve(self, strict=False):
        return Path(os._call(os._resolve, str(self), strict))

    def exists(self):
        return bool(os._call(os._kind, str(self)))

    def is_file(self):
        return os._call(os._kind, str(self)) == "file"

    def is_dir(self):
        return os._call(os._kind, str(self)) == "dir"

    def iterdir(self):
        for name in os.listdir(self):
            yield self / name
