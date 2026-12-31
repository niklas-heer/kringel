//! Text as bytes and back, for `str.encode`, `bytes.decode`, `str(data, encoding)` and
//! `bytes(text, encoding)`.
//!
//! A string here never holds a lone surrogate, so UTF-8 can encode every one.

use std::str::from_utf8;

use crate::error::{ErrorKind, Raised};
use crate::heap::Bytes;
use crate::types::str::{TextBuilder, write_number};
use crate::value::Value;
use crate::vm::Vm;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Ascii,
    Latin1,
}

/// What happens to something that the encoding does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handler {
    Strict,
    Ignore,
    Replace,
    Backslash,
}

/// `text.encode(encoding, errors)`. `None` stands for a missing argument.
pub fn encode(
    vm: &Vm,
    text: &str,
    encoding: Option<&str>,
    errors: Option<&str>,
) -> Result<Value, Raised> {
    check_names(encoding, errors)?;
    let encoding = find_encoding(encoding)?;
    // No character needs more bytes in another encoding.
    vm.reserve(text.len())?;
    let mut data = Vec::new();
    let result = data.try_reserve_exact(text.len());
    result.map_err(|_| Raised::memory_error())?;
    if encoding == Encoding::Utf8 || text.is_ascii() {
        data.extend_from_slice(text.as_bytes());
        let data = data.into_boxed_slice();
        return Ok(vm.heap.alloc(Bytes { data }));
    }
    let to_byte = |character: char| {
        let byte = u8::try_from(character).ok();
        byte.filter(|byte| encoding == Encoding::Latin1 || byte.is_ascii())
    };
    for (position, character) in text.chars().enumerate() {
        vm.check_stop()?;
        if let Some(byte) = to_byte(character) {
            data.push(byte);
            continue;
        }
        match find_handler(errors)? {
            Handler::Ignore => {}
            Handler::Replace => data.push(b'?'),
            Handler::Backslash => {
                let mut escape = String::new();
                write_number(&mut escape, character);
                // This can be longer than the character was. The rest of the text needs room too.
                let rest = text.len().saturating_sub(position);
                let more = rest.saturating_add(escape.len());
                vm.reserve(data.len().saturating_add(more))?;
                let result = data.try_reserve(more);
                result.map_err(|_| Raised::memory_error())?;
                data.extend_from_slice(escape.as_bytes());
            }
            Handler::Strict => {
                let wrong = text.chars().skip(position);
                let count = wrong.take_while(|&next| to_byte(next).is_none()).count();
                return Err(cannot_encode(encoding, character, position, count));
            }
        }
    }
    let data = data.into_boxed_slice();
    Ok(vm.heap.alloc(Bytes { data }))
}

/// `data.decode(encoding, errors)`. `None` stands for a missing argument.
pub fn decode(
    vm: &Vm,
    data: &[u8],
    encoding: Option<&str>,
    errors: Option<&str>,
) -> Result<Value, Raised> {
    check_names(encoding, errors)?;
    if data.is_empty() {
        // `CPython` does not even look for the encoding.
        return vm.heap.alloc_str("");
    }
    let encoding = find_encoding(encoding)?;
    let mut text = TextBuilder::new();
    if encoding == Encoding::Latin1 {
        for &byte in data {
            vm.check_stop()?;
            text.push_char(vm, char::from(byte))?;
        }
        return text.finish(vm);
    }
    let error = match from_utf8(data) {
        Ok(text) if encoding == Encoding::Utf8 || text.is_ascii() => {
            return vm.heap.alloc_str(text);
        }
        Ok(_) => None,
        Err(error) => Some(error),
    };
    let handler = find_handler(errors)?;
    if encoding == Encoding::Ascii {
        for (position, &byte) in data.iter().enumerate() {
            vm.check_stop()?;
            match handler {
                _ if byte.is_ascii() => text.push_char(vm, char::from(byte))?,
                Handler::Ignore | Handler::Replace | Handler::Backslash => {
                    push_replacement(vm, &mut text, handler, &[byte])?;
                }
                Handler::Strict => {
                    let reason = "ordinal not in range(128)";
                    return Err(cannot_decode("ascii", &[byte], position, reason));
                }
            }
        }
        return text.finish(vm);
    }
    if handler == Handler::Strict
        && let Some(error) = error
    {
        let position = error.valid_up_to();
        let wrong = data.get(position..).unwrap_or_default();
        let wrong = wrong.get(..error.error_len().unwrap_or(wrong.len()));
        let wrong = wrong.unwrap_or_default();
        let reason = match (error.error_len(), wrong.first()) {
            (None, _) => "unexpected end of data",
            (_, Some(0xC2..=0xF4)) => "invalid continuation byte",
            _ => "invalid start byte",
        };
        return Err(cannot_decode("utf-8", wrong, position, reason));
    }
    // Both languages take the longest start of a character as one mistake.
    for chunk in data.utf8_chunks() {
        vm.check_stop()?;
        text.push(vm, chunk.valid())?;
        if !chunk.invalid().is_empty() {
            push_replacement(vm, &mut text, handler, chunk.invalid())?;
        }
    }
    text.finish(vm)
}

