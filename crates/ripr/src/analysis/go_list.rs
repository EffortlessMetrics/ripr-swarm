//! Transport decoding for explicitly requested `go list -json -test -e` output.
//! A record can name files in the toolchain or cache. Paths and errors here
//! are concrete process output and have no repository or semantic authority.

use std::io::{self, Read};

mod records;
pub use records::{GoListError, GoListModule, GoListPackage};

/// Caller-selected limits. String bytes count the JSON spelling between
/// quotes (including escapes). Depth counts the outer object as one.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum total stream bytes, including inter-record whitespace.
    pub bytes: usize,
    /// Maximum number of package objects.
    pub packages: usize,
    /// Maximum nesting of arrays and objects in one row.
    pub depth: usize,
    /// Maximum raw bytes inside a single JSON key or string value.
    pub string_bytes: usize,
}

/// Stream failures retain no partial records.
#[non_exhaustive]
#[derive(Debug)]
pub enum ParseError {
    /// The reader failed before a clean EOF.
    Read(io::Error),
    /// At least one selected resource bound was exceeded.
    OutputTooLarge,
    /// Output is empty, invalid JSON, or outside the package record shape.
    MalformedOutput,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(err) => write!(f, "could not read go list output: {err}"),
            Self::OutputTooLarge => f.write_str("go list output exceeds its configured limits"),
            Self::MalformedOutput => {
                f.write_str("expected a complete stream of go list package objects")
            }
        }
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read(err) => Some(err),
            _ => None,
        }
    }
}

/// Decode consecutive package objects. Retain rows only if the entire stream
/// terminates cleanly. A selected package set must produce at least one row.
/// The caller owns the pipe deadline and cancellation.
///
/// ```
/// use ripr::analysis::go_list::{Limits, parse};
///
/// let input = br#"{"ImportPath":"local/p"}{"ImportPath":"local/p.test","Name":"main"}"#;
/// let limits = Limits { bytes: 512, packages: 2, depth: 4, string_bytes: 64 };
/// let rows = parse(input.as_slice(), limits)?;
/// assert_eq!(rows[1].import_path, "local/p.test");
/// # Ok::<(), ripr::analysis::go_list::ParseError>(())
/// ```
pub fn parse(mut reader: impl Read, limits: Limits) -> Result<Vec<GoListPackage>, ParseError> {
    let mut rows = Vec::new();
    let mut frame = Frame::default();
    let mut remaining = limits.bytes;
    let mut buffer = [0; 8192];
    loop {
        // One byte beyond the cap distinguishes exact-length EOF from truncation.
        let request = buffer.len().min(remaining.saturating_add(1));
        let count = match reader.read(&mut buffer[..request]) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            result => result.map_err(ParseError::Read)?,
        };
        if count == 0 {
            return if rows.is_empty() || !frame.bytes.is_empty() {
                Err(ParseError::MalformedOutput)
            } else {
                Ok(rows)
            };
        }
        let admitted = count.min(remaining);
        remaining -= admitted;
        for &byte in &buffer[..admitted] {
            if frame.bytes.is_empty() {
                match byte {
                    b' ' | b'\n' | b'\r' | b'\t' => continue,
                    b'{' if rows.len() == limits.packages => {
                        return Err(ParseError::OutputTooLarge);
                    }
                    b'{' => {}
                    _ => return Err(ParseError::MalformedOutput),
                }
            }
            if frame.push(byte, limits)? {
                // from_slice can skip invalid UTF-8 in an unknown string field.
                let json =
                    std::str::from_utf8(&frame.bytes).map_err(|_| ParseError::MalformedOutput)?;
                let row: GoListPackage =
                    serde_json::from_str(json).map_err(|_| ParseError::MalformedOutput)?;
                if row.import_path.is_empty() {
                    return Err(ParseError::MalformedOutput);
                }
                rows.push(row);
                frame.bytes.clear();
            }
        }
        if admitted < count {
            return Err(ParseError::OutputTooLarge);
        }
    }
}

// Inspect lexical bounds on *all* values, including fields serde skips.
#[derive(Default)]
struct Frame {
    bytes: Vec<u8>,
    closers: Vec<u8>,
    string_bytes: Option<usize>,
    escaped: bool,
}

impl Frame {
    fn push(&mut self, byte: u8, limits: Limits) -> Result<bool, ParseError> {
        self.bytes.push(byte);
        if let Some(length) = &mut self.string_bytes {
            if byte == b'"' && !self.escaped {
                self.string_bytes = None;
            } else {
                *length += 1;
                if *length > limits.string_bytes {
                    return Err(ParseError::OutputTooLarge);
                }
                self.escaped = byte == b'\\' && !self.escaped;
            }
        } else {
            match byte {
                b'"' => self.string_bytes = Some(0),
                b'{' | b'[' => {
                    if self.closers.len() == limits.depth {
                        return Err(ParseError::OutputTooLarge);
                    }
                    self.closers.push(if byte == b'{' { b'}' } else { b']' });
                }
                b'}' | b']' if self.closers.pop() != Some(byte) => {
                    return Err(ParseError::MalformedOutput);
                }
                _ => {}
            }
        }
        Ok(self.closers.is_empty())
    }
}

#[cfg(test)]
mod tests;
