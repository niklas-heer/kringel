# raises: ModuleNotFoundError
import kringel_missing_module
# ---
# raises: ModuleNotFoundError
from kringel_missing_module import path
# ---
try:
    import kringel_missing_module.child as item
except ImportError as error:
    print(type(error).__name__, error.name, error.path, error.msg, error.args)
# ---
name = "outer"
def f():
    try:
        from kringel_missing_module import x as name, y
    except ModuleNotFoundError:
        print("missing")
    return name

try:
    f()
except UnboundLocalError:
    print(name)
# ---
try:
    import kringel_missing_module, another_missing_module as item
except ModuleNotFoundError as error:
    print(error.name)
