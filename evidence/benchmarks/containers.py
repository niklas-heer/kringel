def run():
    counts = {}
    items = []
    for i in range(200000):
        key = i % 1000
        counts[key] = counts.get(key, 0) + 1
        items.append(key)
    items.sort()
    return len(counts), items[0], items[-1]
print(run())