/// Adds what stands for bytes that are no character.
fn push_replacement(
    vm: &Vm,
    text: &mut TextBuilder,
    handler: Handler,
    wrong: &[u8],
) -> Result<(), Raised> {
    match handler {
        Handler::Strict | Handler::Ignore => Ok(()),
        Handler::Replace => text.push_char(vm, char::REPLACEMENT_CHARACTER),
        Handler::Backslash => wrong.iter().try_for_each(|&byte| {
            let mut escape = String::new();
            write_number(&mut escape, char::from(byte));
            text.push(vm, &escape)
        }),
    }
}

/// `CPython` passes these names on as C strings.
fn check_names(encoding: Option<&str>, errors: Option<&str>) -> Result<(), Raised> {
    let mut names = encoding.into_iter().chain(errors);
    if names.any(|name| name.contains('\0')) {
        return Err(Raised::value_error("embedded null character"));
    }
    Ok(())
}

fn find_encoding(name: Option<&str>) -> Result<Encoding, Raised> {
    // Nearly every program writes one of these.
    let Some(name) = name.filter(|&name| name != "utf-8" && name != "utf8") else {
        return Ok(Encoding::Utf8);
    };
    let normal = normalize(name);
    find_normal(&normal)
        .or_else(|| {
            // `CPython` replaces dots only for the other names of an encoding. These two
            // are main names, so `utf.8` is unknown.
            let without_dots = normal.replace('.', "_");
            let is_main = matches!(without_dots.as_str(), "utf_8" | "latin_1");
            if is_main {
                None
            } else {
                find_normal(&without_dots)
            }
        })
        .unwrap_or_else(|| {
            Err(Raised::new(
                ErrorKind::LookupError,
                format!("unknown encoding: {name}"),
            ))
        })
}

/// Small letters, and one `_` for everything between the ASCII letters, digits and dots.
fn normalize(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    let mut is_gap = false;
    for character in name.chars() {
        if !character.is_ascii_alphanumeric() && character != '.' {
            is_gap = true;
            continue;
        }
        if is_gap && !result.is_empty() {
            result.push('_');
        }
        is_gap = false;
        result.push(character.to_ascii_lowercase());
    }
    result
}

/// Returns `None` for a name that `CPython` does not know.
fn find_normal(name: &str) -> Option<Result<Encoding, Raised>> {
    Some(match name {
        "cp65001" | "u8" | "utf" | "utf8" | "utf8_ucs2" | "utf8_ucs4" | "utf_8" => {
            Ok(Encoding::Utf8)
        }
        "646" | "ansi_x3.4_1968" | "ansi_x3.4_1986" | "ansi_x3_4_1968" | "ascii" | "cp367"
        | "csascii" | "ibm367" | "iso646_us" | "iso_646.irv_1991" | "iso_ir_6" | "us"
        | "us_ascii" => Ok(Encoding::Ascii),
        "8859" | "cp819" | "csisolatin1" | "ibm819" | "iso8859" | "iso8859_1" | "iso_8859_1"
        | "iso_8859_1_1987" | "iso_ir_100" | "l1" | "latin" | "latin1" | "latin_1" => {
            Ok(Encoding::Latin1)
        }
        _ if OTHER_ENCODINGS.split(' ').any(|other| other == name) => {
            Err(Raised::not_supported(&format!("the encoding '{name}'")))
        }
        _ => return None,
    })
}

