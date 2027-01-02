import tools
calls = 0

def greet(name):
    global calls
    calls += 1
    try:
        return calls, tools.shout(name)
    except ValueError as error:
        return calls, str(error)

def fail():
    raise LookupError("missing")
