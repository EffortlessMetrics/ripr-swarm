//! #21938: an error built in a `map_err` closure
//! (`.map_err(|e| E::Io(code(e)))?`) has no `Err(..)` on its line, so a test
//! that pins another variant of `E` confirmed the change through the enum's
//! name. The fixture is reduced from versionize `src/primitives.rs`, whose two
//! `String` closures that test suite passes on both versions.

use ripr::{
    CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum VersionizeError {
    Io(i32),
    Serialize(String),
    Deserialize(String),
    StringLength(usize),
    VecLength(usize),
}

pub type VersionizeResult<T> = std::result::Result<T, VersionizeError>;

pub const MAX_STRING_LEN: usize = 16;
pub const MAX_VEC_SIZE: usize = 16;

pub trait Versionize {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> VersionizeResult<()>;
    fn deserialize<R: std::io::Read>(reader: &mut R) -> VersionizeResult<Self>
    where
        Self: Sized;
}

impl Versionize for usize {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> VersionizeResult<()> {
        writer
            .write_all(&(*self as u64).to_le_bytes())
            .map_err(|ref err| VersionizeError::Serialize(format!("{:?}", err)))?;
        Ok(())
    }

    fn deserialize<R: std::io::Read>(reader: &mut R) -> VersionizeResult<Self> {
        let mut bytes = [0u8; 8];
        reader
            .read_exact(&mut bytes)
            .map_err(|ref err| VersionizeError::Deserialize(format!("{:?}", err)))?;
        Ok(u64::from_le_bytes(bytes) as usize)
    }
}

impl Versionize for u8 {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> VersionizeResult<()> {
        writer
            .write_all(&[*self])
            .map_err(|ref err| VersionizeError::Serialize(format!("{:?}", err)))?;
        Ok(())
    }

    fn deserialize<R: std::io::Read>(reader: &mut R) -> VersionizeResult<Self> {
        let mut byte = [0u8; 1];
        reader
            .read_exact(&mut byte)
            .map_err(|ref err| VersionizeError::Deserialize(format!("{:?}", err)))?;
        Ok(byte[0])
    }
}

impl Versionize for String {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> VersionizeResult<()> {
        if self.len() > MAX_STRING_LEN {
            return Err(VersionizeError::StringLength(self.len()));
        }

        self.len().serialize(writer)?;
        writer
            .write_all(self.as_bytes())
            .map_err(|e| VersionizeError::Io(e.raw_os_error().unwrap_or(1)))?;
        Ok(())
    }

    fn deserialize<R: std::io::Read>(mut reader: &mut R) -> VersionizeResult<Self> {
        let len = usize::deserialize(&mut reader)?;
        if len > MAX_STRING_LEN {
            return Err(VersionizeError::StringLength(len));
        }

        let mut v = vec![0u8; len];
        reader
            .read_exact(v.as_mut_slice())
            .map_err(|e| VersionizeError::Io(e.raw_os_error().unwrap_or(1)))?;
        String::from_utf8(v)
            .map_err(|err| VersionizeError::Deserialize(format!("Utf8 error: {:?}", err)))
    }
}

impl<T: Versionize> Versionize for Vec<T> {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> VersionizeResult<()> {
        if self.len() > MAX_VEC_SIZE {
            return Err(VersionizeError::VecLength(self.len()));
        }
        self.len().serialize(writer)?;
        for element in self {
            element.serialize(writer)?;
        }
        Ok(())
    }

    fn deserialize<R: std::io::Read>(reader: &mut R) -> VersionizeResult<Self> {
        let len = usize::deserialize(reader)?;
        if len > MAX_VEC_SIZE {
            return Err(VersionizeError::VecLength(len));
        }
        let mut v = Vec::new();
        for _ in 0..len {
            let element = T::deserialize(reader)
                .map_err(|ref err| VersionizeError::Deserialize(format!("{:?}", err)))?;
            v.push(element);
        }
        Ok(v)
    }
}

HELPERS#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_corrupted_string_len() {
        let mut buffer = vec![0u8; 32];
        let string = String::from("some string");
        string.serialize(&mut buffer.as_mut_slice()).unwrap();
        buffer[3] = 1;
        assert_eq!(
            <String as Versionize>::deserialize(&mut buffer.as_slice()).unwrap_err(),
            VersionizeError::StringLength(16777227)
        );
    }

    #[test]
    fn test_corrupted_vec_len() {
        let mut buffer = vec![0u8; 32];
        vec![1u8, 2].serialize(&mut buffer.as_mut_slice()).unwrap();
        buffer[3] = 1;
        assert_eq!(
            <Vec<u8> as Versionize>::deserialize(&mut buffer.as_slice()).unwrap_err(),
            VersionizeError::VecLength(16777218)
        );
    }

    #[test]
    fn test_string_limit() {
        let mut snapshot = vec![0u8; 64];
        let err = String::from_utf8(vec![123u8; MAX_STRING_LEN + 1])
            .unwrap()
            .serialize(&mut snapshot.as_mut_slice())
            .unwrap_err();
        assert_eq!(err, VersionizeError::StringLength(MAX_STRING_LEN + 1));
    }

    #[test]
    fn test_ser_de_string() {
        let mut buffer = vec![0u8; 32];
        let value = "some string".to_string();
        value.serialize(&mut buffer.as_mut_slice()).unwrap();
        assert_eq!(
            <String as Versionize>::deserialize(&mut buffer.as_slice()).unwrap(),
            value
        );
    }
