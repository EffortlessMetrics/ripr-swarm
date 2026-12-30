//! #20645: the exact boundary test that `ripr repair` asks for closes a guard
//! that returns an error.
//!
//! `if grams > 30_000 { return Err(QuoteError::TooHeavy); }` is the ordinary
//! Rust validation shape. A test that pins the exact error at `30_000` passes
//! on the changed comparison and fails on the old one, but the repo seam used
//! to refuse every error-variant assertion on a predicate, so the repair loop
//! ended with the gap open while `ripr check` read the change as exposed.
//!
//! The first two tests grade many small owners in one crate, so each row costs
//! no extra analysis run. The refused rows are owners whose old and new
//! versions can return the same error at the boundary, or tests that do not
//! read the boundary call's result.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Row {
    /// The module, and the prefix of its test.
    name: &'static str,
    /// The module body. The owner is `check` and its boundary is `30`.
    owner: &'static str,
    /// The body of one test, with the module's items in scope.
    test: &'static str,
}

const CLOSED: &[Row] = &[
    Row {
        name: "unit_variant",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyA, Empty }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyA);
    }
    if n == 0 {
        return Err(E::Empty);
    }
    Ok(n)
}",
        test: "assert_eq!(check(30), Err(E::HeavyA));",
    },
    Row {
        name: "record_payload",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyB { n: u32 } }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyB { n });
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(E::HeavyB { n: 30 }));",
    },
    Row {
        name: "tail_if",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyC }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        Err(E::HeavyC)
    } else {
        Ok(5)
    }
}",
        test: "assert_eq!(check(30), Err(E::HeavyC));",
    },
    Row {
        name: "matches_macro",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyD }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyD);
    }
    Ok(5)
}",
        test: "assert!(matches!(check(30), Err(E::HeavyD)));",
    },
    Row {
        name: "unwrap_err",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyE }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyE);
    }
    Ok(5)
}",
        test: "assert_eq!(check(30).unwrap_err(), E::HeavyE);",
    },
    Row {
        name: "numeric_u16",
        owner: "pub fn check(n: u32) -> Result<u32, u16> {
    if n >= 30 {
        return Err(404);
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(404));",
    },
    Row {
        name: "numeric_u16_assert_suffix",
        owner: "pub fn check(n: u32) -> Result<u32, u16> {
    if n >= 30 {
        return Err(404);
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(404u16));",
    },
    Row {
        name: "numeric_u8",
        owner: "pub fn check(n: u32) -> Result<u32, u8> {
    if n >= 30 {
        return Err(9);
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(9));",
    },
    Row {
        name: "message",
        owner: "pub fn check(n: u32) -> Result<u32, String> {
    if n >= 30 {
        return Err(\"parcel is too heavy\".to_string());
    }
    if n == 0 {
        return Err(\"parcel is empty\".to_string());
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(\"parcel is too heavy\".to_string()));",
    },
    // The rest of the owner is not written out, but nothing else in the crate
    // builds the variant: the `Display` arm only matches it.
    Row {
        name: "only_source",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyF, Odd }
impl std::fmt::Display for E {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            E::HeavyF => f.write_str(\"heavy\"),
            E::Odd => f.write_str(\"odd\"),
        }
    }
}
fn even(n: u32) -> Result<u32, E> {
    if n % 2 == 1 { Err(E::Odd) } else { Ok(n) }
}
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyF);
    }
    let kept = even(n)?;
    Ok(kept)
}",
        test: "assert_eq!(check(30), Err(E::HeavyF));",
    },
    // The other exit is a call, and nothing it may call leads back.
    Row {
        name: "helper_beside",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyI }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyI);
    }
    total(n)
}
fn total(n: u32) -> Result<u32, E> {
    Ok(rate(n) + 1)
}
fn rate(n: u32) -> u32 {
    n * 2
}",
        test: "assert_eq!(check(30), Err(E::HeavyI));",
    },
    // `T` has a method of the same name; the receiver is an `S`.
    Row {
        name: "own_method",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyJ }
