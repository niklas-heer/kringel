"""A script like most others."""


def main():
    """Run the script."""
    print("Hello from", __name__)
    return 0


if __name__ == "__main__":
    result = main()
    print("result", result)
else:
    print("this must not run")

print(__name__ != "main_guard", __name__)
__name__ = "changed"
print(__name__)
