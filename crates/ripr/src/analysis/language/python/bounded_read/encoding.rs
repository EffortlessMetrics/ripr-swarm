//! Read the source's PEP 263 declaration from the original bytes. The Git diff
//! reader supplies UTF-8 lines, so a different codec cannot safely be applied
//! to the working-tree source alone.

use super::{CappedReadError, SourceReadFailure};

pub(super) fn decode_source(bytes: Vec<u8>) -> Result<String, CappedReadError> {
    let declared = coding_cookie(&bytes);
    // Some Latin-1 literals are also valid UTF-8 sequences, with a different
    // value. ASCII alone has the same meaning under either encoding.
    if let Some(name) = declared
        && is_latin1(name)
        && !bytes.is_ascii()
    {
        return Err(encoding_error(Some(name), "source requires Latin-1"));
    }
    String::from_utf8(bytes).map_err(|error| {
        encoding_error(
            coding_cookie(error.as_bytes()),
            &error.utf8_error().to_string(),
        )
    })
}

fn encoding_error(declared: Option<&str>, detail: &str) -> CappedReadError {
    // The name consists only of ASCII codec-name characters. Even a very long
    // unknown name must fit the output contract's bounded detail.
    let declared = declared.map(|name| {
        if name.len() > 64 {
            format!("{}…", &name[..64])
        } else {
            name.to_owned()
        }
    });
    CappedReadError::Read(SourceReadFailure::Encoding {
        declared,
        detail: detail.to_owned(),
    })
}

fn is_latin1(name: &str) -> bool {
    // CPython normalizes these codec families using the first twelve
    // characters, including spellings such as iso-8859-1-unix. Its codec
    // lookup also reads `.` like `_` (`iso.8859.1`, `iso.ir.100`), and the
    // tokenizer accepts `iso-latin-1`.
    let prefix = name[..name.len().min(12)]
        .to_ascii_lowercase()
        .replace(['_', '.'], "-");
    prefix.starts_with("latin-1-")
        || prefix.starts_with("iso-8859-1-")
        || prefix.starts_with("iso-latin-1-")
        || matches!(
            prefix.as_str(),
            "latin-1"
                | "iso-latin-1"
                | "latin1"
                | "latin"
                | "iso-8859-1"
                | "iso8859-1"
                | "iso8859"
                | "8859"
                | "l1"
                | "cp819"
                | "ibm819"
                | "csisolatin1"
                | "iso-ir-100"
        )
}

fn coding_cookie(bytes: &[u8]) -> Option<&str> {
    let mut source = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    for _ in 0..2 {
        let line = skip_bytes(source, b" \t\x0c");
        if let Some(comment) = line.strip_prefix(b"#") {
            let end = comment
                .iter()
                .position(|b| matches!(b, b'\r' | b'\n'))
                .unwrap_or(comment.len());
            if let Some(name) = comment_cookie(&comment[..end]) {
                return Some(name);
            }
            source = &comment[end..];
        } else {
            source = line;
        }
        // Only a comment or blank first line permits a second-line cookie.
        source = source
            .strip_prefix(b"\r\n")
            .or_else(|| source.strip_prefix(b"\r"))
            .or_else(|| source.strip_prefix(b"\n"))?;
    }
    None
}

fn comment_cookie(comment: &[u8]) -> Option<&str> {
    comment.windows(6).enumerate().find_map(|(index, word)| {
        if word != b"coding" {
            return None;
        }
        let (&separator, rest) = comment[index + 6..].split_first()?;
        if !matches!(separator, b':' | b'=') {
            return None;
        }
        let name = skip_bytes(rest, b" \t");
        let length = name
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            .count();
        std::str::from_utf8(&name[..length])
            .ok()
            .filter(|name| !name.is_empty())
    })
}

fn skip_bytes<'a>(bytes: &'a [u8], allowed: &[u8]) -> &'a [u8] {
    &bytes[bytes.iter().take_while(|b| allowed.contains(b)).count()..]
}
