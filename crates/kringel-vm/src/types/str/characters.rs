//! What Python knows about single characters: spaces, digits, and what `repr` shows.
//!
//! The tests compare all characters with `CPython` 3.12.

/// Whether a character is a space for `str.split()`, `str.strip()` and `str.isspace()`.
///
/// Python also counts four separators between groups of data, which Rust does not. For
/// `int()` and `float()`, use [`is_number_space`].
pub const fn is_space(character: char) -> bool {
    character.is_whitespace() || matches!(character, '\u{1c}'..='\u{1f}')
}

/// Whether `int()` and `float()` skip a character before and after a number. Unlike
/// [`is_space`], this leaves out the four separators.
pub const fn is_number_space(character: char) -> bool {
    character.is_whitespace()
}

/// Whether a byte is a space for the methods of `bytes`, and for `int()` and `float()` of
/// `bytes`. Only six bytes are.
pub const fn is_space_byte(byte: u8) -> bool {
    matches!(byte, b'\t'..=b'\r' | b' ')
}

/// The value of a decimal digit of any script. `int()` and `float()` accept all of them.
///
/// Digits like `²` have no value here, as in `str.isdecimal()`.
pub fn decimal_digit(character: char) -> Option<u32> {
    if character.is_ascii() {
        return character.to_digit(10);
    }
    let next = ZEROS.partition_point(|&zero| zero <= character);
    let &zero = ZEROS.get(next.checked_sub(1)?)?;
    let digit = u32::from(character).checked_sub(u32::from(zero))?;
    (digit < 10).then_some(digit)
}

/// The digit 0 of each script outside of ASCII. The other nine digits follow it.
#[rustfmt::skip]
const ZEROS: &[char] = &[
    '\u{660}', '\u{6f0}', '\u{7c0}', '\u{966}', '\u{9e6}', '\u{a66}', '\u{ae6}', '\u{b66}',
    '\u{be6}', '\u{c66}', '\u{ce6}', '\u{d66}', '\u{de6}', '\u{e50}', '\u{ed0}', '\u{f20}',
    '\u{1040}', '\u{1090}', '\u{17e0}', '\u{1810}', '\u{1946}', '\u{19d0}', '\u{1a80}',
    '\u{1a90}', '\u{1b50}', '\u{1bb0}', '\u{1c40}', '\u{1c50}', '\u{a620}', '\u{a8d0}',
    '\u{a900}', '\u{a9d0}', '\u{a9f0}', '\u{aa50}', '\u{abf0}', '\u{ff10}', '\u{104a0}',
    '\u{10d30}', '\u{11066}', '\u{110f0}', '\u{11136}', '\u{111d0}', '\u{112f0}', '\u{11450}',
    '\u{114d0}', '\u{11650}', '\u{116c0}', '\u{11730}', '\u{118e0}', '\u{11950}', '\u{11c50}',
    '\u{11d50}', '\u{11da0}', '\u{11f50}', '\u{16a60}', '\u{16ac0}', '\u{16b50}', '\u{1d7ce}',
    '\u{1d7d8}', '\u{1d7e2}', '\u{1d7ec}', '\u{1d7f6}', '\u{1e140}', '\u{1e2f0}', '\u{1e4f0}',
    '\u{1e950}', '\u{1fbf0}',
];

/// Whether `repr` shows a character that is not ASCII.
///
/// Rust also escapes the marks that change the character before them, and `CPython` does not.
/// Rust knows newer characters than Python 3.12 does, so those are shown too.
pub fn is_printable(character: char) -> bool {
    if character.escape_debug().count() == 1 || character.is_alphabetic() {
        return true;
    }
    is_in(MARKS, character)
}

/// Whether one of the groups has this character. Each one is its first and last character,
/// and the groups are in order.
fn is_in(groups: &[(char, char)], character: char) -> bool {
    let next = groups.partition_point(|&(_, last)| last < character);
    let group = groups.get(next);
    group.is_some_and(|&(first, _)| first <= character)
}

/// `str.isalpha()`. Rust also counts numbers such as `Ⅷ`, circled letters and many marks.
pub fn is_letter(character: char) -> bool {
    character.is_alphabetic()
        && (character.is_ascii() || !(character.is_numeric() || is_in(NOT_LETTERS, character)))
}

