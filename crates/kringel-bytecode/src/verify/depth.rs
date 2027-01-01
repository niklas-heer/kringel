//! All paths to an instruction agree on the number of handled slots. The
//! values may differ, as when normal and exceptional exits share a finally.

use super::{Check, ensure, jump_target};
use crate::{Function, Op};

#[derive(Clone, Copy)]
struct Slots {
    depth: usize,
    /// The VM must check the actual value at a join or after exposing an older slot.
    may_have_exception_on_top: bool,
}

/// Handler targets have a fixed entry depth, independent of where the
/// exception came from. Seed them directly, then walk normal edges.
/// Each instruction needs at most two visits, one with an empty top slot
/// and one where the top might hold an exception.
pub(super) fn check(function: &Function) -> Check {
    let instructions = &function.instructions;
    let mut entries: Vec<Option<Slots>> = vec![None; instructions.len()];
    let mut pending = vec![(
        0,
        Slots {
            depth: 0,
            may_have_exception_on_top: false,
        },
    )];
    for handler in &function.handlers {
        let target = usize::try_from(handler.target).map_err(|_| "invalid handler target")?;
        pending.push((
            target,
            Slots {
                depth: usize::from(handler.keep).saturating_add(1),
                may_have_exception_on_top: true,
            },
        ));
    }
    while let Some((index, slots)) = pending.pop() {
        ensure(
            slots.depth <= instructions.len(),
            "exception depth exceeds instruction count",
        )?;
        let entry = entries.get_mut(index).ok_or("invalid successor")?;
        if let Some(previous) = entry {
            ensure(
                previous.depth == slots.depth,
                "inconsistent exception depth",
            )?;
            if previous.may_have_exception_on_top || !slots.may_have_exception_on_top {
                continue;
            }
        }
        *entry = Some(slots);
        let ins = instructions.get(index).ok_or("invalid instruction")?;
        let next = index.saturating_add(1);
        match ins.op {
            Op::Return | Op::Raise | Op::RaiseAssertion | Op::Reraise => {}
            Op::PushNoExc => pending.push((
                next,
                Slots {
                    depth: slots.depth.saturating_add(1),
                    may_have_exception_on_top: false,
                },
            )),
            Op::PopExc => {
                let depth = slots
                    .depth
                    .checked_sub(1)
                    .ok_or("no handled slot in this frame")?;
                pending.push((
                    next,
                    Slots {
                        depth,
                        may_have_exception_on_top: depth != 0 && !function.handlers.is_empty(),
                    },
                ));
            }
            Op::Jump | Op::JumpIfFalse | Op::JumpIfTrue | Op::JumpIfSet => {
                pending.push((jump_target(index, ins.value())?, slots));
                if ins.op != Op::Jump {
                    pending.push((next, slots));
                }
            }
            Op::CallKeywords => pending.push((index.saturating_add(2), slots)),
            Op::ForIter | Op::Send => {
                pending.push((next, slots));
                pending.push((index.saturating_add(2), slots));
            }
            _ => pending.push((next, slots)),
        }
    }

    // Wait for both paths into a shared cleanup before rejecting an empty slot.
    for (ins, entry) in instructions.iter().zip(&mut entries) {
        if ins.op == Op::Reraise
            && let Some(slots) = entry
        {
            ensure(
                slots.may_have_exception_on_top,
                "Reraise needs an exception",
            )?;
            // Reraise pops before propagating to the next handler.
            slots.depth = slots.depth.saturating_sub(1);
        }
    }
    // The ranges are disjoint, so this last pass is linear too.
    for handler in &function.handlers {
        let start = usize::try_from(handler.start).map_err(|_| "invalid handler start")?;
        let end = usize::try_from(handler.end).map_err(|_| "invalid handler end")?;
        let protected = entries.get(start..end).ok_or("invalid handler range")?;
        ensure(
            protected
                .iter()
                .flatten()
                .all(|slots| usize::from(handler.keep) <= slots.depth),
            "handler retains more slots than this frame holds",
        )?;
    }
    Ok(())
}