EXTRA}
"#;

/// The two changed lines: `serialize` (versionize line 87) and `deserialize`
/// (line 107).
const ROWS: [&str; 2] = [
    ".write_all(self.as_bytes())",
    ".read_exact(v.as_mut_slice())",
];

/// A short writer makes `serialize` fail; a short buffer makes `deserialize`.
const FAIL_SERIALIZE: &str = "String::serialize(&String::from(\"ab\"), &mut &mut [0u8; 9][..])";
const FAIL_DESERIALIZE: &str =
    "<String as Versionize>::deserialize(&mut &[2u8, 0, 0, 0, 0, 0, 0, 0, 97][..])";

/// Production functions that hand the `String` closure's error on as another.
const REMAPPERS: &str = r#"pub fn classify(result: VersionizeResult<()>) -> VersionizeResult<()> {
    result.map_err(|e| match e {
        VersionizeError::Io(1) => VersionizeError::VecLength(0),
        other => other,
    })
}

pub fn store(name: &str, writer: &mut &mut [u8]) -> VersionizeResult<()> {
    name.to_string().serialize(writer).map_err(|e| match e {
        VersionizeError::Io(1) => VersionizeError::VecLength(0),
        other => other,
    })
}

"#;

fn source(extra: &str) -> String {
    SOURCE.replace("HELPERS", "").replace("EXTRA", extra)
}

fn test_fn(body: &str) -> String {
    format!("\n    #[test]\n    fn pins() {{\n        {body}\n    }}\n")
}

/// The closure line of `row`, 1-based, and its diff as `git diff` writes it.
fn closure_change(source: &str, row: &str) -> Result<(usize, String), String> {
    let lines: Vec<&str> = source.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.trim() == row)
        .ok_or_else(|| format!("no line `{row}`"))?
        + 1;
    let (first, last) = (at.saturating_sub(3), at + 3);
    let mut body = String::new();
    for (index, line) in lines.iter().enumerate().take(last + 1).skip(first) {
        if index == at {
            let old = line.replace("unwrap_or(1)", "unwrap_or(0)");
            body.push_str(&format!("-{old}\n+{line}\n"));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{start},7 +{start},7 @@\n{body}",
        start = first + 1
    );
    Ok((at + 1, diff))
}

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check(source: &str, diff: &str) -> Result<CheckOutput, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-closure-built-error-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let write = |path: &str, text: &str| {
        std::fs::write(repo.0.join(path), text).map_err(|error| error.to_string())
    };
    std::fs::create_dir_all(repo.0.join("src")).map_err(|error| error.to_string())?;
    write(
        "Cargo.toml",
        "[package]\nname = \"closure-built-error\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", source)?;
    write("diff.patch", diff)?;
    check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
}

