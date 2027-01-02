"""Min-heaps stored in lists. Only the less-than comparison is required."""


def _down(heap, pos):
    size = len(heap)
    item = heap[pos]
    while pos * 2 + 1 < size:
        child = pos * 2 + 1
        if child + 1 < size and not heap[child] < heap[child + 1]:
            child += 1
        if not heap[child] < item:
            break
        heap[pos] = heap[child]
        pos = child
    heap[pos] = item


def heapify(heap):
    for pos in range(len(heap) // 2 - 1, -1, -1):
        _down(heap, pos)


def heappush(heap, item):
    pos = len(heap)
    heap.append(item)
    while pos:
        parent = (pos - 1) // 2
        if not item < heap[parent]:
            break
        heap[pos] = heap[parent]
        pos = parent
    heap[pos] = item


def heapreplace(heap, item):
    old = heap[0]
    heap[0] = item
    _down(heap, 0)
    return old


def heappop(heap):
    last = heap.pop()
    return heapreplace(heap, last) if heap else last


def heappushpop(heap, item):
    if heap and heap[0] < item:
        return heapreplace(heap, item)
    return item


def nsmallest(n, iterable, key=None):
    return sorted(iterable, key=key)[:n] if n > 0 else []


def nlargest(n, iterable, key=None):
    return sorted(iterable, key=key, reverse=True)[:n] if n > 0 else []
