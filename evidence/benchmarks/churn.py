class Node:
    def __init__(self, value):
        self.value = value
        self.link = self


def run():
    total = 0
    for i in range(200000):
        node = Node(i)
        pair = [node, node.link]
        total += len(pair)
    return total


print(run())
