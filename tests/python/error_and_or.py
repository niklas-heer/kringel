def fail(name):
    print(name)
    return 1 // 0


print(0 and fail("not called"))
print(1 or fail("not called"))
print(0 or fail("called"))