/// The other names in `CPython`. A program that uses one of them is right, so an error about
/// an unknown name would be wrong.
const OTHER_ENCODINGS: &str = "\
    037 1026 1125 1140 1250 1251 1252 1253 1254 1255 1256 1257 1258 273 424 437 500 775 850 \
    852 855 857 858 860 861 862 863 864 865 866 869 932 936 949 950 arabic asmo_708 base64 \
    base64_codec base_64 big5 big5_hkscs big5_tw big5hkscs bz2 bz2_codec charmap chinese cp037 \
    cp1006 cp1026 cp1051 cp1125 cp1140 cp1250 cp1251 cp1252 cp1253 cp1254 cp1255 cp1256 cp1257 \
    cp1258 cp1361 cp154 cp273 cp424 cp437 cp500 cp720 cp737 cp775 cp850 cp852 cp855 cp856 \
    cp857 cp858 cp860 cp861 cp862 cp863 cp864 cp865 cp866 cp866u cp869 cp874 cp875 cp932 cp936 \
    cp949 cp950 cp_gr cp_is csbig5 csibm037 csibm1026 csibm273 csibm424 csibm500 csibm855 \
    csibm857 csibm858 csibm860 csibm861 csibm863 csibm864 csibm865 csibm866 csibm869 \
    csiso2022jp csiso2022kr csiso58gb231280 csisolatin2 csisolatin3 csisolatin4 csisolatin5 \
    csisolatin6 csisolatinarabic csisolatincyrillic csisolatingreek csisolatinhebrew cskoi8r \
    cspc775baltic cspc850multilingual cspc862latinhebrew cspc8codepage437 cspcp852 csptcp154 \
    csshiftjis cyrillic cyrillic_asian ebcdic_cp_be ebcdic_cp_ca ebcdic_cp_ch ebcdic_cp_he \
    ebcdic_cp_nl ebcdic_cp_us ebcdic_cp_wt ecma_114 ecma_118 elot_928 euc_cn euc_jis2004 \
    euc_jis_2004 euc_jisx0213 euc_jp euc_kr euccn eucgb2312_cn eucjis2004 eucjisx0213 eucjp \
    euckr gb18030 gb18030_2000 gb2312 gb2312_1980 gb2312_80 gbk greek greek8 hebrew hex \
    hex_codec hkscs hp_roman8 hz hz_gb hz_gb_2312 hzgb ibm037 ibm039 ibm1026 ibm1051 ibm1125 \
    ibm1140 ibm273 ibm424 ibm437 ibm500 ibm775 ibm850 ibm852 ibm855 ibm857 ibm858 ibm860 \
    ibm861 ibm862 ibm863 ibm864 ibm865 ibm866 ibm869 idna iso2022_jp iso2022_jp_1 iso2022_jp_2 \
    iso2022_jp_2004 iso2022_jp_3 iso2022_jp_ext iso2022_kr iso2022jp iso2022jp_1 iso2022jp_2 \
    iso2022jp_2004 iso2022jp_3 iso2022jp_ext iso2022kr iso8859_10 iso8859_11 iso8859_13 \
    iso8859_14 iso8859_15 iso8859_16 iso8859_2 iso8859_3 iso8859_4 iso8859_5 iso8859_6 \
    iso8859_7 iso8859_8 iso8859_9 iso_2022_jp iso_2022_jp_1 iso_2022_jp_2 iso_2022_jp_2004 \
    iso_2022_jp_3 iso_2022_jp_ext iso_2022_kr iso_8859_10 iso_8859_10_1992 iso_8859_11 \
    iso_8859_11_2001 iso_8859_13 iso_8859_14 iso_8859_14_1998 iso_8859_15 iso_8859_16 \
    iso_8859_16_2001 iso_8859_2 iso_8859_2_1987 iso_8859_3 iso_8859_3_1988 iso_8859_4 \
    iso_8859_4_1988 iso_8859_5 iso_8859_5_1988 iso_8859_6 iso_8859_6_1987 iso_8859_7 \
    iso_8859_7_1987 iso_8859_8 iso_8859_8_1988 iso_8859_9 iso_8859_9_1989 iso_celtic \
    iso_ir_101 iso_ir_109 iso_ir_110 iso_ir_126 iso_ir_127 iso_ir_138 iso_ir_144 iso_ir_148 \
    iso_ir_157 iso_ir_166 iso_ir_199 iso_ir_226 iso_ir_58 jisx0213 johab koi8_r koi8_t koi8_u \
    korean ks_c_5601 ks_c_5601_1987 ks_x_1001 ksc5601 ksx1001 kz1048 kz_1048 l10 l2 l3 l4 l5 \
    l6 l7 l8 l9 latin10 latin2 latin3 latin4 latin5 latin6 latin7 latin8 latin9 mac_arabic \
    mac_centeuro mac_croatian mac_cyrillic mac_farsi mac_greek mac_iceland mac_latin2 \
    mac_roman mac_romanian mac_turkish maccentraleurope maccyrillic macgreek maciceland \
    macintosh maclatin2 macroman macturkish ms1361 ms932 ms936 ms949 ms950 ms_kanji mskanji \
    palmos pt154 ptcp154 punycode quopri quopri_codec quoted_printable quotedprintable r8 \
    raw_unicode_escape rk1048 roman8 rot13 rot_13 ruscii s_jis s_jis_2004 s_jisx0213 shift_jis \
    shift_jis_2004 shift_jisx0213 shiftjis shiftjis2004 shiftjisx0213 sjis sjis_2004 sjisx0213 \
    strk1048_2002 thai tis620 tis_620 tis_620_0 tis_620_2529_0 tis_620_2529_1 u16 u32 u7 u_jis \
    uhc ujis undefined unicode_1_1_utf_7 unicode_escape unicodebigunmarked \
    unicodelittleunmarked utf16 utf32 utf7 utf_16 utf_16_be utf_16_le utf_16be utf_16le utf_32 \
    utf_32_be utf_32_le utf_32be utf_32le utf_7 utf_8_sig uu uu_codec windows_1250 \
    windows_1251 windows_1252 windows_1253 windows_1254 windows_1255 windows_1256 windows_1257 \
    windows_1258 x_mac_japanese x_mac_korean x_mac_simp_chinese x_mac_trad_chinese zip zlib \
    zlib_codec";