/// The class of the changed closure's `error_path` finding.
fn class_of(source: &str, row: &str) -> Result<ExposureClass, String> {
    let (line, diff) = closure_change(source, row)?;
    let output = check(source, &diff)?;
    output
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::ErrorPath
                && finding.probe.location.line == line
                && finding.probe.expression.contains("VersionizeError::Io(")
        })
        .map(|finding| finding.class.clone())
        .ok_or_else(|| format!("no error_path finding at line {line}"))
}

/// Each `(row, test body)` fixture must read `exposed`.
fn assert_exposed(helpers: &str, cases: &[(usize, String)]) -> Result<(), String> {
    for (row, body) in cases {
        let source = SOURCE
            .replace("HELPERS", helpers)
            .replace("EXTRA", &test_fn(body));
        let class = class_of(&source, ROWS[*row])?;
        assert_eq!(class, ExposureClass::Exposed, "row {row}: {body}");
    }
    Ok(())
}

#[test]
fn a_test_that_pins_the_changed_variant_keeps_exposed() -> Result<(), String> {
    let mut cases = Vec::new();
    for (row, call) in [(0, FAIL_SERIALIZE), (1, FAIL_DESERIALIZE)] {
        for body in [
            // `unwrap_err` with `assert_eq!`, direct and through a binding.
            format!("assert_eq!({call}.unwrap_err(), VersionizeError::Io(1));"),
            format!(
                "let err = {call}.unwrap_err();\n        assert_eq!(err, VersionizeError::Io(1));"
            ),
            // A payload pin in a pattern.
            format!("assert!(matches!({call}, Err(VersionizeError::Io(1))));"),
        ] {
            cases.push((row, body));
        }
    }
    assert_exposed("", &cases)
}

#[test]
fn pins_of_other_variants_do_not_expose_either_closure() -> Result<(), String> {
    for row in ROWS {
        // The unchanged versionize shape, and one more pin of each kind.
        for extra in [
            String::new(),
            test_fn(
                "assert!(matches!(String::serialize(&\"x\".repeat(17), &mut Vec::new()), Err(VersionizeError::StringLength(_))));",
            ),
            test_fn(
                "assert!(matches!(<Vec<u8> as Versionize>::deserialize(&mut &[1u8, 0, 0, 0, 0, 0, 0, 0][..]), Err(VersionizeError::Deserialize(_))));",
            ),
        ] {
            let class = class_of(&source(&extra), row)?;
            assert_ne!(class, ExposureClass::Exposed, "{row} {extra}");
        }
    }
    Ok(())
}

#[test]
fn a_caller_or_helper_that_remaps_the_error_keeps_exposed() -> Result<(), String> {
    assert_exposed(REMAPPERS, &[
        // The result of the owner's call is handed to a remapping function.
        (
            0,
            format!(
                "let result = {FAIL_SERIALIZE};\n        assert_eq!(classify(result).unwrap_err(), VersionizeError::VecLength(0));"
            ),
        ),
        // A wrapper that reaches the owner.
        (
            0,
            "assert_eq!(store(\"ab\", &mut &mut [0u8; 9][..]).unwrap_err(), VersionizeError::VecLength(0));"
                .to_string(),
        ),
    ])
}

#[test]
fn a_same_named_function_that_converts_the_error_keeps_exposed() -> Result<(), String> {
    // `Vec<String>::deserialize` formats the `String` closure's error.
    assert_exposed("", &[(
        1,
        "let _ = <String as Versionize>::deserialize(&mut &[0u8; 8][..]);\n        let expected = format!(\"{:?}\", VersionizeError::Io(1));\n        assert_eq!(<Vec<String> as Versionize>::deserialize(&mut &[1u8, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0][..]).unwrap_err(), VersionizeError::Deserialize(expected));"
            .to_string(),
    )])
}
