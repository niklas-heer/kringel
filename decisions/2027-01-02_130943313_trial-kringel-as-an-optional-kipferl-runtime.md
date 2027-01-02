+++
schema_version = 1
id = "01MBB8ACRH817WBKMWWBXB2XZV"
title = "Trial Kringel as an optional Kipferl runtime"
date = "2027-01-02"
status = "accepted"
tags = ["kipferl", "architecture"]
+++
## Decision

Try Kringel through Kipferl's external test runtime. Keep PocketPy as the default until Kringel passes the compatibility checks and meets the size and speed goals for packaged commands.

## Why

Kringel can run Python inside Rust. Kipferl also needs library modules, process arguments, files and predictable exit codes. Its existing test runner lets us measure these gaps while keeping shipped commands working.

## Consequences

- Keep the trial host and its bundled libraries in a separate crate.
- Compare real Kipferl recipes with CPython alongside the [module results](../evidence/kipferl-compatibility.json).
- Preserve existing executables. Follow the [integration plan](../docs/superpowers/plans/2027-01-02-step-5-kipferl.md) before changing the default.