fn find_handler(name: Option<&str>) -> Result<Handler, Raised> {
    match name {
        None | Some("strict") => Ok(Handler::Strict),
        Some("ignore") => Ok(Handler::Ignore),
        Some("replace") => Ok(Handler::Replace),
        Some("backslashreplace") => Ok(Handler::Backslash),
        Some(
            name @ ("namereplace" | "surrogateescape" | "surrogatepass" | "xmlcharrefreplace"),
        ) => Err(Raised::not_supported(&format!(
            "the error handler '{name}'"
        ))),
        Some(name) => Err(Raised::new(
            ErrorKind::LookupError,
            format!("unknown error handler name '{name}'"),
        )),
    }
}

/// `position` counts characters, and `count` is the number of wrong ones in a row.
#[cold]
fn cannot_encode(encoding: Encoding, character: char, position: usize, count: usize) -> Raised {
    let (name, limit) = match encoding {
        Encoding::Latin1 => ("latin-1", 256),
        _ => ("ascii", 128),
    };
    let what = if count > 1 {
        let last = position.saturating_add(count).saturating_sub(1);
        format!("characters in position {position}-{last}")
    } else {
        let mut escape = String::new();
        write_number(&mut escape, character);
        format!("character '{escape}' in position {position}")
    };
    Raised::new(
        ErrorKind::UnicodeEncodeError,
        format!("'{name}' codec can't encode {what}: ordinal not in range({limit})"),
    )
}

#[cold]
fn cannot_decode(encoding: &str, wrong: &[u8], position: usize, reason: &str) -> Raised {
    let what = if let &[byte] = wrong {
        format!("byte {byte:#04x} in position {position}")
    } else {
        let last = position.saturating_add(wrong.len()).saturating_sub(1);
        format!("bytes in position {position}-{last}")
    };
    Raised::new(
        ErrorKind::UnicodeDecodeError,
        format!("'{encoding}' codec can't decode {what}: {reason}"),
    )
}
