"""Compile this once for the Rust host_calls example."""

import tools


def increment(value):
    return value + 1


rows = [(i, (True, "value")) for i in range(1000)]


def nested():
    return rows


offset = 1


def add_offset(value):
    return value + offset


def main_global(value):
    return add_offset(value)


def module_global(value):
    return tools.add_offset(value)


def rust_callback(value):
    return tools.add_one(value)
