# Line 4: a function inside a function
print("this must not run")
def outer():
    def inner():
        pass