pub struct S { pub k: u32 }
pub struct T { pub k: u32 }
impl S {
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n >= 30 {
            return Err(E::HeavyJ);
        }
        Ok(5)
    }
}
impl T {
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n > 20 {
            return Err(E::HeavyJ);
        }
        Ok(5)
    }
}",
        test: "let s = S { k: 5 };
    assert_eq!(s.check(30), Err(E::HeavyJ));",
    },
    Row {
        name: "own_associated",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyK }
pub struct Parcel { pub k: u32 }
pub struct Letter { pub k: u32 }
impl Parcel {
    pub fn check(n: u32) -> Result<u32, E> {
        if n >= 30 {
            return Err(E::HeavyK);
        }
        Ok(5)
    }
}
impl Letter {
    pub fn check(n: u32) -> Result<u32, E> {
        if n > 20 {
            return Err(E::HeavyK);
        }
        Ok(5)
    }
}",
        test: "assert_eq!(Parcel::check(30), Err(E::HeavyK));",
    },
];

const REFUSED: &[Row] = &[
    Row {
        name: "numeric_equal_fallback_binary",
        owner: "pub fn check(n: u32) -> Result<u32, u16> {
    if n >= 30 {
        return Err(404);
    }
    Err(0b110010100)
}",
        test: "assert_eq!(check(30), Err(404));",
    },
    // The constant holds the number the guard returns.
    Row {
        name: "numeric_constant_fallback",
        owner: "const NOT_FOUND: u16 = 404;
pub fn check(n: u32) -> Result<u32, u16> {
    if n >= 30 {
        return Err(404);
    }
    Err(NOT_FOUND)
}",
        test: "assert_eq!(check(30), Err(404));",
    },
    // The old code reaches the second guard and returns the same error.
    Row {
        name: "second_guard",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameA }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameA);
    }
    if n > 20 {
        return Err(E::SameA);
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(E::SameA));",
    },
    Row {
        name: "tail_helper",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameB }
fn inner(n: u32) -> Result<u32, E> {
    if n / 10 == 3 { Err(E::SameB) } else { Ok(n) }
}
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameB);
    }
    inner(n)
}",
        test: "assert_eq!(check(30), Err(E::SameB));",
    },
    Row {
        name: "converted_error",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameC }
impl From<std::num::TryFromIntError> for E {
    fn from(_: std::num::TryFromIntError) -> Self { Self::SameC }
}
pub fn check(n: u32) -> Result<u8, E> {
    if n >= 30 {
        return Err(E::SameC);
    }
    let small = u8::try_from(n * 9)?;
    Ok(small)
}",
        test: "assert_eq!(check(30), Err(E::SameC));",
    },
    Row {
        name: "macro_built",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameD }
macro_rules! refuse { () => { Err(E::SameD) }; }
fn inner(n: u32) -> Result<u32, E> {
    if n == 30 { refuse!() } else { Ok(n) }
}
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameD);
    }
    inner(n)
}",
        test: "assert_eq!(check(30), Err(E::SameD));",
    },
    // The next element takes the same guard.
    Row {
        name: "looped",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameE }
