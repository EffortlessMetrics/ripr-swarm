use std::borrow::Cow;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

pub(super) fn valid_name(name: &str) -> bool {
    !matches!(
        name,
        "" | "_"
            | "init"
            | "break"
            | "default"
            | "func"
            | "interface"
            | "select"
            | "case"
            | "defer"
            | "go"
            | "map"
            | "struct"
            | "chan"
            | "else"
            | "goto"
            | "package"
            | "switch"
            | "const"
            | "fallthrough"
            | "if"
            | "range"
            | "type"
            | "continue"
            | "for"
            | "import"
            | "return"
            | "var"
    ) && name.chars().enumerate().all(|(i, c)| {
        c == '_'
            || c.general_category_group() == GeneralCategoryGroup::Letter
            || (i > 0 && c.general_category() == GeneralCategory::DecimalNumber)
    })
}

// Keep a borrowed path for the common case. The admitted path alphabet is
// portable ASCII. Named Go escapes produce characters outside that alphabet.
pub(super) fn import_path(literal: &str) -> Option<Cow<'_, str>> {
    let path = if let Some(raw) = literal.strip_prefix('`') {
        let raw = raw.strip_suffix('`')?;
        if raw.contains('\r') {
            Cow::Owned(raw.replace('\r', ""))
        } else {
            Cow::Borrowed(raw)
        }
    } else {
        let text = literal.strip_prefix('"')?.strip_suffix('"')?;
        if text.contains('\\') {
            Cow::Owned(decode_numeric_escapes(text)?)
        } else {
            Cow::Borrowed(text)
        }
    };
    let bounded = path != "C"
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~+".contains(&b))
        });
    bounded.then_some(path)
}

fn decode_numeric_escapes(text: &str) -> Option<String> {
    let mut rest = text;
    let mut decoded = String::with_capacity(text.len());
    while let Some((prefix, escape)) = rest.split_once('\\') {
        decoded.push_str(prefix);
        let (radix, width, digits) = match escape.as_bytes().first()? {
            b'x' => (16, 2, &escape[1..]),
            b'u' => (16, 4, &escape[1..]),
            b'U' => (16, 8, &escape[1..]),
            b'0'..=b'7' => (8, 3, escape),
            _ => return None,
        };
        let (digits, tail) = digits.split_at_checked(width)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let ascii = u8::from_str_radix(digits, radix).ok()?;
        if !ascii.is_ascii() {
            return None;
        }
        decoded.push(char::from(ascii));
        rest = tail;
    }
    decoded.push_str(rest);
    Some(decoded)
}