/// `str.isdecimal()`
pub fn is_decimal(character: char) -> bool {
    decimal_digit(character).is_some()
}

/// `str.isdigit()`: decimal digits, and others that stand for one digit, such as `²`.
pub fn is_digit(character: char) -> bool {
    decimal_digit(character).is_some() || is_in(OTHER_DIGITS, character)
}

/// `str.isnumeric()`: also `½`, `Ⅷ` and the Chinese characters for numbers.
pub fn is_numeric(character: char) -> bool {
    character.is_numeric() || NUMBER_WORDS.binary_search(&character).is_ok()
}

/// `str.isalnum()`
pub fn is_alphanumeric(character: char) -> bool {
    is_letter(character) || is_numeric(character)
}

/// `str.isprintable()`
pub fn is_shown(character: char) -> bool {
    matches!(character, ' '..='~') || (!character.is_ascii() && is_printable(character))
}

/// Whether a name can continue with this character.
pub fn is_name_part(character: char) -> bool {
    if character.is_ascii() {
        return character == '_' || character.is_ascii_alphanumeric();
    }
    let is_known =
        character.is_alphabetic() || decimal_digit(character).is_some() || is_in(MARKS, character);
    (is_known && !is_in(NOT_IN_NAMES, character)) || is_in(ONLY_IN_NAMES, character)
}

/// Whether a name can start with this character.
pub fn is_name_start(character: char) -> bool {
    match character {
        '_' | '\u{1885}' | '\u{1886}' | '\u{2118}' | '\u{212e}' => true,
        // These become two characters in the normal form of a name, and the first is a mark.
        '\u{e33}' | '\u{eb3}' | '\u{ff9e}' | '\u{ff9f}' => false,
        _ => {
            // `Ⅷ` is a number, but Unicode takes it for a letter here.
            let is_letter_number = character.is_numeric() && character.is_alphabetic();
            (is_letter(character) || is_letter_number) && is_name_part(character)
        }
    }
}

/// Whether a character has the form for the start of a word, such as `ǅ`.
pub const fn is_title(character: char) -> bool {
    matches!(
        character,
        'ǅ' | 'ǈ' | 'ǋ' | 'ǲ' | 'ᾈ'..='ᾏ' | 'ᾘ'..='ᾟ' | 'ᾨ'..='ᾯ' | 'ᾼ' | 'ῌ' | 'ῼ'
    )
}

/// Whether a character has a case, so that the next letter of a word is a small one.
pub const fn is_cased(character: char) -> bool {
    character.is_lowercase() || character.is_uppercase() || is_title(character)
}

/// The form of a character at the start of a word. Unused places are `None`.
pub fn to_title(character: char) -> [Option<char>; 3] {
    let single = |character| [Some(character), None, None];
    match character {
        // The large Georgian letters are only for text in capitals.
        'ა'..='ჺ' | 'ჽ'..='ჿ' => single(character),
        'Ǆ'..='ǆ' => single('ǅ'),
        'Ǉ'..='ǉ' => single('ǈ'),
        'Ǌ'..='ǌ' => single('ǋ'),
        'Ǳ'..='ǳ' => single('ǲ'),
        // Greek letters with a small iota below them. The large ones are 8 places further.
        '\u{1f80}'..='\u{1faf}' => {
            single(char::from_u32(u32::from(character) | 8).unwrap_or(character))
        }
        'ᾳ' | 'ᾼ' => single('ᾼ'),
        'ῃ' | 'ῌ' => single('ῌ'),
        'ῳ' | 'ῼ' => single('ῼ'),
        _ => {
            let mut upper = character.to_uppercase();
            let mut result = [upper.next(), upper.next(), upper.next()];
            let [_, others @ ..] = &mut result;
            for other in others.iter_mut().flatten() {
                *other = match (character, *other) {
                    ('ŉ', _) => *other,
                    // The mark below the letter stays small.
                    ('ᾲ' | 'ᾴ' | 'ᾷ' | 'ῂ' | 'ῄ' | 'ῇ' | 'ῲ' | 'ῴ' | 'ῷ', 'Ι') => {
                        '\u{345}'
                    }
                    // `ß` becomes `Ss`.
                    _ => other.to_lowercase().next().unwrap_or(*other),
                };
            }
            result
        }
    }
}