pub fn check(n: u32) -> Result<u32, E> {
    for step in 0..3 {
        if n >= 30 {
            return Err(E::SameE);
        }
        if n + step == 32 {
            return Err(E::SameE);
        }
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(E::SameE));",
    },
    Row {
        name: "recursive",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameF }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameF);
    }
    if n < 25 {
        return Ok(n);
    }
    check(n + 1)
}",
        test: "assert_eq!(check(30), Err(E::SameF));",
    },
    Row {
        name: "same_message",
        owner: "pub fn check(n: u32) -> Result<u32, String> {
    if n >= 30 {
        return Err(\"bad parcel\".to_string());
    }
    if n > 20 {
        return Err(String::from(\"bad parcel\"));
    }
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(\"bad parcel\".to_string()));",
    },
    // The assertion also passes when the guard is not taken.
    Row {
        name: "either_outcome",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyG }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyG);
    }
    Ok(5)
}",
        test: "assert!(matches!(check(30), Err(E::HeavyG) | Ok(_)));",
    },
    // The boundary call's result is dropped; the pin reads another input.
    Row {
        name: "other_input",
        owner: "#[derive(Debug, PartialEq)] pub enum E { HeavyH }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::HeavyH);
    }
    Ok(5)
}",
        test: "let _ = check(30);
        assert_eq!(check(99), Err(E::HeavyH));",
    },
    // The owner is entered again, further away than one call.
    Row {
        name: "two_calls_back",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameG }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameG);
    }
    if n < 25 {
        return Ok(n);
    }
    next(n)
}
fn next(n: u32) -> Result<u32, E> {
    step(n)
}
fn step(n: u32) -> Result<u32, E> {
    check(n + 1)
}",
        test: "assert_eq!(check(30), Err(E::SameG));",
    },
    Row {
        name: "function_value",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameH }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameH);
    }
    if n < 25 {
        return Ok(n);
    }
    let again: fn(u32) -> Result<u32, E> = check;
    again(n + 1)
}",
        test: "assert_eq!(check(30), Err(E::SameH));",
    },
    Row {
        name: "mapped_owner",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameQ }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameQ);
    }
    if n < 25 {
        return Ok(n);
    }
    (n + 1..n + 2).map(check).next().unwrap_or(Ok(5))
}",
        test: "assert_eq!(check(30), Err(E::SameQ));",
    },
    Row {
        name: "handed_on_owner",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameR }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameR);
    }
    if n < 25 {
        return Ok(n);
    }
    run(check, n)
}
fn run(call: fn(u32) -> Result<u32, E>, n: u32) -> Result<u32, E> {
    call(n + 1)
}",
        test: "assert_eq!(check(30), Err(E::SameR));",
    },
    Row {
        name: "mapped_value",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameI }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameI);
    }
    (n..40).map(next).next().unwrap_or(Ok(5))
}
fn next(n: u32) -> Result<u32, E> {
    if n < 25 {
        Ok(n)
    } else {
        check(n + 1)
    }
}",
        test: "assert_eq!(check(30), Err(E::SameI));",
    },
    Row {
        name: "through_a_macro",
        owner: "macro_rules! again {
    ($n:expr) => {
        check($n + 1)
    };
}
#[derive(Debug, PartialEq)] pub enum E { SameJ }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameJ);
    }
    if n < 25 {
        return Ok(n);
    }
    again!(n)
}",
        test: "assert_eq!(check(30), Err(E::SameJ));",
    },
    Row {
        name: "through_a_trait",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameK }
pub struct S;
pub trait Go {
    fn go(&self, n: u32) -> Result<u32, E>;
}
impl Go for S {
    fn go(&self, n: u32) -> Result<u32, E> {
        self.next(n)
    }
}
impl S {
    fn next(&self, n: u32) -> Result<u32, E> {
        self.check(n + 1)
    }
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n >= 30 {
            return Err(E::SameK);
        }
        if n < 25 {
            return Ok(n);
        }
        self.go(n)
    }
}",
        test: "let s = S;
    assert_eq!(s.check(30), Err(E::SameK));",
    },
    // The pinned call is another type's method of the same name.
    Row {
        name: "other_method",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameL }
pub struct S { pub k: u32 }
pub struct T { pub k: u32 }
impl S {
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n >= 30 {
            return Err(E::SameL);
        }
        Ok(5)
    }
}
impl T {
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n > 20 {
            return Err(E::SameL);
        }
        Ok(5)
    }
}",
        test: "let t = T { k: 5 };
    assert_eq!(t.check(30), Err(E::SameL));",
    },
    Row {
        name: "other_associated",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameM }
