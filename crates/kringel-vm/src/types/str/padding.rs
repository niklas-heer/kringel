//! Methods that fill a text up to a width.

use crate::error::{ErrorKind, Raised};
use crate::format::Align;
use crate::native::Args;
use crate::types::str::{build, index_argument, read, too_large, unchanged, write, write_repeated};
use crate::value::Value;
use crate::vm::Vm;

/// `center`, `ljust` and `rjust`
pub fn pad(vm: &mut Vm, args: Args, align: Align) -> Result<Value, Raised> {
    let width = usize::try_from(index_argument(vm, args.required(vm, 1))?).unwrap_or(0);
    let value = args.receiver(vm);
    let fill = args.get(vm, 2);
    if let Some(fill) = fill {
        let Some(text) = vm.heap.str(fill) else {
            let given = vm.type_name(fill);
            return Err(Raised::type_error(format!(
                "The fill character must be a unicode character, not {given}"
            )));
        };
        if text.char_len() != 1 {
            return Err(Raised::type_error(
                "The fill character must be exactly one character long",
            ));
        }
    }
    let padding = width.saturating_sub(read(vm, value)?.char_len());
    vm.reserve(padding)?;
    vm.charge_items(padding)?;
    let fill = fill
        .and_then(|value| vm.heap.str(value))
        .map_or(" ", crate::heap::Str::as_str);
    let left = match align {
        Align::Left => 0,
        // `CPython` puts the extra character to the left if the width is odd.
        Align::Center => (padding / 2).saturating_add(padding & width & 1),
        _ => padding,
    };
    fill_around(vm, value, fill, (left, padding.saturating_sub(left)))
}

/// Puts `fill` this many times before and after a text.
fn fill_around(
    vm: &Vm,
    value: Value,
    fill: &str,
    (left, right): (usize, usize),
) -> Result<Value, Raised> {
    let count = left.saturating_add(right);
    if count == 0 {
        return unchanged(vm, value);
    }
    let whole = read(vm, value)?;
    let text = whole.as_str();
    let bytes = text.len().saturating_add(fill.len().saturating_mul(count));
    let chars = whole.char_len().saturating_add(count);
    build(vm, bytes, chars, &mut |target| {
        write_repeated(vm, target, fill, left)?;
        write(target, text)?;
        write_repeated(vm, target, fill, right)
    })
}

/// `zfill`. The zeros come after a sign.
pub fn fill_with_zeros(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let width = usize::try_from(index_argument(vm, args.required(vm, 1))?).unwrap_or(0);
    let value = args.receiver(vm);
    let zeros = width.saturating_sub(read(vm, value)?.char_len());
    vm.reserve(zeros)?;
    vm.charge_items(zeros)?;
    let whole = read(vm, value)?;
    let text = whole.as_str();
    if zeros == 0 {
        return unchanged(vm, value);
    }
    let sign_length = usize::from(text.starts_with(['+', '-']));
    let (sign, digits) = text.split_at_checked(sign_length).unwrap_or(("", text));
    build(
        vm,
        text.len().saturating_add(zeros),
        whole.char_len().saturating_add(zeros),
        &mut |target| {
            write(target, sign)?;
            write_repeated(vm, target, "0", zeros)?;
            write(target, digits)
        },
    )
}

pub fn expand_tabs(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let size = match args.get(vm, 1) {
        None => 8,
        Some(size) => {
            let size = index_argument(vm, size).map_err(|raised| {
                if vm.is_error(&raised, ErrorKind::OverflowError) {
                    too_large("int")
                } else {
                    raised
                }
            })?;
            i32::try_from(size).map_err(|_| too_large("int"))?
        }
    };
    let size = usize::try_from(size).unwrap_or(0);
    let value = args.receiver(vm);
    let whole = read(vm, value)?;
    let text = whole.as_str();
    if !text.contains('\t') {
        return unchanged(vm, value);
    }
    // The first round only finds the size of the result.
    let (mut spaces, mut tabs) = (0_usize, 0_usize);
    each_tab(vm, text, size, &mut |_, count| {
        spaces = spaces.saturating_add(count.unwrap_or(0));
        tabs = tabs.saturating_add(usize::from(count.is_some()));
        Ok(())
    })?;
    let new_length = |old: usize| old.saturating_sub(tabs).saturating_add(spaces);
    let (bytes, chars) = (new_length(text.len()), new_length(whole.char_len()));
    vm.reserve(bytes)?;
    vm.charge_items(tabs.saturating_add(spaces))?;
    let text = read(vm, value)?.as_str();
    build(vm, bytes, chars, &mut |target| {
        each_tab(vm, text, size, &mut |piece, count| {
            write(target, piece)?;
            write_repeated(vm, target, " ", count.unwrap_or(0))
        })
    })
}

/// Gets a piece of text and the number of spaces for the tab after it. The last piece has no
/// tab.
type AddPiece<'a> = dyn FnMut(&str, Option<usize>) -> Result<(), Raised> + 'a;

/// Calls `add` for each piece of a text between tabs.
fn each_tab(vm: &Vm, text: &str, size: usize, add: &mut AddPiece<'_>) -> Result<(), Raised> {
    let mut column = 0_usize;
    let mut rest = text;
    while let Some((piece, others)) = rest.split_once('\t') {
        vm.check_stop()?;
        // A new line starts at the first column again.
        let line_start = piece.rfind(['\n', '\r']).map(|at| at.saturating_add(1));
        let line = piece.get(line_start.unwrap_or(0)..).unwrap_or_default();
        if line_start.is_some() {
            column = 0;
        }
        column = column.saturating_add(line.chars().count());
        let used = column.checked_rem(size).unwrap_or(0);
        let spaces = size.saturating_sub(used);
        column = column.saturating_add(spaces);
        add(piece, Some(spaces))?;
        rest = others;
    }
    add(rest, None)
}