/// The first and last characters of the groups of marks that `CPython` shows and Rust escapes.
/// The test `printable_characters_match_cpython` compares all characters with `CPython`.
#[rustfmt::skip]
const MARKS: &[(char, char)] = &[
    ('\u{300}', '\u{362}'), ('\u{483}', '\u{489}'), ('\u{591}', '\u{5af}'),
    ('\u{658}', '\u{658}'), ('\u{6df}', '\u{6ec}'), ('\u{740}', '\u{74a}'),
    ('\u{7eb}', '\u{7f3}'), ('\u{7fd}', '\u{82d}'), ('\u{859}', '\u{85b}'),
    ('\u{898}', '\u{8e1}'), ('\u{8ea}', '\u{954}'), ('\u{9bc}', '\u{9bc}'),
    ('\u{9cd}', '\u{9cd}'), ('\u{9fe}', '\u{9fe}'), ('\u{a3c}', '\u{a3c}'),
    ('\u{a4d}', '\u{a4d}'), ('\u{abc}', '\u{abc}'), ('\u{acd}', '\u{acd}'),
    ('\u{afd}', '\u{aff}'), ('\u{b3c}', '\u{b3c}'), ('\u{b4d}', '\u{b4d}'),
    ('\u{b55}', '\u{b55}'), ('\u{bcd}', '\u{bcd}'), ('\u{c3c}', '\u{c3c}'),
    ('\u{c4d}', '\u{c4d}'), ('\u{cbc}', '\u{cbc}'), ('\u{ccd}', '\u{ccd}'),
    ('\u{d3b}', '\u{d3c}'), ('\u{d4d}', '\u{d4d}'), ('\u{dca}', '\u{dca}'),
    ('\u{e47}', '\u{e4e}'), ('\u{eba}', '\u{eba}'), ('\u{ec8}', '\u{ece}'),
    ('\u{f18}', '\u{f39}'), ('\u{f84}', '\u{f87}'), ('\u{fc6}', '\u{fc6}'),
    ('\u{1037}', '\u{103a}'), ('\u{135d}', '\u{135f}'), ('\u{1714}', '\u{1715}'),
    ('\u{1734}', '\u{1734}'), ('\u{17b4}', '\u{17dd}'), ('\u{180b}', '\u{180d}'),
    ('\u{180f}', '\u{180f}'), ('\u{1939}', '\u{193b}'), ('\u{1a60}', '\u{1a7c}'),
    ('\u{1a7f}', '\u{1a7f}'), ('\u{1ab0}', '\u{1acb}'), ('\u{1b34}', '\u{1b44}'),
    ('\u{1b6b}', '\u{1bf3}'), ('\u{1c37}', '\u{1c37}'), ('\u{1cd0}', '\u{1cf9}'),
    ('\u{1dc0}', '\u{1dff}'), ('\u{20d0}', '\u{20f0}'), ('\u{2cef}', '\u{2cf1}'),
    ('\u{2d7f}', '\u{2d7f}'), ('\u{302a}', '\u{302f}'), ('\u{3099}', '\u{309a}'),
    ('\u{a66f}', '\u{a6f1}'), ('\u{a806}', '\u{a82c}'), ('\u{a8c4}', '\u{a8c4}'),
    ('\u{a8e0}', '\u{a953}'), ('\u{a9b3}', '\u{a9c0}'), ('\u{aabf}', '\u{aac1}'),
    ('\u{aaf6}', '\u{aaf6}'), ('\u{abed}', '\u{abed}'), ('\u{fe00}', '\u{fe0f}'),
    ('\u{fe20}', '\u{fe2f}'), ('\u{101fd}', '\u{101fd}'), ('\u{102e0}', '\u{102e0}'),
    ('\u{10a38}', '\u{10a3a}'), ('\u{10a3f}', '\u{10a3f}'), ('\u{10ae5}', '\u{10ae6}'),
    ('\u{10efd}', '\u{10eff}'), ('\u{10f46}', '\u{10f50}'), ('\u{10f82}', '\u{10f85}'),
    ('\u{11046}', '\u{11046}'), ('\u{11070}', '\u{11070}'), ('\u{1107f}', '\u{110ba}'),
    ('\u{11133}', '\u{11134}'), ('\u{11173}', '\u{11173}'), ('\u{111c0}', '\u{111cc}'),
    ('\u{11235}', '\u{11236}'), ('\u{112e9}', '\u{112ea}'), ('\u{1133b}', '\u{1133c}'),
    ('\u{1134d}', '\u{1134d}'), ('\u{11366}', '\u{1136c}'), ('\u{11370}', '\u{11374}'),
    ('\u{11442}', '\u{11446}'), ('\u{1145e}', '\u{1145e}'), ('\u{114c2}', '\u{114c3}'),
    ('\u{115bf}', '\u{115c0}'), ('\u{1163f}', '\u{1163f}'), ('\u{116b6}', '\u{116b7}'),
    ('\u{1172b}', '\u{1172b}'), ('\u{11839}', '\u{1183a}'), ('\u{1193d}', '\u{11943}'),
    ('\u{119e0}', '\u{119e0}'), ('\u{11a33}', '\u{11a47}'), ('\u{11a98}', '\u{11a99}'),
    ('\u{11c3f}', '\u{11c3f}'), ('\u{11d42}', '\u{11d45}'), ('\u{11d97}', '\u{11d97}'),
    ('\u{11f41}', '\u{11f42}'), ('\u{13440}', '\u{13455}'), ('\u{16af0}', '\u{16af4}'),
    ('\u{16b30}', '\u{16b36}'), ('\u{16fe4}', '\u{16fe4}'), ('\u{1bc9d}', '\u{1bc9d}'),
    ('\u{1cf00}', '\u{1cf2d}'), ('\u{1cf30}', '\u{1cf46}'), ('\u{1d165}', '\u{1d172}'),
    ('\u{1d17b}', '\u{1d244}'), ('\u{1da00}', '\u{1da84}'), ('\u{1da9b}', '\u{1da9f}'),
    ('\u{1daa1}', '\u{1daaf}'), ('\u{1e130}', '\u{1e136}'), ('\u{1e2ae}', '\u{1e2ae}'),
    ('\u{1e2ec}', '\u{1e2ef}'), ('\u{1e4ec}', '\u{1e4ef}'), ('\u{1e8d0}', '\u{1e8d6}'),
    ('\u{1e944}', '\u{1e94a}'), ('\u{e0100}', '\u{e01ef}'),
];

