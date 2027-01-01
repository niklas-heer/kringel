//! Compares the encodings of text with `CPython`.

use super::types_values::compare_with_cpython;
use super::*;
use crate::error::ErrorKind;
use crate::types::str::encoding;

fn encode(vm: &Vm, input: &str, name: Option<&str>, errors: Option<&str>) -> Result<Value, Raised> {
    encoding::encode(vm, text(vm, input), name, errors)
}

fn decode(
    vm: &Vm,
    input: &[u8],
    name: Option<&str>,
    errors: Option<&str>,
) -> Result<Value, Raised> {
    let bytes = vm.heap.alloc(crate::heap::Bytes { data: input.into() });
    encoding::decode(vm, bytes, name, errors)
}
use crate::types::testing::cpython;

const ENCODINGS: [&str; 3] = ["utf-8", "ascii", "latin-1"];
const HANDLERS: [&str; 4] = ["strict", "ignore", "replace", "backslashreplace"];

/// A literal with only ASCII characters.
fn literal(text: &str) -> String {
    use std::fmt::Write;

    let mut result = "'".to_owned();
    for character in text.chars() {
        write!(result, "\\U{:08x}", u32::from(character)).unwrap();
    }
    result + "'"
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn encoded_text_matches_cpython() {
    let (mut vm, _) = new_vm(false);
    let mut cases = Vec::new();
    for text in [
        "",
        "a",
        "\0",
        "é",
        "aéü€b",
        "€",
        "é€",
        "€é",
        "a😀b",
        "😀",
        "\u{7f}\u{80}\u{ff}\u{100}",
        "é€é b €",
    ] {
        for encoding in ENCODINGS {
            for errors in HANDLERS {
                let result = encode(&vm, text, Some(encoding), Some(errors));
                let text = literal(text);
                cases.push((format!("{text}.encode('{encoding}', '{errors}')"), result));
            }
        }
        cases.push((
            format!("{}.encode()", literal(text)),
            encode(&vm, text, None, None),
        ));
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

/// Bytes at the borders of all rules of UTF-8, in every order.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn decoded_bytes_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let bytes = [
        0x61, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc1, 0xc2, 0xdf, 0xe0, 0xe1, 0xed, 0xef,
        0xf0, 0xf1, 0xf4, 0xf5, 0xff,
    ];
    let mut all: Vec<Vec<u8>> = vec![vec![], b"abc".to_vec()];
    for first in bytes {
        all.push(vec![first]);
        for second in bytes {
            all.push(vec![b'a', first, second]);
            for third in bytes {
                all.push(vec![first, second, third]);
            }
        }
    }
    for first in [0xf0, 0xf1, 0xf4, 0xf5] {
        for second in [0x80, 0x8f, 0x90, 0xbf, 0xc2] {
            for third in [0x61, 0x80, 0xbf, 0xf0] {
                for fourth in [0x61, 0x80, 0xbf, 0xe2] {
                    all.push(vec![first, second, third, fourth, 0x61]);
                }
            }
        }
    }
    let mut cases = Vec::new();
    for data in &all {
        for encoding in ENCODINGS {
            for errors in HANDLERS {
                let result = decode(&vm, data, Some(encoding), Some(errors));
                let result = result.and_then(|text| vm.ascii(text));
                cases.push((
                    format!("ascii(bytes({data:?}).decode('{encoding}', '{errors}'))"),
                    result,
                ));
            }
        }
    }
    assert_eq!(compare_with_cpython(&mut vm, cases), 0);
}

/// Every name that `CPython` knows works or says that it does not work yet. Every other name
/// is unknown here too.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start other programs")]
fn names_of_encodings_match_cpython() {
    let (mut vm, _) = new_vm(false);
    let names = "' '.join(sorted({*__import__('encodings.aliases').aliases.aliases, *(\
        module.name for module in __import__('pkgutil').iter_modules(\
        __import__('encodings').__path__))}))";
    let names = cpython(&[names.to_owned()]);
    let mut all: Vec<String> = [
        "",
        " ",
        "foo",
        "FOO-Bar",
        "utf-9",
        "utf.8",
        "utf8.",
        "utf--8",
        "-utf 8-",
        "utf/8",
        "u-8",
        "utf8é",
        "ütf8",
        "utf\u{b9}8",
        "utf€8",
        "€utf8",
        "8859-1",
        "iso.8859.1",
        "us.ascii",
        "latin.1",
        "iso_646_irv_1991",
        "ANSI X3.4-1968",
        "utf_é_8",
        "utf\t8",
        "\u{212a}oi8",
        "la tin1",
        "cp_819",
        "koi8_é_r",
        "laétin1",
        "l_é_1",
    ]
    .map(str::to_owned)
    .into();
    for name in names[0].split(' ') {
        // CPython knows these only on Windows. Kringel is the same everywhere.
        if cfg!(windows) && ["ansi", "dbcs", "mbcs", "oem"].contains(&name) {
            continue;
        }
        all.push(name.to_owned());
        all.push(name.to_uppercase().replace('_', "-"));
        all.push(format!("{name}x"));
    }
    let expressions: Vec<String> = all
        .iter()
        .map(|name| format!("ascii('a'.encode({}))", literal(name)))
        .collect();
    let (mut supported, mut waiting) = (0, 0);
    for (name, expected) in all.iter().zip(cpython(&expressions)) {
        let result = encode(&vm, "a", Some(name), None);
        let result = show(&mut vm, result);
        if result.starts_with("NotImplementedError: ") {
            assert!(!expected.contains("unknown encoding"), "{name}: {expected}");
            waiting += 1;
        } else {
            assert_eq!(result, expected, "{name}");
            supported += usize::from(result == "b'a'");
        }
    }
    assert!(supported > 50 && waiting > 500);
}

#[test]
fn wrong_names_have_the_errors_of_cpython() {
    let (vm, _) = new_vm(false);
    let error = |kind, message: &str| Err(Raised::new(kind, message));
    let null = || error(ErrorKind::ValueError, "embedded null character");
    // Nothing is wrong here, so nobody looks at the names.
    assert!(decode(&vm, b"", Some("foo"), Some("bar")).is_ok());
    assert!(decode(&vm, b"a", None, Some("bar")).is_ok());
    assert!(encode(&vm, "é", None, Some("bar")).is_ok());
    assert_eq!(decode(&vm, b"", Some("foo"), Some("\0")), null());
    assert_eq!(encode(&vm, "", Some("utf8\0"), None), null());
    assert_eq!(
        encode(&vm, "", Some("foo"), None),
        error(ErrorKind::LookupError, "unknown encoding: foo")
    );
    let unknown = || error(ErrorKind::LookupError, "unknown error handler name 'bar'");
    assert_eq!(decode(&vm, b"\xff", None, Some("bar")), unknown());
    assert_eq!(encode(&vm, "é", Some("ascii"), Some("bar")), unknown());
    for errors in [
        "namereplace",
        "surrogateescape",
        "surrogatepass",
        "xmlcharrefreplace",
    ] {
        let expected = Err(Raised::not_supported(&format!(
            "the error handler '{errors}'"
        )));
        assert_eq!(decode(&vm, b"\xff", None, Some(errors)), expected);
        assert_eq!(encode(&vm, "é", Some("ascii"), Some(errors)), expected);
    }
}
