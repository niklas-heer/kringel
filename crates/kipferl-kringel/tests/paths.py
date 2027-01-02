"""Filesystem checks run in an isolated tree created by the CLI test."""
from pathlib import Path
import os

root = Path.cwd()
assert root.is_absolute() and root.is_dir()
assert Path(".").resolve() == root.resolve()
assert Path("src", ".", "file.tar.gz") == Path("src") / "file.tar.gz"
assert str(Path("")) == "."
assert str(Path("src") / root) == str(root)
assert (root / "src" / "..").resolve() == root.resolve()
assert (root / "src" / "..").name == ".."
assert root.parent != root
assert Path("name").parent == Path(".")
assert Path("src/").name == "src"
assert Path(".gitignore").suffix == ""
assert Path("x.").suffix == ""
assert Path(".config.toml").suffix == ".toml"
assert Path("a.tar.gz").stem == "a.tar"
assert Path("a.tar.gz").with_suffix(".xz") == Path("a.tar.xz")
assert Path("a").with_name("b") == Path("b")
assert Path("abc").joinpath("d", "e") == Path("abc/d/e")

file = root / "src" / "日本語.rs"
assert file.is_file() and not file.is_dir()
assert file.exists() and not (file / "invalid").exists()
assert sorted(os.listdir()) == ["src"]
assert list(root.iterdir()) == [root / "src"]
assert len({Path("src/"), Path("./src")}) == 1
assert os.listdir(root / "src") == ["日本語.rs"]
with open(file, encoding="utf-8") as source:
    assert source.read() == "test"
missing = Path("src/missing")
assert not missing.exists() and not missing.is_file() and not missing.is_dir()
assert missing.resolve() == root.resolve() / "src" / "missing"
for operation in (lambda: os.listdir(file), lambda: os.listdir(missing),
                  lambda: missing.resolve(strict=True)):
    try:
        operation()
    except OSError:
        pass
    else:
        raise AssertionError("filesystem error ignored")