/// What Rust calls alphabetic and Unicode does not call a letter: marks that stand for vowels
/// and letters in circles. `character_tests_match_cpython` compares all characters.
#[rustfmt::skip]
const NOT_LETTERS: &[(char, char)] = &[
    ('\u{345}', '\u{36f}'), ('\u{5b0}', '\u{5c7}'), ('\u{610}', '\u{61a}'),
    ('\u{64b}', '\u{65f}'), ('\u{670}', '\u{670}'), ('\u{6d6}', '\u{6e4}'),
    ('\u{6e7}', '\u{6ed}'), ('\u{711}', '\u{711}'), ('\u{730}', '\u{73f}'),
    ('\u{7a6}', '\u{7b0}'), ('\u{816}', '\u{817}'), ('\u{81b}', '\u{823}'),
    ('\u{825}', '\u{827}'), ('\u{829}', '\u{82c}'), ('\u{8d4}', '\u{903}'),
    ('\u{93a}', '\u{93b}'), ('\u{93e}', '\u{94f}'), ('\u{955}', '\u{957}'),
    ('\u{962}', '\u{963}'), ('\u{981}', '\u{983}'), ('\u{9be}', '\u{9cc}'),
    ('\u{9d7}', '\u{9d7}'), ('\u{9e2}', '\u{9e3}'), ('\u{a01}', '\u{a03}'),
    ('\u{a3e}', '\u{a51}'), ('\u{a70}', '\u{a71}'), ('\u{a75}', '\u{a83}'),
    ('\u{abe}', '\u{acc}'), ('\u{ae2}', '\u{ae3}'), ('\u{afa}', '\u{b03}'),
    ('\u{b3e}', '\u{b57}'), ('\u{b62}', '\u{b63}'), ('\u{b82}', '\u{b82}'),
    ('\u{bbe}', '\u{bcc}'), ('\u{bd7}', '\u{c04}'), ('\u{c3e}', '\u{c56}'),
    ('\u{c62}', '\u{c63}'), ('\u{c81}', '\u{c83}'), ('\u{cbe}', '\u{cd6}'),
    ('\u{ce2}', '\u{ce3}'), ('\u{cf3}', '\u{d03}'), ('\u{d3e}', '\u{d4c}'),
    ('\u{d57}', '\u{d57}'), ('\u{d62}', '\u{d63}'), ('\u{d81}', '\u{d83}'),
    ('\u{dcf}', '\u{df3}'), ('\u{e31}', '\u{e31}'), ('\u{e34}', '\u{e3a}'),
    ('\u{e4d}', '\u{e4d}'), ('\u{eb1}', '\u{eb1}'), ('\u{eb4}', '\u{ebc}'),
    ('\u{ecd}', '\u{ecd}'), ('\u{f71}', '\u{f83}'), ('\u{f8d}', '\u{fbc}'),
    ('\u{102b}', '\u{103e}'), ('\u{1056}', '\u{1059}'), ('\u{105e}', '\u{1060}'),
    ('\u{1062}', '\u{1064}'), ('\u{1067}', '\u{106d}'), ('\u{1071}', '\u{1074}'),
    ('\u{1082}', '\u{108d}'), ('\u{108f}', '\u{109d}'), ('\u{1712}', '\u{1713}'),
    ('\u{1732}', '\u{1733}'), ('\u{1752}', '\u{1753}'), ('\u{1772}', '\u{1773}'),
    ('\u{17b6}', '\u{17c8}'), ('\u{1885}', '\u{1886}'), ('\u{18a9}', '\u{18a9}'),
    ('\u{1920}', '\u{1938}'), ('\u{1a17}', '\u{1a1b}'), ('\u{1a55}', '\u{1a74}'),
    ('\u{1abf}', '\u{1b04}'), ('\u{1b35}', '\u{1b43}'), ('\u{1b80}', '\u{1b82}'),
    ('\u{1ba1}', '\u{1bad}'), ('\u{1be7}', '\u{1bf1}'), ('\u{1c24}', '\u{1c36}'),
    ('\u{1dd3}', '\u{1df4}'), ('\u{24b6}', '\u{24e9}'), ('\u{2de0}', '\u{2dff}'),
    ('\u{a674}', '\u{a67b}'), ('\u{a69e}', '\u{a69f}'), ('\u{a802}', '\u{a802}'),
    ('\u{a80b}', '\u{a80b}'), ('\u{a823}', '\u{a827}'), ('\u{a880}', '\u{a881}'),
    ('\u{a8b4}', '\u{a8c5}'), ('\u{a8ff}', '\u{a8ff}'), ('\u{a926}', '\u{a92a}'),
    ('\u{a947}', '\u{a952}'), ('\u{a980}', '\u{a983}'), ('\u{a9b4}', '\u{a9bf}'),
    ('\u{a9e5}', '\u{a9e5}'), ('\u{aa29}', '\u{aa36}'), ('\u{aa43}', '\u{aa43}'),
    ('\u{aa4c}', '\u{aa4d}'), ('\u{aa7b}', '\u{aa7d}'), ('\u{aab0}', '\u{aab0}'),
    ('\u{aab2}', '\u{aab4}'), ('\u{aab7}', '\u{aab8}'), ('\u{aabe}', '\u{aabe}'),
    ('\u{aaeb}', '\u{aaef}'), ('\u{aaf5}', '\u{aaf5}'), ('\u{abe3}', '\u{abea}'),
    ('\u{fb1e}', '\u{fb1e}'), ('\u{10376}', '\u{1037a}'), ('\u{10a01}', '\u{10a0f}'),
    ('\u{10d24}', '\u{10d27}'), ('\u{10eab}', '\u{10eac}'), ('\u{11000}', '\u{11002}'),
    ('\u{11038}', '\u{11045}'), ('\u{11073}', '\u{11074}'), ('\u{11080}', '\u{11082}'),
    ('\u{110b0}', '\u{110c2}'), ('\u{11100}', '\u{11102}'), ('\u{11127}', '\u{11132}'),
    ('\u{11145}', '\u{11146}'), ('\u{11180}', '\u{11182}'), ('\u{111b3}', '\u{111bf}'),
    ('\u{111ce}', '\u{111cf}'), ('\u{1122c}', '\u{1123e}'), ('\u{11241}', '\u{11241}'),
    ('\u{112df}', '\u{11303}'), ('\u{1133e}', '\u{1134c}'), ('\u{11357}', '\u{11357}'),
    ('\u{11362}', '\u{11363}'), ('\u{11435}', '\u{11445}'), ('\u{114b0}', '\u{114c1}'),
    ('\u{115af}', '\u{115be}'), ('\u{115dc}', '\u{115dd}'), ('\u{11630}', '\u{11640}'),
    ('\u{116ab}', '\u{116b5}'), ('\u{1171d}', '\u{1172a}'), ('\u{1182c}', '\u{11838}'),
    ('\u{11930}', '\u{1193c}'), ('\u{11940}', '\u{11940}'), ('\u{11942}', '\u{11942}'),
    ('\u{119d1}', '\u{119df}'), ('\u{119e4}', '\u{119e4}'), ('\u{11a01}', '\u{11a0a}'),
    ('\u{11a35}', '\u{11a39}'), ('\u{11a3b}', '\u{11a3e}'), ('\u{11a51}', '\u{11a5b}'),
    ('\u{11a8a}', '\u{11a97}'), ('\u{11c2f}', '\u{11c3e}'), ('\u{11c92}', '\u{11cb6}'),
    ('\u{11d31}', '\u{11d43}'), ('\u{11d47}', '\u{11d47}'), ('\u{11d8a}', '\u{11d96}'),
    ('\u{11ef3}', '\u{11f01}'), ('\u{11f03}', '\u{11f03}'), ('\u{11f34}', '\u{11f40}'),
    ('\u{16f4f}', '\u{16f4f}'), ('\u{16f51}', '\u{16f92}'), ('\u{16ff0}', '\u{16ff1}'),
    ('\u{1bc9e}', '\u{1bc9e}'), ('\u{1e000}', '\u{1e02a}'), ('\u{1e08f}', '\u{1e08f}'),
    ('\u{1e947}', '\u{1e947}'), ('\u{1f130}', '\u{1f189}'),
];