pub struct S { pub k: u32 }
pub struct T { pub k: u32 }
impl S {
    pub fn check(n: u32) -> Result<u32, E> {
        if n >= 30 {
            return Err(E::SameM);
        }
        Ok(5)
    }
}
impl T {
    pub fn check(n: u32) -> Result<u32, E> {
        if n > 20 {
            return Err(E::SameM);
        }
        Ok(5)
    }
}",
        test: "assert_eq!(T::check(30), Err(E::SameM));",
    },
    Row {
        name: "both_methods",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameN }
pub struct S { pub k: u32 }
pub struct T { pub k: u32 }
impl S {
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n >= 30 {
            return Err(E::SameN);
        }
        Ok(5)
    }
}
impl T {
    pub fn check(&self, n: u32) -> Result<u32, E> {
        if n > 20 {
            return Err(E::SameN);
        }
        Ok(5)
    }
}",
        test: "let s = S { k: 5 };
    let t = T { k: 5 };
    assert_eq!(s.check(3), Ok(5));
    assert_eq!(t.check(30), Err(E::SameN));",
    },
    // The test hands the owner a way to return the same error.
    Row {
        name: "callers_error",
        owner: "#[derive(Debug, PartialEq)] pub enum E { SameO }
pub fn check(n: u32, rest: impl Fn(u32) -> Result<u32, E>) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameO);
    }
    rest(n)
}",
        test: "let rest = |_| Err(E::SameO);
    assert_eq!(check(30, rest), Err(E::SameO));",
    },
    // A derive may build the variant from outside data. ripr reads the source
    // without building it, so the crate needs no dependency for the derive.
    Row {
        name: "parsed_error",
        owner: "#[derive(Debug, PartialEq, Deserialize)] pub enum E { SameP }
pub fn check(n: u32) -> Result<u32, E> {
    if n >= 30 {
        return Err(E::SameP);
    }
    parse(n)
}
fn parse(_: u32) -> Result<u32, E> {
    Ok(5)
}",
        test: "assert_eq!(check(30), Err(E::SameP));",
    },
];

fn run(program: &str, arguments: &[&str], directory: &Path) -> Result<Output, String> {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| format!("{program} {arguments:?}: {error}"))?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(format!(
            "{program} {arguments:?} exited {:?}:\n{}\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn git(directory: &Path, arguments: &[&str]) -> Result<(), String> {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    let arguments = [&identity[..], arguments].concat();
    run("git", &arguments, directory).map(|_| ())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{parent:?}: {error}"))?;
    }
    std::fs::write(path, text).map_err(|error| format!("{path:?}: {error}"))
}

fn fresh_crate(name: &str) -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("error-guard-pin-{name}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| format!("{root:?}: {error}"))?;
    }
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"shipco\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write(&root.join(".gitignore"), "target\nCargo.lock\n")?;
    Ok(root)
}

