"""Keep the script's globals and exit handling separate from the host."""
import sys


def _remember(name, module):
    sys.modules[name] = module


def _start(source, filename, script):
    namespace = sys.modules["__main__"].__dict__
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