/// Characters for one digit that are not decimal digits.
#[rustfmt::skip]
const OTHER_DIGITS: &[(char, char)] = &[
    ('\u{b2}', '\u{b3}'), ('\u{b9}', '\u{b9}'), ('\u{1369}', '\u{1371}'),
    ('\u{19da}', '\u{19da}'), ('\u{2070}', '\u{2070}'), ('\u{2074}', '\u{2079}'),
    ('\u{2080}', '\u{2089}'), ('\u{2460}', '\u{2468}'), ('\u{2474}', '\u{247c}'),
    ('\u{2488}', '\u{2490}'), ('\u{24ea}', '\u{24ea}'), ('\u{24f5}', '\u{24fd}'),
    ('\u{24ff}', '\u{24ff}'), ('\u{2776}', '\u{277e}'), ('\u{2780}', '\u{2788}'),
    ('\u{278a}', '\u{2792}'), ('\u{10a40}', '\u{10a43}'), ('\u{10e60}', '\u{10e68}'),
    ('\u{11052}', '\u{1105a}'), ('\u{1f100}', '\u{1f10a}'),
];

/// Chinese characters for numbers. Unicode calls them letters, so Rust does not know the
/// number.
#[rustfmt::skip]
const NUMBER_WORDS: &[char] = &[
    '\u{3405}', '\u{3483}', '\u{382a}', '\u{3b4d}', '\u{4e00}', '\u{4e03}', '\u{4e07}',
    '\u{4e09}', '\u{4e5d}', '\u{4e8c}', '\u{4e94}', '\u{4e96}', '\u{4ebf}', '\u{4ec0}',
    '\u{4edf}', '\u{4ee8}', '\u{4f0d}', '\u{4f70}', '\u{5104}', '\u{5146}', '\u{5169}',
    '\u{516b}', '\u{516d}', '\u{5341}', '\u{5343}', '\u{5344}', '\u{5345}', '\u{534c}',
    '\u{53c1}', '\u{53c2}', '\u{53c3}', '\u{53c4}', '\u{56db}', '\u{58f1}', '\u{58f9}',
    '\u{5e7a}', '\u{5efe}', '\u{5eff}', '\u{5f0c}', '\u{5f0d}', '\u{5f0e}', '\u{5f10}',
    '\u{62fe}', '\u{634c}', '\u{67d2}', '\u{6f06}', '\u{7396}', '\u{767e}', '\u{8086}',
    '\u{842c}', '\u{8cae}', '\u{8cb3}', '\u{8d30}', '\u{9621}', '\u{9646}', '\u{964c}',
    '\u{9678}', '\u{96f6}', '\u{f96b}', '\u{f973}', '\u{f978}', '\u{f9b2}', '\u{f9d1}',
    '\u{f9d3}', '\u{f9fd}', '\u{20001}', '\u{20064}', '\u{200e2}', '\u{20121}', '\u{2092a}',
    '\u{20983}', '\u{2098c}', '\u{2099c}', '\u{20aea}', '\u{20afd}', '\u{20b19}',
    '\u{22390}', '\u{22998}', '\u{23b1b}', '\u{2626d}', '\u{2f890}',
];

