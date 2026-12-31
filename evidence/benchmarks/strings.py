def run():
    parts = []
    for i in range(100000):
        parts.append("item-" + str(i))
    text = ",".join(parts)
    return len(text), len(text.split(",")), text.count("9")
print(run())
