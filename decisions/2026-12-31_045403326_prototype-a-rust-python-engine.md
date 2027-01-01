+++
schema_version = 1
id = "01MB575BSYPCQEFX747HY6TAZ5"
title = "Prototype a Rust Python engine"
date = "2026-12-31"
status = "accepted"
tags = ["architecture", "kipferl"]
+++

## Decision

Build a prototype of a small Python engine in Rust, with its own interpreter and Ruff's parser. Continue past the first step only if it matches PocketPy on speed.

## Why

Kipferl needs small binaries that run fast, and Rust developers need Python they can embed. PocketPy misses many language features. RustPython and Monty add more than 10 MB. MicroPython is fast and small but written in C.

## Consequences

- Rust programs could embed Python without a C compiler.
- Writing and maintaining a Python engine is a large commitment.
- Every Rust engine measured so far is much slower than PocketPy at function calls, so the prototype may fail.
- If it fails, Kipferl tries MicroPython.
- Cleanup of abandoned generators and unreachable files can happen later than in CPython. Niklas accepted this, because reference counting would slow down calls.

## Scope review

On 2027-01-01 Niklas approved steps 3 and 4 after [step 2](../evidence/step-2-results.md) passed the speed tests and reached 43,583 lines of Rust excluding tests. The extra code will cost time to maintain. Kipferl needs both Python control flow and the Rust interface. The [size and speed limits](../docs/superpowers/specs/2026-12-31-kringel-prototype-design.md#pass-or-stop) still apply.