/// Letters and marks that cannot be in a name.
#[rustfmt::skip]
const NOT_IN_NAMES: &[(char, char)] = &[
    ('\u{37a}', '\u{37a}'), ('\u{488}', '\u{489}'), ('\u{6e9}', '\u{6e9}'),
    ('\u{7fe}', '\u{7ff}'), ('\u{f1a}', '\u{f1f}'), ('\u{f2a}', '\u{f34}'),
    ('\u{f36}', '\u{f36}'), ('\u{f38}', '\u{f38}'), ('\u{f85}', '\u{f85}'),
    ('\u{17d4}', '\u{17d6}'), ('\u{17d8}', '\u{17db}'), ('\u{1abe}', '\u{1abe}'),
    ('\u{1b74}', '\u{1b7e}'), ('\u{1cd3}', '\u{1cd3}'), ('\u{20dd}', '\u{20e0}'),
    ('\u{20e2}', '\u{20e4}'), ('\u{24b6}', '\u{24e9}'), ('\u{2e2f}', '\u{2e2f}'),
    ('\u{a670}', '\u{a673}'), ('\u{a67e}', '\u{a67e}'), ('\u{a828}', '\u{a82b}'),
    ('\u{a8f8}', '\u{a8fa}'), ('\u{a8fc}', '\u{a8fc}'), ('\u{a92e}', '\u{a92f}'),
    ('\u{fc5e}', '\u{fc63}'), ('\u{fdfa}', '\u{fdfb}'), ('\u{fe70}', '\u{fe70}'),
    ('\u{fe72}', '\u{fe72}'), ('\u{fe74}', '\u{fe74}'), ('\u{fe76}', '\u{fe76}'),
    ('\u{fe78}', '\u{fe78}'), ('\u{fe7a}', '\u{fe7a}'), ('\u{fe7c}', '\u{fe7c}'),
    ('\u{fe7e}', '\u{fe7e}'), ('\u{111c5}', '\u{111c8}'), ('\u{11a3f}', '\u{11a46}'),
    ('\u{1d16a}', '\u{1d16c}'), ('\u{1d183}', '\u{1d184}'), ('\u{1d18c}', '\u{1d1a9}'),
    ('\u{1d1ae}', '\u{1d241}'), ('\u{1da37}', '\u{1da3a}'), ('\u{1da6d}', '\u{1da74}'),
    ('\u{1da76}', '\u{1da83}'), ('\u{1f130}', '\u{1f149}'), ('\u{1f150}', '\u{1f169}'),
    ('\u{1f170}', '\u{1f189}'),
];

/// Everything else that can be in a name, but not at its start.
#[rustfmt::skip]
const ONLY_IN_NAMES: &[(char, char)] = &[
    ('\u{b7}', '\u{b7}'), ('\u{387}', '\u{387}'), ('\u{f3e}', '\u{f3f}'),
    ('\u{1369}', '\u{1371}'), ('\u{19da}', '\u{19da}'), ('\u{203f}', '\u{2040}'),
    ('\u{2054}', '\u{2054}'), ('\u{2118}', '\u{2118}'), ('\u{212e}', '\u{212e}'),
    ('\u{abec}', '\u{abec}'), ('\u{fe33}', '\u{fe34}'), ('\u{fe4d}', '\u{fe4f}'),
    ('\u{ff3f}', '\u{ff3f}'),
];
