"""Compile this once for the Rust host_calls example."""


def increment(value):
    return value + 1


rows = [(i, (True, "value")) for i in range(1000)]


def nested():
    return rows
