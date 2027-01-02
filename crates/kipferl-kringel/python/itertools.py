"""Lazy iteration helpers."""


def count(start=0, step=1):
    while True:
        yield start
        start += step


def cycle(iterable):
    seen = []
    for value in iterable:
        seen.append(value)
        yield value
    while seen:
        yield from seen


_forever = object()


def repeat(object, times=_forever):
    if times is _forever:
        return _repeat_forever(object)
    return (object for _ in range(times))


def _repeat_forever(value):
    while True:
        yield value


def _flatten(iterables):
    for iterable in iterables:
        yield from iterable


def chain(*iterables):
    return _flatten(iterables)


chain.from_iterable = _flatten


def islice(iterable, *bounds):
    if not 1 <= len(bounds) <= 3:
        raise TypeError("islice expects a stop or start, stop and optional step")
    start = bounds[0] if len(bounds) >= 2 else None
    stop = bounds[1] if len(bounds) >= 2 else bounds[0]
    step = bounds[2] if len(bounds) == 3 else None
    start = 0 if start is None else start
    step = 1 if step is None else step
    for index in (start, stop, step):
        if index is not None and not isinstance(index, int):
            raise ValueError("indices must be integers or None")
    if start < 0 or step <= 0 or (stop is not None and stop < 0):
        raise ValueError("indices must be non-negative and step must be positive")
    return _slice(iter(iterable), start, stop, step)


def _slice(iterator, start, stop, step):
    # A fully consumed slice advances its input by max(start, stop).
    for _ in range(start):
        try:
            next(iterator)
        except StopIteration:
            return
    index = start
    while stop is None or index < stop:
        try:
            item = next(iterator)
        except StopIteration:
            return
        if (index - start) % step == 0:
            yield item
        index += 1


def takewhile(predicate, iterable):
    for item in iterable:
        if not predicate(item):
            return
        yield item


def dropwhile(predicate, iterable):
    iterator = iter(iterable)
    for item in iterator:
        if not predicate(item):
            yield item
            yield from iterator
            return
