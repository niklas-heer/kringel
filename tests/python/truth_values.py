def truth(value):
    print("true" if value else "false", not value, not not value)


truth(True)
truth(False)
truth(None)
truth(0)
truth(1)
truth(-1)
truth(2 ** 80)
truth(2 ** 80 - 2 ** 80)
truth("")
truth(" ")
truth("0")
truth("False")
truth(print)
truth(truth)
truth(1 == 1)
truth(1 > 1)

if not None and not 0 and not "":
    print("these are false")
while "":
    print("this must not run")
else:
    print("the loop did not start")