/// The grip of each row's `n >= 30` seam, by row name.
fn grips(name: &str, rows: &[Row]) -> Result<Vec<(String, String)>, String> {
    let root = fresh_crate(name)?;
    let mut library = String::new();
    for row in rows {
        library.push_str(&format!("pub mod {};\n", row.name));
        write(&root.join(format!("src/{}.rs", row.name)), row.owner)?;
        write(
            &root.join(format!("tests/{}.rs", row.name)),
            &format!(
                "use shipco::{0}::*;\n\n#[test]\nfn {0}_boundary() {{\n    {1}\n}}\n",
                row.name, row.test
            ),
        )?;
    }
    write(&root.join("src/lib.rs"), &library)?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-qm", "crate"])?;
    let output = run(
        env!("CARGO_BIN_EXE_ripr"),
        &[
            "check",
            "--root",
            ".",
            "--mode",
            "ready",
            "--format",
            "repo-exposure-json",
        ],
        &root,
    )?;
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("repo exposure is not JSON: {error}"))?;
    let seams = report
        .get("seams")
        .and_then(Value::as_array)
        .ok_or("repo exposure has no seams")?;
    let mut grips = Vec::new();
    for row in rows {
        let file = format!("src/{}.rs", row.name);
        let boundary = seams
            .iter()
            .filter(|seam| {
                seam.get("file").and_then(Value::as_str) == Some(file.as_str())
                    && seam.get("kind").and_then(Value::as_str) == Some("predicate_boundary")
                    && seam.get("expression").and_then(Value::as_str) == Some("n >= 30")
            })
            .collect::<Vec<_>>();
        let [seam] = boundary.as_slice() else {
            return Err(format!("{}: {} `n >= 30` seams", row.name, boundary.len()));
        };
        let grip = seam
            .get("grip_class")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{}: seam has no grip", row.name))?;
        grips.push((row.name.to_string(), grip.to_string()));
    }
    std::fs::remove_dir_all(&root).map_err(|error| format!("{root:?}: {error}"))?;
    Ok(grips)
}

fn expect_every(rows: &[Row], grips: &[(String, String)], wanted: &str) {
    let expected = rows
        .iter()
        .map(|row| (row.name.to_string(), wanted.to_string()))
        .collect::<Vec<_>>();
    assert_eq!(grips, expected.as_slice());
}

#[test]
fn exact_error_at_the_boundary_grips_the_guard_that_returns_it() -> Result<(), String> {
    expect_every(CLOSED, &grips("closed", CLOSED)?, "strongly_gripped");
    Ok(())
}

#[test]
fn error_the_unchanged_path_can_also_return_does_not_grip_the_guard() -> Result<(), String> {
    expect_every(REFUSED, &grips("refused", REFUSED)?, "weakly_gripped");
    Ok(())
}

/// The whole loop a user runs: change the comparison, ask for the repair, add
/// the test it asks for, continue.
#[test]
fn repair_attempt_closes_after_the_exact_error_test() -> Result<(), String> {
    let root = fresh_crate("loop")?;
    let owner = "#[derive(Debug, PartialEq)]
pub enum QuoteError {
    TooHeavy { grams: u32 },
}

pub fn quote(grams: u32) -> Result<u32, QuoteError> {
    if grams > 30_000 {
        return Err(QuoteError::TooHeavy { grams });
    }
    Ok(5)
}
";
    let tests = "use shipco::{quote, QuoteError};

#[test]
fn light_parcel_is_quoted() {
    assert_eq!(quote(10), Ok(5));
}

#[test]
fn heavy_parcel_is_refused() {
    assert_eq!(quote(50_000), Err(QuoteError::TooHeavy { grams: 50_000 }));
}
";
    write(&root.join("src/lib.rs"), owner)?;
    write(&root.join("tests/quote.rs"), tests)?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-qm", "before"])?;
    git(&root, &["checkout", "-q", "-b", "feature"])?;
    write(
        &root.join("src/lib.rs"),
        &owner.replace("grams > 30_000", "grams >= 30_000"),
    )?;
    git(&root, &["commit", "-qam", "refuse the exact limit"])?;

    let ripr = env!("CARGO_BIN_EXE_ripr");
    run(ripr, &["repair"], &root)?;
    write(
        &root.join("tests/quote.rs"),
        &format!(
            "{tests}
#[test]
fn quote_boundary_test() {{
    assert_eq!(quote(30_000), Err(QuoteError::TooHeavy {{ grams: 30_000 }}));
}}
"
        ),
    )?;
    let after = run(ripr, &["continue"], &root)?;
    let report = String::from_utf8_lossy(&after.stdout).into_owned();
    assert!(report.contains("weak -> exposed"), "{report}");
    std::fs::remove_dir_all(&root).map_err(|error| format!("{root:?}: {error}"))
}
