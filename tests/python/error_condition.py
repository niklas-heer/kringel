def test(n):
    return n < None


if 1 > 2:
    print("this must not run")
elif test(1):
    print("this must not run")
