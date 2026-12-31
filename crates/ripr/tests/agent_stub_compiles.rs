//! #5355 / #5453: `ripr agent stub --write` must leave the user's crate compiling.
//! #6712: scratch crates under `temp_dir()` must create that redirected root first.
//! Each ready inline stub is written into a fresh copy of one fixture crate,
//! the file is compiled with rustc as a test crate, and the stub's test must
//! run and stop at its own `ripr:` `todo!()`. Integration-file stubs take a
//! cargo-built fixture with an established `tests/` layout, then
//! `cargo test --test <stem>` from the stub's own `run_command`. Cases the
//! producer cannot make compile must be refused with a named reason instead.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[path = "common/fixture_temp.rs"]
mod fixture_temp;

use fixture_temp::fixture_temp_dir;

const FIXTURE: &str = r#"pub const LIMIT: u32 = 10;

pub fn price(amount: u32, threshold: u32) -> u32 {
    if amount >= threshold { amount - 10 } else { amount }
}

mod sealed {
    pub trait Sealed { type Buffer; }
    impl Sealed for u128 { type Buffer = u32; }
}

trait Number: sealed::Sealed {
    type Output;
    const N: usize = 3;
    fn inherited(self, buf: &mut Self::Buffer) -> u32;
    fn declared(self, buf: &mut Self::Output) -> u32;
    // A trait signature cannot use `Self::N` as a length; the impl can.
    fn defaulted(self, buf: [u8; 3]) -> u32;
    const BITS: u32 = 3;
    fn shadowed(self, buf: [u8; 128]) -> u32;
}

impl Number for u128 {
    type Output = u32;
    fn inherited(self, buf: &mut Self::Buffer) -> u32 {
        if self != 71 { *buf + 4 } else { *buf }
    }
    fn declared(self, buf: &mut Self::Output) -> u32 {
        if self != 72 { *buf + 4 } else { *buf }
    }
    // `N` is the trait's own default, not restated here.
    fn defaulted(self, buf: [u8; Self::N]) -> u32 {
        if self != 73 { u32::from(buf[0]) + 4 } else { u32::from(buf[0]) }
    }
    // `Self::BITS` here is the inherent `u128::BITS` (128), not the trait's 3.
    fn shadowed(self, buf: [u8; Self::BITS as usize]) -> u32 {
        if self != 74 { u32::from(buf[0]) + 4 } else { u32::from(buf[0]) }
    }
}

pub struct Opaque(u32);

pub fn wrap(n: u32) -> Opaque {
    if n > LIMIT { Opaque(n) } else { Opaque(0) }
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    Empty,
    TooLong(usize),
}

impl ParseError {
    pub fn from_code(code: u8) -> Result<u8, Self> {
        if code == 0 {
            return Err(Self::Empty);
        }
        Ok(code)
    }
}

pub struct Parser {
    pub max: usize,
}

impl Parser {
    pub fn parse(&self, input: &str) -> Result<usize, ParseError> {
        if input.len() > self.max {
            return Err(ParseError::TooLong(input.len()));
        }
        Ok(input.len())
    }

    pub fn clamp(&self, subject: usize) -> usize {
        if subject > self.max { self.max } else { subject }
    }

    pub fn boxed(self: Box<Self>, n: usize) -> usize {
        if n > 7 { n } else { self.max }
    }
}

impl std::fmt::Display for Parser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.max > 3 { write!(f, "big") } else { write!(f, "small") }
    }
}

pub fn write_size(n: usize, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    if n > 16 { write!(f, "big") } else { write!(f, "small") }
}

pub type Res<T> = std::result::Result<T, AppError>;

#[derive(Debug)]
pub enum AppError {
    Bad,
}

pub fn checked(n: u8) -> Res<u8> {
    if n > 5 { Err(AppError::Bad) } else { Ok(n) }
}

pub fn read_len(n: u8) -> std::io::Result<u8> {
    if n > 4 { Ok(n) } else { Err(std::io::Error::other("short")) }
}

pub struct Duration(pub u64);

pub fn wait(n: u64) -> Duration {
    if n > 9 { Duration(n) } else { Duration(0) }
}

use std::sync::Mutex as Vec;

pub fn lock(n: u8) -> Vec<u8> {
    if n > 6 { Vec::new(n) } else { Vec::new(0) }
}

pub trait Sink {
    fn put(&mut self, n: usize);
}

pub fn drain(sink: &mut dyn Sink, n: usize) -> usize {
    if n > 12 { n } else { sink.put(0); 0 }
}

pub fn fill(buf: &mut [u8], n: usize) -> usize {
    if n > 13 { n } else { buf.len() }
}

pub fn rename(name: &mut str, n: usize) -> usize {
    if n > 14 { n } else { name.len() }
}

pub fn tag(name: impl Into<String>, path: impl AsRef<str>, n: u8) -> usize {
    let name: String = name.into();
    if n > 15 { name.len() } else { path.as_ref().len() }
}

pub mod shapes {
    pub struct S {
        pub v: u8,
    }

    impl self::S {
        pub fn get(&self, n: u8) -> u8 {
            if n > 2 { n } else { self.v }
        }

        pub fn merge(&self, other: Self, n: u8) -> u8 {
            if n > 1 { other.v } else { self.v }
        }
    }

    #[derive(Debug, PartialEq)]
    pub enum E {
        Bad,
    }

    impl self::E {
        pub fn check(n: u8) -> Result<u8, Self> {
            if n == 8 {
                return Err(Self::Bad);
            }
            Ok(n)
        }
    }

    #[cfg(test)]
    mod tests {}
}

pub mod inner {
    pub struct Cfg {
        pub on: bool,
    }

    pub fn flag(cfg: &self::Cfg, n: i32) -> bool {
        if n < 0 { cfg.on } else { !cfg.on }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn smoke() {}
    }
}
"#;

/// #5471: owner shapes from real crates (bytesize, humantime, semver) that
/// were refused with reasons that did not name the blocker.
const FIXTURE_5471: &str = r#"use std::str::FromStr;

pub fn early(x: u32) -> u32 {
    if x > 40 { 1 } else { 0 }
}

#[cfg(all(test, feature = "slow"))]
mod slow_tests {
    #[test]
    fn smoke() {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn smoke() {}
}

pub struct Parser<'a> {
    pub src: &'a str,
}

impl<'a> Parser<'a> {
    pub fn parse_unit(&mut self, start: usize, end: usize) -> Result<u64, String> {
        if end > start { Ok(1) } else { Err(String::from(self.src)) }
    }
}

#[derive(Debug, PartialEq)]
pub enum Unit {
    Second,
    Minute,
}

#[derive(Debug, PartialEq)]
pub enum UnitError {
    Unknown,
}

impl FromStr for Unit {
    type Err = UnitError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "s" => Ok(Unit::Second),
            "m" => Ok(Unit::Minute),
            _ => Err(UnitError::Unknown),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub fn next_minor(&self) -> Version {
        Version {
            major: self.major,
            minor: self.minor + 1,
            patch: 0,
        }
    }
}

pub struct Wrap<T>(pub T);

impl<T: Copy> Wrap<T> {
    pub fn pick(&self, n: u8) -> u8 {
        if n > 3 { n } else { 0 }
    }
}

pub struct Local;

const _: () = {
    impl Local {
        pub fn hidden(&self, n: u8) -> u8 {
            if n > 11 { n } else { 0 }
        }
    }
};

#[cfg(test)]
mod more_tests {
    #[test]
    fn smoke() {}
}
"#;

/// #8361: receivers built from a constructor instead of a `todo!()`.
const FIXTURE_RECEIVER: &str = r#"pub struct Bucket {
    tokens: u32,
}

impl Bucket {
    pub fn new(capacity: u32) -> Self {
        Bucket { tokens: capacity }
    }

    pub fn allow(&mut self, n: u32) -> bool {
        if self.tokens > n { self.tokens -= n; true } else { false }
    }
}

pub struct Ledger {
    entries: Vec<i64>,
}

impl Ledger {
    pub fn empty() -> Ledger {
        Ledger { entries: Vec::new() }
    }
}

impl Ledger {
    pub fn total(&self, cap: i64) -> i64 {
        let sum: i64 = self.entries.iter().sum();
        if sum > cap { cap } else { sum }
    }
}

#[derive(Default)]
pub struct Counter {
    pub hits: u8,
}

impl Counter {
    // An inherent `default` taking an argument must not capture the
    // derived `Default` call (#14825 review).
    pub fn default(hits: u8) -> Self {
        Counter { hits }
    }

    pub fn over(&self, n: u8) -> u8 {
        if n > 21 { self.hits } else { 0 }
    }
}

pub fn tier(qty: u32) -> (u32, &'static str) {
    if qty > 30 { (20, "bulk") } else { (0, "retail") }
}

pub const MIN_NAME: usize = 3;

pub fn name_ok(s: &str) -> bool {
    let n = s.chars().count();
    n > MIN_NAME
}

pub fn longer<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.len() > b.len() { a } else { b }
}

pub fn fee(amount: i64, rate: u32) -> i64 {
    if rate > 500 { amount } else { 0 }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Idle,
    Running,
    Failed,
}

#[derive(Debug, Clone, Copy)]
pub enum Event {
    Start,
    Fail,
}

pub struct Machine {
    state: State,
}

impl Machine {
    pub fn new() -> Self {
        Machine { state: State::Idle }
    }

    pub fn step(&mut self, ev: Event) -> State {
        self.state = match (self.state, ev) {
            (State::Idle, Event::Start) => State::Running,
            (State::Running, Event::Fail) => State::Failed,
            (state, _) => state,
        };
        self.state
    }
}

pub fn zero_long(out: &mut [u8], n: usize) {
    if n > 66 { out[0] = 0; }
}

pub fn shout(text: &mut str, n: usize) {
    if n > 77 { text.make_ascii_uppercase(); }
}

#[derive(Debug, PartialEq)]
pub enum PairError {
    Both(String, String),
    At { left: usize, right: usize },
}

pub fn pair(a: &str, b: &str) -> Result<usize, PairError> {
    if a.len() > 88 {
        return Err(PairError::At { left: b.len(), right: 0 });
    }
    if a != b {
        return Err(PairError::Both(b.into(), a.into()));
    }
    Ok(a.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic]
    fn panics_first() {
        let _b = Bucket::new(7);
        panic!("before");
    }

    #[test]
    fn caught() {
        // A call inside a closure is not copied (#14825 review).
        let built = std::panic::catch_unwind(|| Bucket::new(0));
        assert!(built.is_ok());
    }

    #[test]
    fn drains() {
        let mut b = Bucket::new(5);
        assert!(b.allow(2));
    }

    #[test]
    fn charges() {
        assert_eq!(fee(-3, 900), -3);
    }
}
"#;

enum Expect {
    /// The stub is written, compiles, and its test stops at a `ripr:` todo.
    StopsAtRiprTodo,
    /// As `StopsAtRiprTodo`, and the stub text holds this receiver line, so
    /// the run proves the constructor call compiled and ran before the todo.
    BuildsReceiver(&'static str),
    /// As `StopsAtRiprTodo`, and the stub text holds this input value, so the
    /// run proves the arm's pattern compiled as an argument (#8361).
    WritesInput(&'static str),
    /// No stub; the refusal names this kind.
    Refused(&'static str),
}

/// The written stub test function must sit inside the named inline `mod`.
fn stub_lands_in(written: &str, module: &str, test_name: &str, needle: &str) -> Result<(), String> {
    let module_start = written
        .find(&format!("mod {module} {{"))
        .ok_or_else(|| format!("{needle}: `mod {module}` is kept"))?;
    let stub = written
        .find(&format!("fn {test_name}("))
        .ok_or_else(|| format!("{needle}: the stub is written"))?;
    let open = module_start + format!("mod {module} ").len();
    let mut depth = 0usize;
    let close = written[open..]
        .char_indices()
        .find_map(|(offset, ch)| {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(open + offset);
                    }
                }
                _ => {}
            }
            None
        })
        .ok_or_else(|| format!("{needle}: `mod {module}` closes"))?;
    assert!(
        open < stub && stub < close,
        "{needle}: the stub goes in `{module}`:\n{written}"
    );
    Ok(())
}

#[test]
fn written_stubs_compile_and_stop_at_their_own_todo() -> Result<(), String> {
    let cases = [
        ("amount >= threshold", Expect::StopsAtRiprTodo),
        // Return type with no visible PartialEq: the assertion is the fill-in.
        ("n > LIMIT", Expect::StopsAtRiprTodo),
        // `Self::Empty` inside `impl ParseError` is respelled from the test.
        ("code == 0", Expect::StopsAtRiprTodo),
        ("return Err(ParseError::TooLong", Expect::StopsAtRiprTodo),
        // A parameter named `subject` must not shadow the receiver.
        ("subject > self.max", Expect::StopsAtRiprTodo),
        // `self::Cfg` is respelled for the child test module.
        ("n < 0", Expect::StopsAtRiprTodo),
        // Result aliases, qualified paths and shadowed std names are not
        // assumed comparable: the assertion is the fill-in.
        ("n > 5 { Err", Expect::StopsAtRiprTodo),
        ("n > 4 { Ok", Expect::StopsAtRiprTodo),
        ("n > 9", Expect::StopsAtRiprTodo),
        // `impl self::S` is respelled for the child test module.
        ("n > 2 { n }", Expect::StopsAtRiprTodo),
        // `Self` in a parameter or error pattern is respelled once, not twice.
        ("n > 1 { other.v }", Expect::StopsAtRiprTodo),
        ("n == 8", Expect::StopsAtRiprTodo),
        // A type imported under a std name is not assumed comparable.
        ("n > 6", Expect::StopsAtRiprTodo),
        ("n > 7", Expect::Refused("owner_unsupported")),
        // Unsized `&mut` targets get an owned stand-in the argument coerces
        // from: `Box<dyn Sink>`, `Vec<u8>`, `String`.
        ("n > 12", Expect::StopsAtRiprTodo),
        ("n > 13", Expect::StopsAtRiprTodo),
        ("n > 14", Expect::StopsAtRiprTodo),
        // `impl Into<String>` / `impl AsRef<str>` parameters are declared
        // with the concrete `String` / `&str` the argument accepts (#8361).
        ("n > 15", Expect::StopsAtRiprTodo),
        // A `Display::fmt` owner is observed by formatting the value
        // (`std::format!("{subject}")`): a test cannot build a `Formatter`.
        ("self.max > 3", Expect::StopsAtRiprTodo),
        // A free helper writing through a `&mut Formatter` is refused by
        // name: no test can fill in `let mut f: Formatter = todo!()` (#18827).
        ("n > 16", Expect::Refused("formatter_parameter")),
        ("self != 71", Expect::Refused("parameter_unsupported")),
        ("self != 72", Expect::StopsAtRiprTodo),
        ("self != 73", Expect::StopsAtRiprTodo),
        ("self != 74", Expect::Refused("parameter_unsupported")),
    ]
    .map(|(needle, expect)| (FIXTURE, needle, expect));
    let cases_5471 = [
        // Two plain inline test modules: the nearest one after the owner.
        // The nearer `cfg(all(test, feature = "slow"))` module is skipped;
        // a stub there would not run in this plain test build.
        ("x > 40", Expect::StopsAtRiprTodo, Some("tests")),
        // `impl<'a> Parser<'a>` with a `&mut self` method.
        ("end > start", Expect::StopsAtRiprTodo, Some("more_tests")),
        // `impl FromStr for Unit` returning `Result<Self, Self::Err>`.
        (
            "\"m\" =>",
            Expect::WritesInput("\"m\";"),
            Some("more_tests"),
        ),
        // A field of the struct literal the owner returns.
        (
            "minor: self.minor + 1",
            Expect::StopsAtRiprTodo,
            Some("more_tests"),
        ),
        ("n > 3 { n }", Expect::Refused("owner_generic_impl"), None),
        // An impl inside a `const _` block cannot be named from a test module.
        ("n > 11", Expect::Refused("owner_unsupported"), None),
    ]
    .map(|(needle, expect, module)| (FIXTURE_5471, needle, expect, module));
    let cases_receiver = [
        // The first literal-argument constructor call in the test module,
        // skipping a `should_panic` test (#8361).
        (
            "self.tokens > n",
            Expect::BuildsReceiver("let mut subject: Bucket = Bucket::new(5);"),
        ),
        // A no-argument constructor in a sibling inherent impl.
        (
            "sum > cap",
            Expect::BuildsReceiver("let subject: Ledger = Ledger::empty();"),
        ),
        // The written input decides the path to a constant: the expected
        // fill-in names both candidates and still stops the test (#8361).
        (
            "qty > 30",
            Expect::WritesInput(
                r#"the changed code returns (0, \"retail\"); with `>=` it returns (20, \"bulk\")"#,
            ),
        ),
        // A boundary on a `&str` length writes a string of that length,
        // through a local bound from `.chars().count()` or between two
        // parameters (#8361).
        (
            "n > MIN_NAME",
            Expect::WritesInput("let s: &str = \"xxx\";"),
        ),
        ("a.len() > b.len()", Expect::WritesInput("= \"cd\";")),
        // The boundary's other input comes from an existing test's call.
        ("rate > 500", Expect::WritesInput("let amount: i64 = -3;")),
        // A match arm's own pattern names the event that reaches it.
        (
            "(State::Running, Event::Fail) =>",
            Expect::WritesInput("Event::Fail;"),
        ),
        // The expected value of a `&mut [T]` or `&mut str` input is owned:
        // a bare `let expected: [u8]` does not compile (#20570).
        (
            "n > 66",
            Expect::WritesInput("let expected_out: std::vec::Vec<u8> = "),
        ),
        (
            "n > 77",
            Expect::WritesInput("let expected_text: std::string::String = "),
        ),
        // A changed payload is asserted value by value; a variant check alone
        // passes on the old and the new code (#20742).
        (
            "return Err(PairError::Both(b.into(), a.into()))",
            Expect::WritesInput("assert_eq!(actual, Err(PairError::Both(todo!("),
        ),
        (
            "return Err(PairError::At {",
            Expect::WritesInput("assert_eq!(actual, Err(PairError::At { left: todo!("),
        ),
        // `#[derive(Default)]` beside an inherent `default(hits)`.
        (
            "n > 21",
            Expect::BuildsReceiver(
                "let subject: Counter = <Counter as ::core::default::Default>::default();",
            ),
        ),
    ]
    .map(|(needle, expect)| (FIXTURE_RECEIVER, needle, expect, Some("tests")));
    for (fixture, needle, expect, module) in cases
        .into_iter()
        .map(|(fixture, needle, expect)| (fixture, needle, expect, None))
        .chain(cases_5471)
        .chain(cases_receiver)
    {
        let line = fixture
            .lines()
            .position(|text| text.contains(needle))
            .map(|index| index + 1)
            .ok_or_else(|| format!("fixture has `{needle}`"))?;
        let scratch = Scratch::new()?;
        let root = scratch.directory.clone();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"stub_oracle\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), fixture).map_err(|error| error.to_string())?;

        let mut stub = ripr_stub_write(&root, &format!("src/lib.rs:{line}"));
        // The line also holds a return-value seam, which `--at` prefers.
        if needle.starts_with("return Err(PairError::") {
            stub.args(["--kind", "error_path"]);
        }
        let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        match expect {
            Expect::Refused(kind) => {
                assert_eq!(output.status.code(), Some(3), "{needle}: {stdout}{stderr}");
                let (envelope, _) = split_refusal_envelope(&stdout, &stderr)?;
                assert_eq!(envelope["schema_version"], "0.4");
                assert_eq!(envelope["state"], "refused");
                assert!(
                    stdout.contains(&format!("\"kind\": \"{kind}\"")),
                    "{needle}: {stdout}"
                );
                assert_eq!(
                    std::fs::read_to_string(root.join("src/lib.rs"))
                        .map_err(|error| error.to_string())?,
                    fixture,
                    "{needle}: a refusal must not touch the file"
                );
            }
            Expect::StopsAtRiprTodo | Expect::BuildsReceiver(_) | Expect::WritesInput(_) => {
                assert!(output.status.success(), "{needle}: {stdout}{stderr}");
                let ready: serde_json::Value =
                    serde_json::from_str(&stdout).map_err(|error| error.to_string())?;
                assert_eq!(ready["schema_version"], "0.4");
                let document: serde_json::Value = serde_json::from_str(&stdout)
                    .map_err(|error| format!("{needle}: stub JSON: {error}: {stdout}"))?;
                assert_eq!(document["written"], true, "{needle}");
                let test_name = document["test_name"]
                    .as_str()
                    .ok_or_else(|| format!("{needle}: test_name"))?
                    .to_string();
                if let Expect::BuildsReceiver(line) = expect {
                    let text = document["text"].as_str().unwrap_or_default();
                    assert!(text.contains(line), "{needle}: receiver `{line}`:\n{text}");
                    assert!(
                        !text.contains("that `"),
                        "{needle}: no receiver todo remains:\n{text}"
                    );
                }
                if let Expect::WritesInput(value) = expect {
                    let text = document["text"].as_str().unwrap_or_default();
                    assert!(text.contains(value), "{needle}: input `{value}`:\n{text}");
                }
                if fixture == FIXTURE_5471 {
                    // Two inline test modules: one is picked, not refused.
                    assert_eq!(
                        document["placement"]["kind"], "existing_inline_module",
                        "{needle}"
                    );
                    if let Some(module) = module {
                        let written = std::fs::read_to_string(root.join("src/lib.rs"))
                            .map_err(|error| error.to_string())?;
                        stub_lands_in(&written, module, &test_name, needle)?;
                    }
                }
                let binary = root.join(format!("stub_oracle{}", std::env::consts::EXE_SUFFIX));
                let rustc = rustc_test_build("stub_oracle", &root.join("src/lib.rs"), &binary);
                let build = run_bounded(rustc, &root, "rustc", Duration::from_mins(2))?;
                assert!(
                    build.status.success(),
                    "{needle}: the written stub must compile:\n{}\n{}",
                    String::from_utf8_lossy(&build.stderr),
                    std::fs::read_to_string(root.join("src/lib.rs")).unwrap_or_default()
                );
                let mut test = built_test(&binary);
                test.arg(&test_name);
                let run = run_bounded(test, &root, "test", Duration::from_secs(30))?;
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&run.stdout),
                    String::from_utf8_lossy(&run.stderr)
                );
                assert!(
                    !run.status.success(),
                    "{needle}: the stub must fail: {text}"
                );
                assert!(text.contains("1 failed"), "{needle}: one test ran: {text}");
                assert!(
                    text.contains("not yet implemented: ripr:"),
                    "{needle}: the stub must stop at its own todo: {text}"
                );
            }
        }
        scratch.cleanup()?;
    }
    Ok(())
}

/// #5616: a feature gate on the parent's out-of-line `mod` declaration must
/// refuse before writing a stub that `cargo test` would compile out.
#[test]
fn out_of_line_parent_mod_cfg_refuses_stub() -> Result<(), String> {
    const LIB: &str = "#[cfg(feature = \"extra\")]\nmod extra;\n";
    const EXTRA: &str = "pub fn f(n: u8) -> u8 {\n    if n > 5 { 1 } else { 0 }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"parent_gate5616\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\nextra = []\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/extra.rs"), EXTRA).map_err(|error| error.to_string())?;
    let line = EXTRA
        .lines()
        .position(|line| line.contains("n > 5"))
        .map(|index| index + 1)
        .ok_or("fixture has `n > 5`")?;
    let output = run_bounded(
        ripr_stub_write(&root, &format!("src/extra.rs:{line}")),
        &root,
        "stub",
        Duration::from_mins(2),
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(
        output.status.code(),
        Some(3),
        "parent mod cfg must refuse: {stdout}{stderr}"
    );
    let (envelope, _) = split_refusal_envelope(&stdout, &stderr)?;
    assert_eq!(envelope["state"], "refused");
    assert!(
        stdout.contains("\"kind\": \"owner_unsupported\""),
        "{stdout}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("src/extra.rs")).map_err(|error| error.to_string())?,
        EXTRA,
        "refusal must not write into the owner file"
    );
    scratch.cleanup()?;
    Ok(())
}

/// The `ripr` binary under test.
/// `rustc --test` of one file as crate `name` into `binary`.
fn rustc_test_build(name: &str, file: &Path, binary: &Path) -> Command {
    let mut rustc = Command::new("rustc");
    rustc
        .args(["--edition=2024", "--test", "--crate-name", name])
        .arg(file)
        .arg("-o")
        .arg(binary);
    rustc
}

/// The test binary [`rustc_test_build`] wrote.
fn built_test(binary: &Path) -> Command {
    Command::new(binary)
}

fn ripr_command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
}

/// #5471: `ripr check` prints `Write a test for it:` only when the command
/// it prints produces a stub. `src/lib.rs` holds seams that sort before the
/// other files; `src/gated.rs` puts its owner behind a feature cfg a plain
/// `cargo test` build may not enable, so its stub is refused; `src/zz.rs` is
/// stubbable; `src/pair.rs` has two predicate seams on one line, which
/// `--at` and `--kind` cannot tell apart; `src/parse.rs` changes a `?` whose
/// function holds a stubbable predicate but no stubbable error variant.
const ROUTE_LIB: &str = "pub mod gated;\npub mod pair;\npub mod parse;\npub mod zz;\n\npub fn price(amount: u32, threshold: u32) -> u32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n\npub fn small(n: u32) -> bool {\n    n < 3\n}\n";
const ROUTE_GATED: &str = "#[cfg(feature = \"extra\")] pub fn clamp(n: u32, max: u32) -> u32 {\n    if n > max { max } else { n }\n}\n";
const ROUTE_PAIR: &str = "pub fn both(a: u32, b: u32) -> u32 {\n    if a > 10 && b > 20 { 1 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn a_boundary() {\n        assert_eq!(both(9, 30), 0);\n        assert_eq!(both(10, 30), 0);\n        assert_eq!(both(11, 30), 1);\n    }\n}\n";
const ROUTE_PARSE: &str = "pub fn read(s: &str) -> Result<u32, std::num::ParseIntError> {\n    let n: u32 = s.parse()?;\n    if n > 5 { Ok(n) } else { Ok(0) }\n}\n";
const ROUTE_ZZ: &str =
    "pub fn fee(n: u32, cap: u32) -> u32 {\n    if n >= cap { 0 } else { n }\n}\n";

fn route_crate(scratch: &Scratch) -> Result<(), String> {
    let root = &scratch.directory;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_route\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    for (file, text) in [
        ("src/lib.rs", ROUTE_LIB),
        ("src/gated.rs", ROUTE_GATED),
        ("src/pair.rs", ROUTE_PAIR),
        ("src/parse.rs", ROUTE_PARSE),
        ("src/zz.rs", ROUTE_ZZ),
    ] {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// A one-line diff that changes `old` into line 2 of `file`.
fn one_line_diff(scratch: &Scratch, file: &str, old: &str, new: &str) -> Result<PathBuf, String> {
    let path = scratch
        .directory
        .join(format!("{}.diff", file.replace(['/', '.'], "_")));
    std::fs::write(
        &path,
        format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -2 +2 @@\n-{old}\n+{new}\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    Ok(path)
}

fn check_human(root: &Path, diff: &Path) -> Result<String, String> {
    let mut check = ripr_command();
    check
        .args(["check", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(diff);
    let output = run_bounded(check, root, "check", Duration::from_mins(2))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        return Err(format!(
            "check failed: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(stdout)
}

/// The command `check` printed under `Write a test for it:`, as arguments
/// after `ripr`. One line naming the stub's inputs may precede it (#20283).
fn printed_stub_args(stdout: &str) -> Option<Vec<String>> {
    let mut lines = stdout.lines();
    lines.find(|line| STUB_HEADINGS.contains(line))?;
    let mut command = lines.next()?;
    if command.starts_with("  Inputs from the changed code: ") {
        command = lines.next()?;
    }
    let mut words = command.split_whitespace();
    (words.next() == Some("ripr")).then(|| words.map(str::to_string).collect())
}

#[test]
fn check_prints_the_stub_route_only_when_the_printed_command_yields_a_stub() -> Result<(), String> {
    let scratch = Scratch::new()?;
    route_crate(&scratch)?;
    let root = scratch.directory.clone();

    // A refused location prints the refusal, never the route.
    let gated = one_line_diff(
        &scratch,
        "src/gated.rs",
        "    if n >= max { max } else { n }",
        "    if n > max { max } else { n }",
    )?;
    let stdout = check_human(&root, &gated)?;
    assert!(
        stdout.contains("src/gated.rs:2"),
        "the selected finding is the gated.rs change: {stdout}"
    );
    assert!(
        !offers_stub(&stdout),
        "a refused stub must not be offered: {stdout}"
    );
    assert!(
        stdout.contains("No test stub here: the owner is a trait default method or nested function, sits in an impl local to a block or whose self type is not a plain path, sits behind a cfg a plain `cargo test` build may not enable, or takes a typed `self` receiver\n"),
        "the refusal reason is printed instead: {stdout}"
    );

    // Two seams of the finding's kind on its line: the route could stub the
    // `a > 10` boundary the tests already pin, so no route is printed.
    let pair = one_line_diff(
        &scratch,
        "src/pair.rs",
        "    if a > 10 && b >= 20 { 1 } else { 0 }",
        "    if a > 10 && b > 20 { 1 } else { 0 }",
    )?;
    let stdout = check_human(&root, &pair)?;
    assert!(
        stdout.contains("src/pair.rs:2"),
        "the selected finding is the pair.rs change: {stdout}"
    );
    assert!(
        !offers_stub(&stdout),
        "an ambiguous location must not be offered: {stdout}"
    );

    // An error_path finding never answers with the `n > 5` predicate stub on
    // the next line: a seam of another kind does not speak for it.
    let parse = one_line_diff(
        &scratch,
        "src/parse.rs",
        "    let n: u32 = s.parse().unwrap_or(0);",
        "    let n: u32 = s.parse()?;",
    )?;
    let stdout = check_human(&root, &parse)?;
    assert!(
        stdout.contains("src/parse.rs:2"),
        "the selected finding is the parse.rs change: {stdout}"
    );
    assert!(
        !offers_stub(&stdout) && !stdout.contains("No test stub here"),
        "another kind's seam must not answer for the finding: {stdout}"
    );

    // A stale patch: its added line is not the disk's line 2, so the
    // resolver (which reads the disk) would answer for other text.
    let stale = one_line_diff(
        &scratch,
        "src/zz.rs",
        "    if n >= cap { 0 } else { n }",
        "    if n > cap { 0 } else { n }",
    )?;
    let stdout = check_human(&root, &stale)?;
    assert!(stdout.contains("src/zz.rs:2"), "{stdout}");
    assert!(
        !offers_stub(&stdout) && !stdout.contains("No test stub here"),
        "a patch that disagrees with the disk must not route: {stdout}"
    );

    // A stubbable location prints the route, and the printed command, run
    // as printed, yields a stub through the same resolver.
    let zz = one_line_diff(
        &scratch,
        "src/zz.rs",
        "    if n > cap { 0 } else { n }",
        "    if n >= cap { 0 } else { n }",
    )?;
    let stdout = check_human(&root, &zz)?;
    assert!(!stdout.contains("No test stub here"), "{stdout}");
    let args = printed_stub_args(&stdout)
        .ok_or_else(|| format!("a stubbable gap prints the route: {stdout}"))?;
    assert!(
        args.iter().any(|arg| arg == "src/zz.rs:2"),
        "the route names the finding location: {args:?}"
    );
    assert!(
        args.windows(2)
            .any(|pair| pair[0] == "--kind" && pair[1] == "predicate"),
        "the route carries the finding's probe family: {args:?}"
    );
    // The full inventory, capped to one seam, holds only a `src/lib.rs`
    // seam; the location-scoped resolver must not depend on it.
    let mut stub = ripr_command();
    stub.args(&args)
        .arg("--json")
        .env("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1");
    let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
    let stub_stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        output.status.success(),
        "the printed route must yield a stub: {stub_stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document: serde_json::Value = serde_json::from_str(&stub_stdout)
        .map_err(|error| format!("stub JSON: {error}: {stub_stdout}"))?;
    assert_eq!(document["owner"], "src/zz.rs::fee", "{stub_stdout}");
    assert_eq!(document["written"], false, "{stub_stdout}");
    scratch.cleanup()
}

/// #17996 (#6689 items 8 and 13): the stale-diff guard compares the finding's
/// expression with the resolved seam's text, not with the whole owner
/// function. `n > cap` is not inside `n > capacity` and `a > 10` is not inside
/// `b - a > 10`; both patches disagree with the disk and must not route. A
/// hunk header one line off, whose text equals a seam of the function, still
/// routes to that seam.
#[test]
fn stale_diff_guard_matches_the_seam_text_not_a_function_substring() -> Result<(), String> {
    const CAPACITY: &str =
        "pub fn fee(n: u32, capacity: u32) -> bool {\n    let _unused = 1;\n    n > capacity\n}\n";
    const CHAIN: &str =
        "pub fn chain(a: u32, b: u32) -> bool {\n    let _unused = 1;\n    b - a > 10\n}\n";
    const SHIFTED: &str = "pub fn shifted(a: u32) -> bool {\n    let _unused = 1;\n    a > 10\n}\n";
    // The same text five lines below the patch line does not vouch for it.
    const DISTANT: &str = "pub fn distant(a: u32) -> bool {\n    let _unused = 1;\n    let _x = 2;\n    let _y = 3;\n    let _z = 4;\n    let _w = 5;\n    a > 10\n}\n";
    // A disk line that only begins with the patch text: `a > 10` is not a
    // node of `a > 10 + b`, and `+ b` continues the expression.
    const PREFIX: &str =
        "pub fn prefix(a: u32, b: u32) -> bool {\n    let _unused = 1;\n    a > 10 + b\n}\n";
    // Whitespace inside a string literal is part of the value: the patch's
    // `label == "a b"` is not the disk's `label == "a  b"` one line below,
    // while the same literal one line below still routes (control below).
    const LITERAL: &str =
        "pub fn literal(label: &str) -> bool {\n    let _unused = 1;\n    label == \"a  b\"\n}\n";
    const LITERAL_SAME: &str = "pub fn literal_same(label: &str) -> bool {\n    let _unused = 1;\n    label == \"a b\"\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_guard\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub mod capacity;\npub mod chain;\npub mod distant;\npub mod literal;\npub mod literal_same;\npub mod prefix;\npub mod shifted;\n",
    )
    .map_err(|error| error.to_string())?;
    for (file, text) in [
        ("src/capacity.rs", CAPACITY),
        ("src/chain.rs", CHAIN),
        ("src/shifted.rs", SHIFTED),
        ("src/distant.rs", DISTANT),
        ("src/prefix.rs", PREFIX),
        ("src/literal.rs", LITERAL),
        ("src/literal_same.rs", LITERAL_SAME),
    ] {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())?;
    }
    for (file, old, new) in [
        ("src/capacity.rs", "    n >= cap", "    n > cap"),
        ("src/chain.rs", "    a >= 10", "    a > 10"),
        ("src/distant.rs", "    a >= 10", "    a > 10"),
        ("src/prefix.rs", "    a >= 10", "    a > 10"),
        (
            "src/literal.rs",
            "    label == \"a\"",
            "    label == \"a b\"",
        ),
    ] {
        let diff = one_line_diff(&scratch, file, old, new)?;
        let stdout = check_human(&root, &diff)?;
        assert!(
            stdout.contains(&format!("{file}:2")),
            "the finding is the patch's line 2: {stdout}"
        );
        assert!(
            !offers_stub(&stdout) && !stdout.contains("No test stub here"),
            "{new}: text that is only a substring of the disk's seam must not route: {stdout}"
        );
    }
    // Control: the patch's line 2 is one line off the disk's `a > 10` on line
    // 3, the same seam text, so the route names the seam the resolver picks.
    let diff = one_line_diff(&scratch, "src/shifted.rs", "    a >= 10", "    a > 10")?;
    let stdout = check_human(&root, &diff)?;
    let args = printed_stub_args(&stdout)
        .ok_or_else(|| format!("a one-line-off hunk header still routes: {stdout}"))?;
    assert!(
        args.iter().any(|arg| arg == "src/shifted.rs:3"),
        "the route names the seam's own line: {args:?}"
    );
    // Control for the literal case: the same literal bytes one line off route.
    let diff = one_line_diff(
        &scratch,
        "src/literal_same.rs",
        "    label == \"a\"",
        "    label == \"a b\"",
    )?;
    let stdout = check_human(&root, &diff)?;
    let args = printed_stub_args(&stdout)
        .ok_or_else(|| format!("an equal literal one line off still routes: {stdout}"))?;
    assert!(
        args.iter().any(|arg| arg == "src/literal_same.rs:3"),
        "the route names the literal seam's own line: {args:?}"
    );
    scratch.cleanup()
}

/// #8361: families beyond predicate/return_value/error_path/match_arm used to
/// print neither a route nor a reason. A field_construction finding whose
/// owner takes `impl Display` now prints the stub producer's refusal.
#[test]
fn check_prints_the_stub_refusal_for_a_field_construction_finding() -> Result<(), String> {
    const FIELD_LIB: &str = "pub struct Opts { pub jobs: usize }\nimpl Opts { pub fn new(name: impl std::fmt::Display) -> Self { let _n = name.to_string(); Self { jobs: 2 } } }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn builds() {\n        let _ = Opts::new(\"x\");\n    }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_field\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), FIELD_LIB).map_err(|error| error.to_string())?;
    let diff = one_line_diff(
        &scratch,
        "src/lib.rs",
        &FIELD_LIB
            .lines()
            .nth(1)
            .ok_or("fixture has a second line")?
            .replace("jobs: 2", "jobs: 1"),
        FIELD_LIB
            .lines()
            .nth(1)
            .ok_or("fixture has a second line")?,
    )?;
    let stdout = check_human(&root, &diff)?;
    assert!(stdout.contains("src/lib.rs:2"), "{stdout}");
    assert!(
        stdout.contains("No test stub here: a parameter or the return type uses `impl Trait`"),
        "a refused field_construction stub prints its reason: {stdout}"
    );
    assert!(!offers_stub(&stdout), "{stdout}");
    scratch.cleanup()
}

/// #8444 item 2: a `return_value` finding on a continuation line gets a direct
/// stub for that probe line. `check` prints `--at` on the finding line, and
/// the printed command runs with no nearest-gap substitution note.
#[test]
fn check_routes_a_continuation_line_finding_to_the_line_the_stub_targets() -> Result<(), String> {
    const LIB: &str = "pub fn whole(total: u64, unit: u64) -> Option<u64> {\n    Some(\n        total / (unit + 1),\n    )\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn runs() {\n        assert!(whole(4, 2).is_some());\n    }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_continuation\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    let diff = scratch.directory.join("continuation.diff");
    std::fs::write(
        &diff,
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3 +3 @@\n-        total / unit,\n+        total / (unit + 1),\n",
    )
    .map_err(|error| error.to_string())?;
    let stdout = check_human(&root, &diff)?;
    assert!(
        stdout.contains("src/lib.rs:3"),
        "the finding is on line 3: {stdout}"
    );
    let args = printed_stub_args(&stdout)
        .ok_or_else(|| format!("a stubbable gap prints the route: {stdout}"))?;
    assert!(
        args.iter().any(|arg| arg == "src/lib.rs:3"),
        "return_value routes to the finding line with a direct stub: {args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg == "src/lib.rs:2"),
        "return_value must not substitute the tail line: {args:?}"
    );
    let mut stub = ripr_command();
    stub.args(&args).arg("--json");
    let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
    let stub_stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "{stub_stdout}");
    let document: serde_json::Value = serde_json::from_str(&stub_stdout)
        .map_err(|error| format!("stub JSON: {error}: {stub_stdout}"))?;
    let substituted = document["warnings"]
        .as_array()
        .is_some_and(|warnings| warnings.iter().any(|w| w.to_string().contains("nearest")));
    assert!(
        !substituted,
        "the printed line needs no substitution: {stub_stdout}"
    );
    scratch.cleanup()
}

/// #20570 (rust-hex `decode_in_slice`): the changed `val(..)?` line holds no
/// stub target, and the nearest one in the function is an unchanged
/// `return Err(..)` that a test already pins. A stub for that line passes on
/// the old and the new code alike, so `check` names it and gives the by-hand
/// step instead of the command. With that test gone the neighbor is a real
/// gap and the route is printed as before.
#[test]
fn check_prints_no_route_to_a_neighbor_line_tests_already_check() -> Result<(), String> {
    const OWNER: &str = "#[derive(Debug, PartialEq)]\npub enum DecodeError {\n    Odd,\n    Bad(usize),\n}\n\nfn val(byte: u8, index: usize) -> Result<u8, DecodeError> {\n    if byte > 9 { Err(DecodeError::Bad(index)) } else { Ok(byte) }\n}\n\npub fn decode(data: &[u8]) -> Result<u8, DecodeError> {\n    if data.len() % 2 != 0 {\n        return Err(DecodeError::Odd);\n    }\n    let byte = val(data[0], 1)?;\n    Ok(byte)\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n";
    const PINS_NEIGHBOR: &str = "\n    #[test]\n    fn odd_length_is_refused() {\n        assert_eq!(decode(&[1]), Err(DecodeError::Odd));\n    }\n";
    const REACHES: &str = "\n    #[test]\n    fn even_length_decodes() {\n        assert_eq!(decode(&[1, 2]), Ok(1));\n    }\n}\n";
    for (neighbor_test, neighbor_checked) in [(PINS_NEIGHBOR, true), ("", false)] {
        let scratch = Scratch::new()?;
        let root = scratch.directory.clone();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"stub_neighbor\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("src/lib.rs"),
            format!("{OWNER}{neighbor_test}{REACHES}"),
        )
        .map_err(|error| error.to_string())?;
        let diff = scratch.directory.join("neighbor.diff");
        std::fs::write(
            &diff,
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -15 +15 @@\n-    let byte = val(data[0], 0)?;\n+    let byte = val(data[0], 1)?;\n",
        )
        .map_err(|error| error.to_string())?;
        let stdout = check_human(&root, &diff)?;
        assert!(
            stdout.contains("File: ./src/lib.rs:15"),
            "the finding is on line 15: {stdout}"
        );
        let args = printed_stub_args(&stdout);
        if neighbor_checked {
            assert_eq!(args, None, "no command for a checked neighbor: {stdout}");
            assert!(
                stdout.contains(
                    "No test stub here: the changed line has no spot a stub can target, and the nearest one in this function (src/lib.rs:13) is one existing tests already appear to check, so a stub there would not check your change\nWrite this test by hand: "
                ),
                "the refusal names the neighbor and the by-hand step follows: {stdout}"
            );
        } else {
            let args = args.ok_or_else(|| format!("an open neighbor keeps its route: {stdout}"))?;
            assert!(
                args.iter().any(|arg| arg == "src/lib.rs:13"),
                "the route names the neighbor gap: {args:?}"
            );
            assert!(!stdout.contains("already appear to check"), "{stdout}");
        }
        scratch.cleanup()?;
    }
    Ok(())
}

/// #8444: a continuation-line return_value finding gets a direct stub route on
/// its own line even when two return seams would make nearest-gap substitution
/// ambiguous.
#[test]
fn check_prints_no_route_when_the_nearest_gap_line_is_ambiguous() -> Result<(), String> {
    const LIB: &str = "pub fn pair(a: u64, b: u64) -> (Option<u64>, Option<u64>) {\n    (Some(a + 1), Some(\n        b + 2,\n    ))\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn runs() {\n        assert!(pair(1, 2).0.is_some());\n    }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_ambiguous\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    let diff = scratch.directory.join("ambiguous.diff");
    std::fs::write(
        &diff,
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3 +3 @@\n-        b + 1,\n+        b + 2,\n",
    )
    .map_err(|error| error.to_string())?;
    let stdout = check_human(&root, &diff)?;
    assert!(
        stdout.contains("src/lib.rs:3"),
        "the finding is on line 3: {stdout}"
    );
    let args = printed_stub_args(&stdout)
        .ok_or_else(|| format!("return_value on the finding line prints a stub route: {stdout}"))?;
    assert!(
        args.iter().any(|arg| arg == "src/lib.rs:3"),
        "the route targets the finding line, not a substituted gap: {args:?}"
    );
    assert!(
        !args.iter().any(|arg| arg == "src/lib.rs:2"),
        "return_value must not substitute the tail return line: {args:?}"
    );
    scratch.cleanup()
}

/// #14369: when several field seams share the finding's line, `check` prints
/// `ripr agent stub --seam-id ID` for the one that yields a stub. A seam id is
/// repo-wide, and the capped workspace inventory holds only a prefix of a
/// large repository, so the printed command must still yield its stub when
/// that prefix (here one seam, from `src/a.rs`) does not hold the seam.
#[test]
fn printed_seam_id_route_yields_its_stub_past_the_seam_cap() -> Result<(), String> {
    const LIB: &str = "pub mod a;\n#[derive(Debug, PartialEq)]\npub struct P {\n    pub x: u32,\n    pub y: u32,\n}\n\npub fn mk() -> P {\n    P { x: 1, y: 4 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn one_field() {\n        assert_eq!(mk().x, 1);\n    }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_seam_cap\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/a.rs"),
        "pub fn small(n: u32) -> bool {\n    n < 3\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let diff = scratch.directory.join("field.diff");
    std::fs::write(
        &diff,
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9 +9 @@\n-    P { x: 1, y: 3 }\n+    P { x: 1, y: 4 }\n",
    )
    .map_err(|error| error.to_string())?;
    let capped = |command: &mut Command| {
        command.env("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1");
    };

    let mut check = ripr_command();
    check
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(&diff);
    capped(&mut check);
    let output = run_bounded(check, &root, "check", Duration::from_mins(2))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        output.status.success(),
        "check: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let args = printed_stub_args(&stdout)
        .ok_or_else(|| format!("the weakly tested field prints a stub route: {stdout}"))?;
    let seam_id = args
        .windows(2)
        .find(|pair| pair[0] == "--seam-id")
        .map(|pair| pair[1].clone())
        .ok_or_else(|| format!("the route names one seam: {args:?}"))?;

    // Precondition: the capped workspace inventory does not hold the seam.
    let mut inventory = ripr_command();
    inventory
        .args(["check", "--format", "repo-exposure-json", "--root"])
        .arg(&root);
    capped(&mut inventory);
    let output = run_bounded(inventory, &root, "inventory", Duration::from_mins(2))?;
    let listed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        listed.contains("\"seams\"") && !listed.contains(&seam_id),
        "precondition: the one-seam cap leaves out {seam_id}: {listed}"
    );

    let mut stub = ripr_command();
    stub.args(&args).arg("--json");
    capped(&mut stub);
    let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
    let stub_stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        output.status.success(),
        "the printed route must yield a stub: {stub_stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document: serde_json::Value = serde_json::from_str(&stub_stdout)
        .map_err(|error| format!("stub JSON: {error}: {stub_stdout}"))?;
    assert_eq!(document["owner"], "src/lib.rs::mk", "{stub_stdout}");
    scratch.cleanup()
}

/// #14369 review: `ripr agent repair --phase before` still reads the capped
/// workspace inventory, so a seam-id or `--at` (#14377) stub for a seam past
/// the cap must not name a repair start that phase would refuse. Inside the cap the same seam
/// keeps its pointer, and the pointed-to start runs.
#[test]
fn seam_id_stub_names_a_repair_start_only_when_the_capped_before_phase_finds_it()
-> Result<(), String> {
    let scratch = Scratch::new()?;
    let streams = scratch.directory.clone();
    let root = streams.join("repo");
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    for (file, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"stub_repair_cap\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (".gitignore", "/target/\n"),
        ("src/lib.rs", "pub mod a;\npub mod zz;\n"),
        ("src/a.rs", "pub fn small(n: u32) -> bool {\n    n < 3\n}\n"),
        (
            "src/zz.rs",
            "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n",
        ),
        (
            "tests/zz_tests.rs",
            "use stub_repair_cap::zz::clamp_to;\n\n#[test]\nfn clamps_small_values() {\n    assert_eq!(clamp_to(5), 5);\n}\n",
        ),
    ] {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())?;
    }
    git(&streams, &root, &["init", "-q"])?;
    git(&streams, &root, &["add", "."])?;
    git(&streams, &root, &["commit", "-qm", "base"])?;
    let stub_json = |selector: &[&str], cap: Option<&str>| -> Result<serde_json::Value, String> {
        let mut stub = ripr_command();
        isolate_from_outer_repo(&mut stub)
            .env_remove("RIPR_REPO_EXPOSURE_SEAM_LIMIT")
            .args(["agent", "stub", "--root"])
            .arg(&root)
            .args(selector)
            .arg("--json");
        if let Some(cap) = cap {
            stub.env("RIPR_REPO_EXPOSURE_SEAM_LIMIT", cap);
        }
        let output = run_bounded(stub, &streams, "stub", Duration::from_mins(2))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        if !output.status.success() {
            return Err(format!(
                "stub {selector:?}: {stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        serde_json::from_str(&stdout).map_err(|error| format!("stub JSON: {error}: {stdout}"))
    };
    let at = stub_json(&["--at", "src/zz.rs:2"], None)?;
    let seam_id = at["seam_id"]
        .as_str()
        .ok_or_else(|| format!("the boundary seam stubs: {at}"))?
        .to_string();
    let repair = |cap: Option<&str>| -> Result<Output, String> {
        let mut start = ripr_command();
        isolate_from_outer_repo(&mut start)
            .env_remove("RIPR_REPO_EXPOSURE_SEAM_LIMIT")
            .args(["agent", "repair", "--root"])
            .arg(&root)
            .args(["--seam-id", &seam_id, "--phase", "before"]);
        if let Some(cap) = cap {
            start.env("RIPR_REPO_EXPOSURE_SEAM_LIMIT", cap);
        }
        run_bounded(start, &streams, "repair", Duration::from_mins(2))
    };

    // Past the cap: `src/a.rs` holds the one retained seam. The before phase
    // refuses this seam, so the stub must not point at it.
    let refused = repair(Some("1"))?;
    let refusal = String::from_utf8_lossy(&refused.stderr).to_string();
    assert!(
        !refused.status.success() && refusal.contains("truncated seam inventory"),
        "precondition: the capped before phase cannot find {seam_id}: {refusal}"
    );
    let capped = stub_json(&["--seam-id", &seam_id], Some("1"))?;
    assert!(
        capped["text"].as_str().is_some_and(|text| !text.is_empty()),
        "the stub itself stands past the cap: {capped}"
    );
    assert!(
        capped["next_repair"].is_null(),
        "no repair start the capped before phase would refuse: {capped}"
    );

    // #14377: the `--at FILE:LINE` form of the same seam past the cap
    // stands too, without a start the capped before phase would refuse.
    let capped_at = stub_json(&["--at", "src/zz.rs:2"], Some("1"))?;
    assert_eq!(capped_at["seam_id"], seam_id.as_str(), "{capped_at}");
    assert!(
        capped_at["text"]
            .as_str()
            .is_some_and(|text| !text.is_empty()),
        "the --at stub itself stands past the cap: {capped_at}"
    );
    assert!(
        capped_at["next_repair"].is_null(),
        "no --at repair start the capped before phase would refuse: {capped_at}"
    );
    // Control: uncapped, the `--at` stub keeps the same start.
    assert!(
        at["next_repair"]["start_command"]
            .as_str()
            .is_some_and(|start| start.ends_with(&format!("--seam-id {seam_id} --phase before"))),
        "an in-cap --at stub names its start: {at}"
    );

    // Inside the cap the pointer is printed and its start runs.
    let uncapped = stub_json(&["--seam-id", &seam_id], None)?;
    let start = uncapped["next_repair"]["start_command"]
        .as_str()
        .ok_or_else(|| format!("an in-cap repair-ready stub names its start: {uncapped}"))?;
    assert!(
        start.ends_with(&format!("--seam-id {seam_id} --phase before")),
        "{start}"
    );
    let started = repair(None)?;
    assert!(
        started.status.success(),
        "the pointed-to start runs: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    scratch.cleanup()
}

/// #20912: a repair starts from the committed test file, so once the stub is
/// in that file its start command is refused, and `agent stub` names none.
#[test]
fn a_stub_in_its_file_names_no_repair_start() -> Result<(), String> {
    const OWNER: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n";
    const INLINE: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn small() {\n        assert_eq!(clamp_to(5), 5);\n    }\n}\n";
    const INTEGRATION: &str = "use stub_in_file::clamp_to;\n\n#[test]\nfn small() {\n    assert_eq!(clamp_to(5), 5);\n}\n";
    for (lib, integration, target) in [
        (format!("{OWNER}{INLINE}"), None, "src/lib.rs"),
        (OWNER.to_string(), Some(INTEGRATION), "tests/lib.rs"),
    ] {
        let scratch = Scratch::new()?;
        let root = scratch.directory.clone();
        let streams = scratch.directory.clone();
        let write = |file: &str, text: &str| {
            let path = root.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(path, text).map_err(|error| error.to_string())
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"stub_in_file\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write("src/lib.rs", &lib)?;
        if let Some(text) = integration {
            write("tests/lib.rs", text)?;
        }
        git(&streams, &root, &["init", "-q"])?;
        git(&streams, &root, &["add", "Cargo.toml", "src/lib.rs"])?;
        if integration.is_some() {
            git(&streams, &root, &["add", "tests/lib.rs"])?;
        }
        git(&streams, &root, &["commit", "-qm", "base"])?;
        let run = |args: &[&str]| -> Result<Output, String> {
            let mut command = ripr_command();
            isolate_from_outer_repo(&mut command)
                .args(["agent", args[0], "--root"])
                .arg(&root)
                .args(&args[1..]);
            run_bounded(command, &streams, args[0], Duration::from_mins(2))
        };
        let stub = |extra: &[&str]| -> Result<String, String> {
            let args = [&["stub", "--at", "src/lib.rs:2"], extra].concat();
            let output = run(&args)?;
            assert!(output.status.success(), "{output:?}");
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        };

        // Control: before the write the start is named.
        let before = stub(&[])?;
        assert!(before.contains("Next repair: "), "{before}");
        assert!(!before.contains("first: the repair starts"), "{before}");

        // The start refuses uncommitted work in the code or in its test file,
        // so the command comes with the files to commit.
        for dirty in ["src/lib.rs", target] {
            let text =
                std::fs::read_to_string(root.join(dirty)).map_err(|error| error.to_string())?;
            write(dirty, &format!("{text}\n// edited\n"))?;
            let human = stub(&[])?;
            let commit = format!(
                "Commit `{dirty}` first: the repair starts only from committed files.\nNext repair: "
            );
            assert!(human.contains(&commit), "{human}");
            let json: serde_json::Value =
                serde_json::from_str(&stub(&["--json"])?).map_err(|error| error.to_string())?;
            let next = &json["next_repair"];
            assert_eq!(
                next["uncommitted_files"],
                serde_json::json!([dirty]),
                "{json}"
            );
            let seam = json["seam_id"].as_str().ok_or("a seam id")?;
            let start = run(&["repair", "--seam-id", seam, "--phase", "before"])?;
            let refusal = String::from_utf8_lossy(&start.stderr).into_owned();
            assert!(!start.status.success(), "{refusal}");
            assert!(refusal.contains(dirty), "{refusal}");
            git(&streams, &root, &["checkout", "-q", "--", dirty])?;
        }

        for (pass, extra) in [("written", &["--write"][..]), ("already present", &[][..])] {
            let human = stub(extra)?;
            assert!(!human.contains("Next repair"), "{pass}: {human}");
            // The command names the project, so it works from any directory.
            let check = human
                .lines()
                .find_map(|line| line.strip_prefix("Then: fill it in, run it, and rerun `"))
                .and_then(|rest| rest.strip_suffix("`."))
                .ok_or_else(|| format!("{pass}: {human}"))?;
            let named = check
                .strip_prefix("ripr check --root ")
                .ok_or_else(|| format!("{pass}: {check}"))?;
            let named = std::fs::canonicalize(named.trim_matches('\''))
                .map_err(|error| format!("{pass}: {named}: {error}"))?;
            assert_eq!(
                named,
                std::fs::canonicalize(&root).map_err(|error| error.to_string())?,
                "{pass}"
            );
        }
        let present = stub(&["--json"])?;
        git(&streams, &root, &["checkout", "-q", "--", target])?;
        for json in [present, stub(&["--write", "--json"])?] {
            let json: serde_json::Value =
                serde_json::from_str(&json).map_err(|error| error.to_string())?;
            assert_eq!(json["state"], "ready", "{json}");
            assert!(json.get("next_repair").is_none(), "{json}");
        }
        scratch.cleanup()?;
    }
    Ok(())
}

/// #10683: a weak-oracle boundary finding must not advertise a stub command
/// that `agent stub` now refuses. `check` prints the refusal reason instead,
/// and running the stub at the finding's own location agrees with it.
#[test]
fn check_prints_no_stub_command_for_a_weak_oracle_boundary_finding() -> Result<(), String> {
    const LIB: &str = "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > 10 { price * 10 / 100 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn at_ten() {\n        assert!(discount(10, 10) > 0);\n    }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_weak_oracle\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    let diff = one_line_diff(
        &scratch,
        "src/lib.rs",
        "    if qty >= 10 { price * 10 / 100 } else { 0 }",
        "    if qty > 10 { price * 10 / 100 } else { 0 }",
    )?;
    let stdout = check_human(&root, &diff)?;
    assert!(
        stdout.contains("src/lib.rs:2"),
        "the finding is on line 2: {stdout}"
    );
    assert!(
        printed_stub_args(&stdout).is_none() && !offers_stub(&stdout),
        "a weak-oracle boundary must not print a stub command: {stdout}"
    );
    assert!(
        stdout.contains("No test stub here:") && stdout.contains("Related test: src/lib.rs"),
        "the refusal reason names the existing test: {stdout}"
    );
    let mut stub = ripr_command();
    stub.args(["agent", "stub", "--root"]).arg(&root).args([
        "--at",
        "src/lib.rs:2",
        "--kind",
        "predicate",
    ]);
    let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
    assert_eq!(output.status.code(), Some(3), "agent stub agrees: refuses");
    scratch.cleanup()
}

/// `check` output for a one-line change to line 2 of a scratch crate.
fn check_for_changed_line_two(lib: &str, old: &str, new: &str) -> Result<String, String> {
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_const\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = one_line_diff(&scratch, "src/lib.rs", old, new)?;
    let stdout = check_human(&root, &diff)?;
    scratch.cleanup()?;
    Ok(stdout)
}

/// #8361: a changed `const` has no seam of its own, so `check` routes it to
/// the function that consumes it, and the stub it names is the one
/// `agent stub --at` writes for that function.
#[test]
fn check_routes_a_changed_constant_to_its_consumer() -> Result<(), String> {
    const LIB: &str = "//! caps\nconst CAP: u64 = 5_000;\n\npub fn billed(units: u64) -> u64 {\n    units.min(CAP) * 2\n}\n";
    let stdout =
        check_for_changed_line_two(LIB, "const CAP: u64 = 10_000;", "const CAP: u64 = 5_000;")?;
    assert!(offers_stub(&stdout), "{stdout}");
    assert!(
        stdout.contains("--at src/lib.rs:5 --kind return_value"),
        "the route names the consuming function's return value: {stdout}"
    );
    Ok(())
}

/// The route skips a name inside a string or comment and a test consumer,
/// and lands on the production function that really uses the constant.
#[test]
fn check_routes_a_changed_constant_past_strings_comments_and_tests() -> Result<(), String> {
    const LIB: &str = "//! caps\nconst CAP: u64 = 5_000;\n\npub fn label() -> &'static str {\n    \"CAP\" // CAP\n}\n\npub fn billed(units: u64) -> u64 {\n    units.min(CAP) * 2\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn cap_is_positive() {\n        assert!(CAP > 0);\n    }\n}\n";
    let stdout =
        check_for_changed_line_two(LIB, "const CAP: u64 = 10_000;", "const CAP: u64 = 5_000;")?;
    assert!(
        stdout.contains("--at src/lib.rs:9 --kind return_value"),
        "the route names `billed`, not `label` or the test: {stdout}"
    );
    Ok(())
}

/// A test consumer before the production consumer is skipped by its
/// attribute, a char literal holding a quote does not turn the next string
/// into code, and a `CAP` string literal is still not a consumer.
#[test]
fn check_routes_a_changed_constant_past_attributes_and_char_literals() -> Result<(), String> {
    const LIB: &str = "//! caps\nconst CAP: u64 = 5_000;\n\nfn quote(c: char) -> bool {\n    c == '\"'\n}\n\npub fn label() -> &'static str {\n    \"uses CAP here\"\n}\n\n#[tokio::test]\nasync fn cap_is_positive() {\n    assert!(CAP > 0);\n}\n\npub fn billed(units: u64) -> u64 {\n    units.min(CAP) * 2\n}\n";
    let stdout =
        check_for_changed_line_two(LIB, "const CAP: u64 = 10_000;", "const CAP: u64 = 5_000;")?;
    assert!(
        stdout.contains("--at src/lib.rs:18 --kind return_value"),
        "the route names `billed`: {stdout}"
    );
    Ok(())
}

/// The same name declared again (here a const generic) cannot be told from
/// the changed constant by spelling, so no route is printed.
#[test]
fn check_prints_no_route_when_the_constant_name_is_declared_twice() -> Result<(), String> {
    const LIB: &str = "//! caps\nconst N: usize = 4;\n\npub fn width<const N: usize>(a: [u8; N]) -> usize {\n    N * 2\n}\n";
    let stdout = check_for_changed_line_two(LIB, "const N: usize = 8;", "const N: usize = 4;")?;
    assert!(!offers_stub(&stdout), "{stdout}");
    assert!(!stdout.contains("No test stub here"), "{stdout}");
    Ok(())
}

/// A constant nothing in the file consumes has no function to stub, so
/// `check` prints no route for it.
#[test]
fn check_prints_no_route_for_an_unconsumed_constant() -> Result<(), String> {
    const LIB: &str = "//! caps\nconst CAP: u64 = 5_000;\n\npub fn billed(units: u64) -> u64 {\n    units * 2\n}\n";
    let stdout =
        check_for_changed_line_two(LIB, "const CAP: u64 = 10_000;", "const CAP: u64 = 5_000;")?;
    assert!(stdout.contains("src/lib.rs:2"), "{stdout}");
    assert!(!offers_stub(&stdout), "{stdout}");
    assert!(!stdout.contains("No test stub here"), "{stdout}");
    Ok(())
}

/// #5471: without `--kind` no `check` finding vouches for the location, so a
/// bare `--at` keeps the gap filter: a seam the tests already pin is not
/// stubbed, while an unpinned one in the same file still is.
#[test]
fn bare_at_stubs_only_a_reported_gap() -> Result<(), String> {
    const PINNED: &str = "pub fn gate(a: u32) -> bool {\n    a > 10\n}\n\npub fn loose(b: u32) -> bool {\n    b > 20\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn gate_boundary() {\n        assert_eq!(gate(10), false);\n        assert_eq!(gate(11), true);\n    }\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_bare\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), PINNED).map_err(|error| error.to_string())?;
    let stub_at = |at: &str| -> Result<Output, String> {
        let mut stub = ripr_command();
        stub.args(["agent", "stub", "--root"])
            .arg(&root)
            .args(["--at", at, "--json"]);
        run_bounded(stub, &root, "stub", Duration::from_mins(2))
    };

    let pinned = stub_at("src/lib.rs:2")?;
    let stdout = String::from_utf8_lossy(&pinned.stdout).to_string();
    let stderr = String::from_utf8_lossy(&pinned.stderr).to_string();
    assert!(
        !pinned.status.success(),
        "a seam the tests pin is no gap to stub: {stdout}{stderr}"
    );
    assert!(
        stderr.contains("no gap ripr can stub is in the function at src/lib.rs:2"),
        "{stderr}"
    );
    assert!(
        stderr.contains("`ripr check` can still report a changed line there"),
        "{stderr}"
    );

    let open = stub_at("src/lib.rs:6")?;
    let stdout = String::from_utf8_lossy(&open.stdout).to_string();
    assert!(
        open.status.success(),
        "an unpinned seam is still stubbed: {stdout}{}",
        String::from_utf8_lossy(&open.stderr)
    );
    let document: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("stub JSON: {error}: {stdout}"))?;
    assert_eq!(document["owner"], "src/lib.rs::loose", "{stdout}");
    scratch.cleanup()
}

/// #17744: `Formatter::align` is `None` unless the format spec names an
/// alignment, so a stub that formats `{subject}` can never run a changed
/// `Some(fmt::Alignment::Center) => ..` arm. The stub names the arm's flag
/// and asks for a width; filled in, it passes on the source it was written
/// for and fails once the arm's result is swapped.
#[test]
fn a_fmt_alignment_arm_stub_selects_its_arm() -> Result<(), String> {
    const SOURCE: &str = "use std::fmt;

pub struct B(pub u64);

impl fmt::Display for B {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.0.to_string();
        let pad = f.width().unwrap_or(0).saturating_sub(s.len());
        let (l, r) = match f.align() {
            Some(fmt::Alignment::Center) => (pad / 2, pad - pad / 2),
            Some(fmt::Alignment::Right) => (pad, 0),
            None => (0, pad + 1 - 1),
            _ => (0, pad),
        };
        write!(f, \"{}{}{}\", \"-\".repeat(l), s, \"-\".repeat(r))
    }
}

impl fmt::Debug for B {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lead = match f.align() {
            Some(std::fmt::Alignment::Left) => 0,
            _ => 1,
        };
        write!(f, \"{}{}\", \" \".repeat(lead), self.0)
    }
}

pub struct Shadowed(pub u64);

impl fmt::Display for Shadowed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lead = match f.align() {
            Some(_) if self.0 > 9 => 2,
            Some(fmt::Alignment::Center) => 3,
            _ => 4,
        };
        write!(f, \"{}{}\", \" \".repeat(lead), self.0)
    }
}
";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_align\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), SOURCE).map_err(|error| error.to_string())?;
    let stub_text = |needle: &str| -> Result<String, String> {
        let line = SOURCE
            .lines()
            .position(|text| text.contains(needle))
            .map(|index| index + 1)
            .ok_or_else(|| format!("source has `{needle}`"))?;
        let mut stub = ripr_command();
        stub.args(["agent", "stub", "--root"]).arg(&root).args([
            "--at",
            &format!("src/lib.rs:{line}"),
            "--kind",
            "match_arm",
            "--json",
        ]);
        let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        assert!(
            output.status.success(),
            "{needle}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let document: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|error| format!("{needle}: stub JSON: {error}: {stdout}"))?;
        Ok(document["text"].as_str().unwrap_or_default().to_string())
    };

    // The arm's own pattern decides the flag; `Debug` keeps its `?`.
    for (needle, call) in [
        (
            "Alignment::Center) => (pad",
            "std::format!(\"{subject:^width$}\")",
        ),
        (
            "Alignment::Right) =>",
            "std::format!(\"{subject:>width$}\")",
        ),
        (
            "Alignment::Left) =>",
            "std::format!(\"{subject:<width$?}\")",
        ),
    ] {
        let text = stub_text(needle)?;
        assert!(
            text.contains(&format!("assert_eq!({call}, expected);")),
            "{needle}:\n{text}"
        );
        assert!(
            text.contains("let width: usize = todo!("),
            "{needle}:\n{text}"
        );
    }
    // No alignment selects `None`, a wildcard arm names none, and an earlier
    // `Some(_)` arm may take the value first: the plain spec stays.
    for needle in ["None => (0, pad + 1", "Alignment::Center) => 3"] {
        let text = stub_text(needle)?;
        assert!(
            text.contains("assert_eq!(std::format!(\"{subject}\"), expected);"),
            "{needle}:\n{text}"
        );
        assert!(!text.contains("width"), "{needle}:\n{text}");
    }

    // Fill the `Center` stub in and run it against both versions of the arm.
    let filled = stub_text("Alignment::Center) => (pad")?
        .lines()
        .map(|line| {
            let binding = line.trim_start();
            if binding.starts_with("let subject:") {
                "let subject: B = B(357);".to_string()
            } else if binding.starts_with("let width:") {
                "let width: usize = 6;".to_string()
            } else if binding.starts_with("let expected:") {
                "let expected: &str = \"-357--\";".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !filled.contains("= todo!("),
        "every fill-in is replaced:\n{filled}"
    );
    let swapped = SOURCE.replace("(pad / 2, pad - pad / 2)", "(pad - pad / 2, pad / 2)");
    assert_ne!(swapped, SOURCE);
    for (label, source, passes) in [("as written", SOURCE, true), ("swapped", &swapped, false)] {
        let file = root.join(format!("{}.rs", label.replace(' ', "_")));
        std::fs::write(
            &file,
            // The stub text carries its own `#[cfg(test)] mod`.
            format!("{source}\n{filled}\n"),
        )
        .map_err(|error| error.to_string())?;
        let binary = root.join(format!(
            "stub_align_{}{}",
            label.replace(' ', "_"),
            std::env::consts::EXE_SUFFIX
        ));
        let rustc = rustc_test_build("stub_align", &file, &binary);
        let build = run_bounded(rustc, &root, "rustc", Duration::from_mins(2))?;
        assert!(
            build.status.success(),
            "{label}: the filled stub must compile:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = run_bounded(built_test(&binary), &root, "test", Duration::from_secs(30))?;
        assert_eq!(
            run.status.success(),
            passes,
            "{label}: {}",
            String::from_utf8_lossy(&run.stdout)
        );
    }
    scratch.cleanup()
}

/// A CRLF owner file stays CRLF after `--write`: the stub is produced with
/// `\n` line breaks, so splicing it verbatim leaves mixed line endings.
#[test]
fn write_keeps_a_crlf_owner_file_crlf() -> Result<(), String> {
    const NEW_MODULE: &str = "pub fn gate(a: u32) -> bool {\r\n    a > 10\r\n}";
    const EXISTING_MODULE: &str = "pub fn gate(a: u32) -> bool {\r\n    a > 10\r\n}\r\n\r\n#[cfg(test)]\r\nmod tests {\r\n    #[test]\r\n    fn smoke() {}\r\n}\r\n";
    for (label, source) in [("new", NEW_MODULE), ("existing", EXISTING_MODULE)] {
        let scratch = Scratch::new()?;
        let root = scratch.directory.clone();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"stub_crlf\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
        let output = run_bounded(
            ripr_stub_write(&root, "src/lib.rs:2"),
            &root,
            "stub",
            Duration::from_mins(2),
        )?;
        assert!(
            output.status.success(),
            "{label}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let written = std::fs::read(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
        assert!(
            written.len() > source.len(),
            "{label}: stub was not written"
        );
        let lone_lf = written
            .iter()
            .enumerate()
            .filter(|(index, byte)| **byte == b'\n' && (*index == 0 || written[index - 1] != b'\r'))
            .count();
        assert_eq!(
            lone_lf,
            0,
            "{label}: mixed line endings in {}",
            String::from_utf8_lossy(&written)
        );
        scratch.cleanup()?;
    }
    Ok(())
}

/// #17162: an appended `existing_integration_file` stub (and the separator
/// before it) takes the integration file's line ending. A CRLF file, with or
/// without a final newline, gains no lone LF; an LF file stays LF.
#[test]
fn write_keeps_an_existing_integration_file_line_endings() -> Result<(), String> {
    const OWNER: &str = "pub fn price(amount: u32, limit: u32) -> u32 {\n    if amount >= limit { amount - 10 } else { amount }\n}\n";
    const BODY: &str =
        "use stub_existing::price;\n\n#[test]\nfn price_runs() {\n    let _ = price(1, 2);\n}\n";
    let cases = [
        ("crlf", true, true),
        ("crlf_no_final_newline", true, false),
        ("lf", false, true),
        ("lf_no_final_newline", false, false),
    ];
    for (label, crlf, final_newline) in cases {
        let mut existing = if crlf {
            BODY.replace('\n', "\r\n")
        } else {
            BODY.to_string()
        };
        if !final_newline {
            existing.truncate(existing.trim_end().len());
        }
        let scratch = Scratch::new()?;
        let root = scratch.directory.clone();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"stub_existing\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), OWNER).map_err(|error| error.to_string())?;
        std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("tests/price.rs"), &existing)
            .map_err(|error| error.to_string())?;
        let output = run_bounded(
            ripr_stub_write(&root, "src/lib.rs:2"),
            &root,
            "stub",
            Duration::from_mins(2),
        )?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        assert!(
            output.status.success(),
            "{label}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let document: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|error| format!("{label}: stub JSON: {error}: {stdout}"))?;
        assert_eq!(
            document["placement"]["kind"], "existing_integration_file",
            "{label}: precondition: the stub must append to the existing file: {stdout}"
        );
        let written =
            std::fs::read(root.join("tests/price.rs")).map_err(|error| error.to_string())?;
        assert!(
            written.starts_with(existing.as_bytes()) && written.len() > existing.len(),
            "{label}: stub was not appended: {}",
            String::from_utf8_lossy(&written)
        );
        let lone_lf = written
            .iter()
            .enumerate()
            .filter(|(index, byte)| **byte == b'\n' && (*index == 0 || written[index - 1] != b'\r'))
            .count();
        let expected_lone = if crlf {
            0
        } else {
            written.iter().filter(|b| **b == b'\n').count()
        };
        assert_eq!(
            lone_lf,
            expected_lone,
            "{label}: mixed line endings in {}",
            String::from_utf8_lossy(&written)
        );
        assert_eq!(
            written.contains(&b'\r'),
            crlf,
            "{label}: line ending family changed: {}",
            String::from_utf8_lossy(&written)
        );
        scratch.cleanup()?;
    }
    Ok(())
}

/// #6689 items 1–2: refusal hints keep the requested family and never route
/// the caller to a nearer seam of another family.
const KIND_REFUSAL_SOURCE: &str = "pub fn plain(n: u8) -> u8 {\n    if n > 3 { n } else { 0 }\n}\n\npub fn fallible(input: &str) -> Result<u8, E> {\n    if input.is_empty() {\n        return Err(E::Bad);\n    }\n    Ok(1)\n}\n\n#[derive(Debug, PartialEq)]\npub enum E { Bad }\n";

const KIND_NEAREST_SOURCE: &str = "pub fn plain(a: u8, b: u8, c: u8, d: u8, e: u8, f: u8) -> u8 {\n    if a > 1 && b > 2 && c > 3 && d > 4 && e > 5 && f > 6 { a } else { b }\n}\n\npub fn fallible(input: &str) -> Result<u8, E> {\n    if input.is_empty() {\n        return Err(E::Bad);\n    }\n    Ok(1)\n}\n\n#[derive(Debug, PartialEq)]\npub enum E { Bad }\n";

fn kind_refusal_crate(source: &str) -> Result<Scratch, String> {
    let scratch = Scratch::new()?;
    std::fs::write(
        scratch.directory.join("Cargo.toml"),
        "[package]\nname = \"stub_kind_refusal\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(scratch.directory.join("src/lib.rs"), source)
        .map_err(|error| error.to_string())?;
    Ok(scratch)
}

fn kind_refusal_command(root: &Path, at: &str, kind: Option<&str>) -> Command {
    let mut stub = ripr_command();
    stub.args(["agent", "stub", "--root"])
        .arg(root)
        .args(["--at", at, "--json"]);
    if let Some(kind) = kind {
        stub.args(["--kind", kind]);
    }
    stub
}

/// The location and write selectors share the same refusal even when the
/// checkout spells line breaks with two bytes or the same owner has another
/// boundary that would produce a valid test for a different input.
#[test]
fn same_boundary_output_refuses_write_with_lf_and_crlf() -> Result<(), String> {
    let fixture = "// pad\npub fn cap(x: u32) -> u32 {\n    if x > 200 { return 0; }\n    if x > 120 { 120 } else { x }\n}\n";
    for source in [fixture.to_string(), fixture.replace('\n', "\r\n")] {
        let scratch = kind_refusal_crate(&source)?;
        let mut stub = kind_refusal_command(&scratch.directory, "src/lib.rs:4", Some("predicate"));
        stub.arg("--write");
        let output = run_bounded(stub, &scratch.directory, "boundary", Duration::from_mins(2))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
        if output.status.code() != Some(3)
            || envelope
                .pointer("/refusal/kind")
                .and_then(serde_json::Value::as_str)
                != Some("same_boundary_output")
            || envelope.get("state").and_then(serde_json::Value::as_str) != Some("refused")
            || !prose.contains("same value")
            || std::fs::read(scratch.directory.join("src/lib.rs")).map_err(|e| e.to_string())?
                != source.as_bytes()
        {
            return Err(format!(
                "unexpected boundary write result: {} {envelope} {prose}",
                output.status
            ));
        }
    }
    Ok(())
}

/// #7390: under `--json` a not-found refusal puts the typed `rust_test_stub`
/// `state: "refused"` envelope (pretty-printed) on stdout and the prose
/// refusal line on stderr. Returns the parsed envelope and the prose.
fn split_refusal_envelope<'a>(
    stdout: &str,
    stderr: &'a str,
) -> Result<(serde_json::Value, &'a str), String> {
    if !stderr.starts_with("ripr: agent stub: ") {
        return Err(format!("the refusal prose must be on stderr: {stderr}"));
    }
    let envelope: serde_json::Value = serde_json::from_str(stdout)
        .map_err(|error| format!("the not-found envelope did not parse: {error}: {stdout}"))?;
    Ok((envelope, stderr))
}

fn assert_selector_refusal(envelope: &serde_json::Value, kind: &str) {
    assert_eq!(envelope["schema_version"], "0.4");
    assert_eq!(envelope["kind"], "rust_test_stub");
    assert_eq!(envelope["state"], "refused");
    assert_eq!(envelope["refusal"]["kind"], kind);
    // Indexing a missing field yields Null too: check presence separately.
    for field in ["seam_id", "owner", "grip_class", "classification"] {
        assert_eq!(envelope.get(field), Some(&serde_json::Value::Null));
    }
    assert_eq!(envelope.get("warnings"), Some(&serde_json::json!([])));
}

fn fixture_files(root: &Path) -> Result<std::collections::BTreeMap<PathBuf, Vec<u8>>, String> {
    fn visit(
        root: &Path,
        path: &Path,
        files: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>,
    ) -> Result<(), String> {
        for entry in std::fs::read_dir(path).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let harness_log = path == root
                && [
                    "ambiguous-files",
                    "ambiguous-files-repeat",
                    "ambiguous-seams",
                    "ambiguous-seams-repeat",
                    "filtered-family",
                ]
                .iter()
                .any(|label| {
                    entry.file_name() == format!("{label}.stdout").as_str()
                        || entry.file_name() == format!("{label}.stderr").as_str()
                });
            // Analysis cache is allowed; fixture inputs and new test files are not.
            if entry.file_name() == "target" || entry.file_name() == ".ripr" || harness_log {
                continue;
            }
            if entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                visit(root, &entry.path(), files)?;
            } else {
                files.insert(
                    entry
                        .path()
                        .strip_prefix(root)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                    std::fs::read(entry.path()).map_err(|error| error.to_string())?,
                );
            }
        }
        Ok(())
    }
    let mut files = std::collections::BTreeMap::new();
    visit(root, root, &mut files)?;
    Ok(files)
}

#[test]
fn absent_selectors_keep_not_found_and_explicit_disclosures() -> Result<(), String> {
    let scratch = kind_refusal_crate(KIND_REFUSAL_SOURCE)?;
    let root = &scratch.directory;
    for seam_id in [true, false] {
        let mut command = ripr_command();
        command
            .args(["agent", "stub", "--root"])
            .arg(root)
            .args(["--json", "--write"]);
        if seam_id {
            command.args(["--seam-id", "no-such-seam"]);
        } else {
            command.args(["--at", "src/missing.rs:2"]);
        }
        let output = run_bounded(command, root, "absent-selector", Duration::from_mins(2))?;
        assert_eq!(output.status.code(), Some(3));
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
        assert_eq!(envelope["schema_version"], "0.4");
        assert_eq!(envelope["state"], "refused");
        assert_eq!(envelope["refusal"]["kind"], "seam_not_found");
        for field in ["owner", "grip_class", "classification"] {
            assert_eq!(envelope.get(field), Some(&serde_json::Value::Null));
        }
        assert_eq!(envelope.get("warnings"), Some(&serde_json::json!([])));
        if seam_id {
            assert_eq!(envelope["seam_id"], "no-such-seam");
            assert_eq!(
                envelope["refusal"]["reason"],
                "seam_id no-such-seam was not found"
            );
        } else {
            assert_selector_refusal(&envelope, "seam_not_found");
            assert_eq!(
                envelope["refusal"]["reason"],
                "no reported gap is in src/missing.rs"
            );
        }
        assert!(prose.contains("to list finding locations"));
        assert_eq!(
            std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
            KIND_REFUSAL_SOURCE
        );
        assert!(!root.join("src/missing.rs").exists());
    }
    scratch.cleanup()
}

#[test]
fn ambiguous_at_files_refuse_with_disambiguation_and_no_write() -> Result<(), String> {
    let scratch = Scratch::new()?;
    let root = &scratch.directory;
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"3\"\n",
    )
    .map_err(|error| error.to_string())?;
    let source = "pub fn boundary(n: u32) -> bool {\n    n > 10\n}\n";
    for package in ["a", "b"] {
        let directory = root.join(format!("crates/{package}"));
        std::fs::create_dir_all(directory.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            directory.join("Cargo.toml"),
            format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(directory.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    }
    // Both the classified-gap and shape-selection paths must refuse.
    for kind in [None, Some("predicate")] {
        let before = fixture_files(root)?;
        let mut command = kind_refusal_command(root, "src/lib.rs:2", kind);
        command.arg("--write");
        let output = run_bounded(command, root, "ambiguous-files", Duration::from_mins(2))?;
        assert_eq!(output.status.code(), Some(3));
        let mut repeat = kind_refusal_command(root, "src/lib.rs:2", kind);
        repeat.arg("--write");
        let repeated = run_bounded(
            repeat,
            root,
            "ambiguous-files-repeat",
            Duration::from_mins(2),
        )?;
        assert_eq!(repeated.status.code(), Some(3));
        assert_eq!(repeated.stdout, output.stdout);
        assert_eq!(repeated.stderr, output.stderr);
        assert_eq!(fixture_files(root)?, before);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
        assert_selector_refusal(&envelope, "selector_ambiguous");
        assert_eq!(
            envelope["refusal"]["reason"],
            "src/lib.rs matches more than one file with gaps (crates/a/src/lib.rs, crates/b/src/lib.rs); pass one of those paths or a seam ID"
        );
        assert!(prose.starts_with("ripr: agent stub: src/lib.rs matches more than one file"));
        for package in ["a", "b"] {
            assert_eq!(
                std::fs::read_to_string(root.join(format!("crates/{package}/src/lib.rs")))
                    .map_err(|error| error.to_string())?,
                source
            );
            let control = run_bounded(
                kind_refusal_command(root, &format!("crates/{package}/src/lib.rs:2"), kind),
                root,
                "exact-file-control",
                Duration::from_mins(2),
            )?;
            assert!(
                control.status.success(),
                "{}",
                String::from_utf8_lossy(&control.stderr)
            );
            let ready: serde_json::Value =
                serde_json::from_slice(&control.stdout).map_err(|error| error.to_string())?;
            assert_eq!(ready["schema_version"], "0.4");
            assert_eq!(ready["state"], "ready");
            assert_eq!(
                ready["owner"],
                format!("crates/{package}/src/lib.rs::boundary")
            );
            assert_eq!(ready["written"], false);
        }
    }
    scratch.cleanup()
}

/// RIPR-SPEC-0122 (#22054): the new line is identical for both edits. The old line alone
/// determines which seam to suggest, including when it is the second one.
#[test]
fn check_offers_only_the_comparison_with_an_old_condition() -> Result<(), String> {
    let line = "    if age >= 21 && total > 50 { 1 } else { 0 }";
    let scratch = kind_refusal_crate(&format!(
        "pub fn eligible(age: u32, total: u32) -> u32 {{\n{line}\n}}\n"
    ))?;
    let root = &scratch.directory;
    let mut ids = Vec::new();
    for (old, was, input) in [
        (line.replace("21", "18"), "age >= 18", "age = 18"),
        (line.replace("50", "55"), "total > 55", "total = 55"),
    ] {
        let diff = one_line_diff(&scratch, "src/lib.rs", &old, line)?;
        let check = check_human(root, &diff)?;
        let block = check
            .split_once("Write a test for it:\n")
            .ok_or_else(|| format!("no unique advice: {check}"))?
            .1;
        assert!(!check.contains("Choose a test-stub spot"), "{check}");
        assert!(
            check.contains("no repair start offered") && !check.contains("will not pick one"),
            "{check}"
        );
        assert_eq!(
            check
                .lines()
                .filter(|line| line.trim_start().starts_with("ripr agent stub "))
                .count(),
            1,
            "{check}"
        );
        let mut lines = block.lines();
        let preview = format!("Inputs from the changed code: {input}");
        assert_eq!(
            lines.next().map(str::trim),
            Some(preview.as_str()),
            "{check}"
        );
        let command = lines.next().ok_or("missing stub command")?;
        assert!(!command.contains("--at "), "{command}");
        let (id, quoted) = command
            .split_once("--seam-id ")
            .and_then(|(_, arg)| arg.split_once(" --was "))
            .ok_or_else(|| format!("missing explicit selector: {command}"))?;
        assert_eq!(
            quoted,
            if cfg!(windows) {
                format!("\"{was}\"")
            } else {
                format!("'{was}'")
            }
        );
        let mut stub = ripr_command();
        stub.args(["agent", "stub", "--root"])
            .arg(root)
            .args(["--seam-id", id, "--was", was]);
        let actual = run_bounded(stub, root, "changed-stub", Duration::from_mins(2))?;
        assert!(
            actual.status.success(),
            "{}",
            String::from_utf8_lossy(&actual.stderr)
        );
        assert!(
            String::from_utf8_lossy(&actual.stdout)
                .lines()
                .any(|l| l == preview)
        );
        ids.push(id.to_string());
    }
    assert_ne!(ids[0], ids[1]);
    // Adding the whole guard gives both comparisons an old side. Only
    // the second needs --was because the first's own limit already works.
    let guard = "    if age >= 21 && total > 50 { return 1; } 0";
    std::fs::write(
        root.join("src/lib.rs"),
        format!("pub fn eligible(age: u32, total: u32) -> u32 {{\n{guard}\n}}\n"),
    )
    .map_err(|error| error.to_string())?;
    let diff = one_line_diff(&scratch, "src/lib.rs", "    0", guard)?;
    let check = check_human(root, &diff)?;
    assert!(
        check.contains("Choose a test-stub spot") && !offers_stub(&check),
        "{check}"
    );
    for id in ids {
        assert!(check.contains(&format!("--seam-id {id}")), "{check}");
    }
    assert_eq!(check.matches("--was false").count(), 1, "{check}");
    scratch.cleanup()
}

#[test]
fn limited_journey_check_names_ambiguous_stub_seams() -> Result<(), String> {
    let scratch = kind_refusal_crate(
        "pub fn pair(a: u32, b: u32) -> u32 {\n    if a >= 10 && b > 20 { 1 } else { 0 }\n}\n",
    )?;
    let root = scratch.directory.clone();
    let diff = one_line_diff(
        &scratch,
        "src/lib.rs",
        "    if a > 10 && b > 20 { 1 } else { 0 }",
        "    if a >= 10 && b > 20 { 1 } else { 0 }",
    )?;
    let stdout = check_human(&root, &diff)?;
    assert!(stdout.contains("src/lib.rs:2"), "{stdout}");
    assert!(!offers_stub(&stdout), "{stdout}");
    // #10192: preserve the ambiguity and offer explicit, runnable selectors.
    let seam_ids = stdout
        .lines()
        .filter(|line| line.trim_start().starts_with("ripr agent stub "))
        .filter_map(|line| line.split_once("--seam-id ").map(|(_, id)| id.trim()))
        .collect::<Vec<_>>();
    assert_eq!(seam_ids.len(), 2, "{stdout}");
    assert_ne!(seam_ids[0], seam_ids[1]);
    assert!(
        stdout.contains("do not establish a repair binding"),
        "{stdout}"
    );
    for id in seam_ids {
        let mut command = ripr_command();
        command
            .args(["agent", "stub", "--root"])
            .arg(&root)
            .args(["--seam-id", id, "--json"]);
        let selected = run_bounded(command, &root, "check-seam-choice", Duration::from_mins(2))?;
        assert!(
            selected.status.success(),
            "{}",
            String::from_utf8_lossy(&selected.stderr)
        );
        let ready: serde_json::Value =
            serde_json::from_slice(&selected.stdout).map_err(|error| error.to_string())?;
        assert_eq!(ready["seam_id"], id);
        assert_eq!(ready["state"], "ready");
        assert_eq!(ready["written"], false);
    }

    scratch.cleanup()
}

#[test]
fn limited_journey_mixed_grip_choices_print_only_the_validated_stub() -> Result<(), String> {
    const SOURCE: &str = "pub fn pair(a: u32, b: u32) -> u32 {\n    if a >= 10 { return 1; } if b >= 20 { return 2; } 0\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn pins_a() {\n        assert_eq!(pair(9, 0), 0);\n        assert_eq!(pair(10, 0), 1);\n        assert_eq!(pair(11, 0), 1);\n    }\n}\n";
    let scratch = kind_refusal_crate(SOURCE)?;
    let root = &scratch.directory;
    let diff = one_line_diff(
        &scratch,
        "src/lib.rs",
        "    if a >= 10 { return 1; } if b > 20 { return 2; } 0",
        "    if a >= 10 { return 1; } if b >= 20 { return 2; } 0",
    )?;
    // Establish real classified subjects before checking selector wording.
    let mut inventory = ripr_command();
    inventory
        .args(["check", "--root"])
        .arg(root)
        .args(["--format", "repo-exposure-json"]);
    let inventory = run_bounded(
        inventory,
        root,
        "mixed-grip-inventory",
        Duration::from_mins(2),
    )?;
    assert!(
        inventory.status.success(),
        "{}",
        String::from_utf8_lossy(&inventory.stderr)
    );
    let inventory: serde_json::Value =
        serde_json::from_slice(&inventory.stdout).map_err(|error| error.to_string())?;
    let seams = inventory["seams"]
        .as_array()
        .ok_or("missing seam inventory")?;
    let mut subjects = Vec::new();
    for (expression, class, eligible) in [
        ("a >= 10", "strongly_gripped", false),
        ("b >= 20", "weakly_gripped", true),
    ] {
        let matching = seams
            .iter()
            .filter(|seam| seam["kind"] == "predicate_boundary" && seam["expression"] == expression)
            .collect::<Vec<_>>();
        assert_eq!(
            matching.len(),
            1,
            "one real subject for {expression}: {inventory}"
        );
        let seam = matching[0];
        assert_eq!(seam["owner"], "src/lib.rs::pair");
        assert_eq!(seam["grip_class"], class);
        assert_eq!(seam["headline_eligible"], eligible);
        let id = seam["seam_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("classified subject has no nonempty seam ID")?;
        subjects.push((id.to_string(), class, eligible));
    }
    assert_ne!(subjects[0].0, subjects[1].0);
    let stdout = check_human(root, &diff)?;
    assert!(!stdout.contains("may refuse"), "{stdout}");
    let mut choices = stdout
        .lines()
        .filter(|line| line.trim_start().starts_with("ripr agent stub "))
        .filter_map(|line| {
            line.split_once("--seam-id ")
                .map(|(_, id)| id.trim().to_string())
        })
        .collect::<Vec<_>>();
    choices.sort();
    // #10710: only the seam whose `--seam-id` stub succeeds is printed; the
    // strongly gripped seam (which refuses `not_a_gap` below) is withheld.
    let expected = subjects
        .iter()
        .filter(|(_, _, eligible)| *eligible)
        .map(|(id, _, _)| id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        choices, expected,
        "only the validated stub identity is printed:\n{stdout}"
    );
    for (id, class, eligible) in subjects {
        let mut command = ripr_command();
        command
            .args(["agent", "stub", "--root"])
            .arg(root)
            .args(["--seam-id", &id, "--json"]);
        let outcome = run_bounded(command, root, "mixed-grip-choice", Duration::from_mins(2))?;
        assert_eq!(outcome.status.code(), Some(if eligible { 0 } else { 3 }));
        let document: serde_json::Value =
            serde_json::from_slice(&outcome.stdout).map_err(|error| error.to_string())?;
        assert_eq!(document["seam_id"], id);
        assert_eq!(document["grip_class"], class);
        if eligible {
            assert_eq!(document["state"], "ready");
            assert_eq!(document["classification"], "weakly_exposed");
            assert_eq!(document["written"], false);
            assert!(
                document["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("b >= 20"))
            );
        } else {
            assert_eq!(document["state"], "refused");
            assert_eq!(document["classification"], "exposed");
            assert_eq!(document["refusal"]["kind"], "not_a_gap");
        }
    }
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        SOURCE
    );
    scratch.cleanup()
}

#[test]
fn limited_journey_public_api_helper_boundary_stays_limited() -> Result<(), String> {
    let scratch = kind_refusal_crate(include_str!(
        "../../../fixtures/rust_transitive_reach_positive/input/src/lib.rs"
    ))?;
    let root = &scratch.directory;
    std::fs::write(root.join("Cargo.toml"), "[package]\nname='rust_transitive_reach_positive_fixture'\nversion='0.0.0'\nedition='2024'\n").map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/internal.rs"),
        "pub(crate) fn inner(a: i32, b: i32) -> i32 {\n    if a >= b { a - b } else { b }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/it.rs"), "use rust_transitive_reach_positive_fixture::outer;\n#[test]\nfn public_api_exact_boundary() { assert_eq!(outer(3, 3), 0); }\n").map_err(|error| error.to_string())?;
    let diff = one_line_diff(
        &scratch,
        "src/internal.rs",
        "    if a > b { a - b } else { b }",
        "    if a >= b { a - b } else { b }",
    )?;
    let text = check_human(root, &diff)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        text.contains("Tests through the public API cannot close this static-analysis limitation"),
        "{text}"
    );
    assert!(text.contains("entry `outer` -> owner `inner`"), "{text}");
    assert!(
        text.contains("restricted-visibility helper `inner` behind public entry point `outer`"),
        "{text}"
    );
    assert!(!offers_stub(&text), "{text}");
    let mut check_json = ripr_command();
    check_json
        .args(["check", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(&diff)
        .arg("--json");
    let output = run_bounded(check_json, root, "limited-json", Duration::from_mins(2))?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 1, "{report}");
    let finding = &findings[0];
    assert_eq!(finding["classification"], "no_static_path", "{report}");
    assert_eq!(
        finding["static_limitation"]["first_unresolved_edge"],
        "entry `outer` -> owner `inner` through a transitive Rust helper path; helper chain from the owner stops at `inner`: callee `inner` is not a unique function in the workspace",
        "the edge keeps its entry and owner and names the stop (#18010): {report}"
    );
    let evidence = finding["evidence"].as_array().ok_or("missing evidence")?;
    assert!(evidence.iter().any(|line| line.as_str() == Some("limitation_helper_boundary: restricted-visibility helper `inner` behind public entry point `outer`; candidate path only")), "{report}");
    let mut explain = ripr_command();
    explain
        .args(["explain", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(&diff)
        .arg("src/internal.rs:2");
    let output = run_bounded(explain, root, "limited-explain", Duration::from_mins(2))?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let explanation = String::from_utf8_lossy(&output.stdout);
    assert!(
        explanation
            .contains("Tests through the public API cannot close this static-analysis limitation"),
        "{explanation}"
    );
    assert!(
        !explanation.contains("To change the verdict, a test needs to:"),
        "{explanation}"
    );
    scratch.cleanup()
}

#[test]
fn limited_journey_hidden_predicate_ambiguity_keeps_identity_and_refuses_stale_bytes()
-> Result<(), String> {
    const SOURCE: &str =
        "pub fn pair(a: u32, b: u32) -> bool {\n    a >= 10 && b > 20 && b.is_power_of_two()\n}\n";
    let scratch = kind_refusal_crate(SOURCE)?;
    let root = &scratch.directory;
    let diff = one_line_diff(
        &scratch,
        "src/lib.rs",
        "    a > 10 && b > 20 && b.is_power_of_two()",
        "    a >= 10 && b > 20 && b.is_power_of_two()",
    )?;
    let stdout = check_human(root, &diff)?;
    assert!(
        stdout.contains("--kind return_value") && stdout.contains("kind: predicate"),
        "two-finding control: {stdout}"
    );
    let mut report_command = ripr_command();
    report_command
        .args(["check", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(&diff)
        .arg("--json");
    let report = run_bounded(
        report_command,
        root,
        "hidden-identity",
        Duration::from_mins(2),
    )?;
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&report.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 2, "{report}");
    let predicate = findings
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .ok_or("missing predicate")?;
    let identity = predicate["id"]
        .as_str()
        .ok_or("missing predicate identity")?;
    assert!(
        stdout.contains(&format!("Choose a test-stub spot for {identity}:")),
        "{stdout}"
    );
    // Inspect the emitted route itself before reconstructing any argv below:
    // an explicit root in the harness must not mask a missing printed root.
    let expected_root = if cfg!(windows) {
        root.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    } else {
        root.to_string_lossy().into_owned()
    };
    let printed = stdout
        .lines()
        .filter(|line| line.trim_start().starts_with("ripr agent stub "))
        .collect::<Vec<_>>();
    assert_eq!(
        printed
            .iter()
            .filter(|line| line.contains("--seam-id "))
            .count(),
        2,
        "two nonempty hidden choices: {stdout}"
    );
    for command in printed {
        assert!(command.contains("--root "), "root omitted: {command}");
        assert!(command.contains(&expected_root), "wrong root: {command}");
    }
    let mut ids = stdout
        .lines()
        .filter(|line| line.trim_start().starts_with("ripr agent stub "))
        .filter_map(|line| {
            line.split_once("--seam-id ")
                .map(|(_, id)| id.trim().to_string())
        })
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2, "{stdout}");
    assert_ne!(ids[0], ids[1]);
    let selector = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("predicate")),
        root,
        "hidden-selector",
        Duration::from_mins(2),
    )?;
    assert_eq!(selector.status.code(), Some(3));
    let (envelope, _) = split_refusal_envelope(
        &String::from_utf8_lossy(&selector.stdout),
        &String::from_utf8_lossy(&selector.stderr),
    )?;
    assert_selector_refusal(&envelope, "selector_ambiguous");
    let reason = envelope["refusal"]["reason"]
        .as_str()
        .ok_or("missing selector reason")?;
    let mut expected = reason
        .split("--seam-id ")
        .skip(1)
        .map(|tail| tail.split(',').next().unwrap_or(tail).trim().to_string())
        .collect::<Vec<_>>();
    ids.sort();
    expected.sort();
    assert_eq!(ids, expected);
    for id in &ids {
        let mut command = ripr_command();
        command
            .args(["agent", "stub", "--root"])
            .arg(root)
            .args(["--seam-id", id, "--json"]);
        let output = run_bounded(command, root, "hidden-choice", Duration::from_mins(2))?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let ready: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        assert_eq!(ready["seam_id"], id.as_str());
        assert_eq!(ready["state"], "ready");
        assert_eq!(ready["written"], false);
    }
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        SOURCE
    );
    std::fs::write(
        root.join("src/lib.rs"),
        format!(
            "{}\npub mod a;\n",
            SOURCE.replace("a >= 10 && b > 20", "a >= 11 && b > 21")
        ),
    )
    .map_err(|error| error.to_string())?;
    // Keep a separate, correctly bound changed owner ahead of the stale
    // predicate so the disk guard is exercised for an actual hidden row.
    std::fs::write(root.join("src/a.rs"), "pub fn seen(n: u32) -> u32 {\n    n + 2\n}\n#[cfg(test)] mod tests { use super::*; #[test] fn calls_seen() { let _ = seen(1); } }\n").map_err(|error| error.to_string())?;
    let previous = std::fs::read_to_string(&diff).map_err(|error| error.to_string())?;
    std::fs::write(&diff, format!("{previous}diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -2 +2 @@\n-    n + 1\n+    n + 2\n")).map_err(|error| error.to_string())?;
    let stale = check_human(root, &diff)?;
    assert!(
        stale.contains("- ./src/lib.rs:2 ("),
        "the stale control must retain its hidden subject: {stale}"
    );
    assert!(
        !stale.contains("Choose a test-stub spot"),
        "stale bytes must not gain a route: {stale}"
    );
    scratch.cleanup()
}

#[test]
fn ambiguous_at_tied_seams_refuse_without_weakening_nested_selection() -> Result<(), String> {
    let source = "pub fn pair(a: u32, b: u32) -> bool {\n    a > 10 && b > 20\n}\n";
    let scratch = kind_refusal_crate(source)?;
    let root = &scratch.directory;
    let before = fixture_files(root)?;
    let mut command = kind_refusal_command(root, "src/lib.rs:2", Some("predicate"));
    command.arg("--write");
    let output = run_bounded(command, root, "ambiguous-seams", Duration::from_mins(2))?;
    assert_eq!(output.status.code(), Some(3));
    let mut repeat = kind_refusal_command(root, "src/lib.rs:2", Some("predicate"));
    repeat.arg("--write");
    let repeated = run_bounded(
        repeat,
        root,
        "ambiguous-seams-repeat",
        Duration::from_mins(2),
    )?;
    assert_eq!(repeated.status.code(), Some(3));
    assert_eq!(repeated.stdout, output.stdout);
    assert_eq!(repeated.stderr, output.stderr);
    assert_eq!(fixture_files(root)?, before);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
    assert_selector_refusal(&envelope, "selector_ambiguous");
    let reason = envelope["refusal"]["reason"]
        .as_str()
        .ok_or("missing refusal reason")?;
    assert!(reason.starts_with("src/lib.rs:2 holds more than one predicate_boundary seam, so --at cannot pick one; pass one of: --seam-id "), "{reason}");
    assert_eq!(reason.matches("--seam-id ").count(), 2);
    let ids = reason
        .split("--seam-id ")
        .skip(1)
        .map(|tail| tail.trim_end_matches(", "))
        .collect::<Vec<_>>();
    assert_ne!(ids[0], ids[1]);
    for id in ids {
        let mut command = ripr_command();
        command
            .args(["agent", "stub", "--root"])
            .arg(root)
            .args(["--seam-id", id, "--json"]);
        let selected = run_bounded(command, root, "seam-id-control", Duration::from_mins(2))?;
        assert!(
            selected.status.success(),
            "{}",
            String::from_utf8_lossy(&selected.stderr)
        );
        let ready: serde_json::Value =
            serde_json::from_slice(&selected.stdout).map_err(|error| error.to_string())?;
        assert_eq!(ready["schema_version"], "0.4");
        assert_eq!(ready["state"], "ready");
        assert_eq!(ready["seam_id"], id);
        assert_eq!(ready["written"], false);
    }
    assert!(prose.starts_with(&format!("ripr: agent stub: {reason}.")));
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        source
    );

    // Nested error seams describe one behavior and remain selectable.
    std::fs::write(root.join("src/lib.rs"), KIND_REFUSAL_SOURCE)
        .map_err(|error| error.to_string())?;
    let nested = run_bounded(
        kind_refusal_command(root, "src/lib.rs:7", Some("error_path")),
        root,
        "nested-control",
        Duration::from_mins(2),
    )?;
    assert!(
        nested.status.success(),
        "{}",
        String::from_utf8_lossy(&nested.stderr)
    );
    let ready: serde_json::Value =
        serde_json::from_slice(&nested.stdout).map_err(|error| error.to_string())?;
    assert_eq!(ready["schema_version"], "0.4");
    assert_eq!(ready["state"], "ready");
    assert_eq!(ready["owner"], "src/lib.rs::fallible");
    scratch.cleanup()
}

#[test]
fn same_line_match_arms_use_parser_spans_for_ambiguity() -> Result<(), String> {
    const SOURCE: &str = "pub fn classify(n: u8) -> u8 {\n    match n {\n        10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 => 1, _ => 0,\n    }\n}\n";
    let control = SOURCE.replace("1, _ =>", "1,\n        _ =>");
    let scratch = kind_refusal_crate(&control)?;
    let result = (|| {
        let root = &scratch.directory;
        let at = "src/lib.rs:3";
        let selected = run_bounded(
            kind_refusal_command(root, at, Some("match_arm")),
            root,
            "single-match-arm",
            Duration::from_mins(2),
        )?;
        assert!(
            selected.status.success(),
            "{}",
            String::from_utf8_lossy(&selected.stderr)
        );
        let ready: serde_json::Value =
            serde_json::from_slice(&selected.stdout).map_err(|error| error.to_string())?;
        assert_eq!(ready["state"], "ready");
        assert_eq!(ready["owner"], "src/lib.rs::classify");
        assert_eq!(ready["test_name"], "classify_match_arm_test");
        assert_eq!(ready["written"], false);

        std::fs::write(root.join("src/lib.rs"), SOURCE).map_err(|error| error.to_string())?;
        let before = fixture_files(root)?;
        let mut command = kind_refusal_command(root, at, Some("match_arm"));
        command.arg("--write");
        let refused = run_bounded(command, root, "ambiguous-seams", Duration::from_mins(2))?;
        let stderr = String::from_utf8_lossy(&refused.stderr);
        let stdout = String::from_utf8_lossy(&refused.stdout);
        assert_eq!(refused.status.code(), Some(3), "{stdout}{stderr}");
        let (envelope, _) = split_refusal_envelope(&stdout, &stderr)?;
        assert_selector_refusal(&envelope, "selector_ambiguous");
        let reason = envelope["refusal"]["reason"]
            .as_str()
            .ok_or("missing refusal reason")?;
        assert!(
            reason.starts_with("src/lib.rs:3 holds more than one match_arm seam"),
            "{reason}"
        );
        let ids = reason
            .split("--seam-id ")
            .skip(1)
            .map(|id| id.trim_end_matches(", "))
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        let control_id = ready["seam_id"].as_str().ok_or("missing control seam ID")?;
        assert!(ids.contains(&control_id), "{reason}");
        assert_eq!(fixture_files(root)?, before);
        Ok(())
    })();
    let cleanup = scratch.cleanup();
    result.and(cleanup)
}

#[test]
fn kind_not_found_refusal_preserves_the_requested_probe_family() -> Result<(), String> {
    let scratch = kind_refusal_crate(KIND_REFUSAL_SOURCE)?;
    let root = &scratch.directory;
    assert_eq!(
        KIND_REFUSAL_SOURCE.lines().nth(1),
        Some("    if n > 3 { n } else { 0 }")
    );
    let predicate = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("predicate")),
        root,
        "predicate-control",
        Duration::from_mins(2),
    )?;
    assert!(
        predicate.status.success(),
        "the wrong-family subject must be stubbable: {}{}",
        String::from_utf8_lossy(&predicate.stdout),
        String::from_utf8_lossy(&predicate.stderr)
    );
    let document: serde_json::Value =
        serde_json::from_slice(&predicate.stdout).map_err(|error| error.to_string())?;
    assert_eq!(document["state"], "ready");
    assert_eq!(document["owner"], "src/lib.rs::plain");
    assert_eq!(document["test_name"], "plain_boundary_test");
    assert_eq!(document["written"], false);

    let refused = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("error_path")),
        root,
        "family-refusal",
        Duration::from_mins(2),
    )?;
    assert_eq!(refused.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let stdout = String::from_utf8_lossy(&refused.stdout);
    let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
    assert_eq!(envelope["kind"], "rust_test_stub");
    assert_eq!(envelope["state"], "refused");
    assert_eq!(envelope["refusal"]["kind"], "seam_not_found");
    assert!(
        envelope["refusal"]["reason"]
            .as_str()
            .map(|reason| reason.starts_with("no error_path seam"))
            .unwrap_or(false),
        "the envelope must echo the requested probe family: {stderr}"
    );
    assert!(
        prose.starts_with(
            "ripr: agent stub: no error_path seam ripr can stub is in the function at src/lib.rs:2; nearest: ",
        ),
        "the refusal must echo the requested probe family: {stderr}"
    );
    assert!(
        !prose.contains("no error_variant "),
        "the internal seam kind is not the requested family: {stderr}"
    );
    scratch.cleanup()
}

const STRONGLY_GRIPPED_CLAMP: &str = "pub fn clamp_to(x: i32) -> i32 {\n    if x >= 100 { 0 } else { x }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn at_boundary_clamps() {\n        assert_eq!(clamp_to(100), 0);\n        assert_eq!(clamp_to(99), 99);\n        assert_eq!(clamp_to(500), 0);\n    }\n}\n";

/// #7290: `ripr agent stub --at --kind` still yields a ready scaffold for a
/// seam inventory classifies `strongly_gripped`, and both JSON and human
/// output disclose that class. #8891: the disclosure names the real reason
/// (the seam is exposed; nothing was configured off), not the packet/brief
/// "configured off" wording.
#[test]
fn at_kind_stub_discloses_strongly_gripped_classification() -> Result<(), String> {
    let scratch = kind_refusal_crate(STRONGLY_GRIPPED_CLAMP)?;
    let root = &scratch.directory;
    assert_eq!(
        STRONGLY_GRIPPED_CLAMP.lines().nth(1),
        Some("    if x >= 100 { 0 } else { x }")
    );

    let json = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("predicate")),
        root,
        "strongly-gripped-json",
        Duration::from_mins(2),
    )?;
    assert!(
        json.status.success(),
        "a strongly gripped seam stays a ready stub: {}{}",
        String::from_utf8_lossy(&json.stdout),
        String::from_utf8_lossy(&json.stderr)
    );
    let document: serde_json::Value =
        serde_json::from_slice(&json.stdout).map_err(|error| error.to_string())?;
    assert_eq!(document["state"], "ready");
    assert_eq!(document["grip_class"], "strongly_gripped");
    assert_eq!(document["classification"], "exposed");
    let warnings = document["warnings"]
        .as_array()
        .ok_or_else(|| format!("warnings must be an array: {document}"))?;
    // The command names no old condition, which has its own warning (#21814).
    let (boundary, others): (Vec<_>, Vec<_>) = warnings
        .iter()
        .filter_map(serde_json::Value::as_str)
        .partition(|warning| warning.contains("--was"));
    assert_eq!(boundary.len(), 1, "{document}");
    assert_eq!(others.len(), 1, "{document}");
    let warning = others[0];
    assert!(
        warning.contains("is strongly_gripped")
            && warning.contains("existing tests already discriminate it"),
        "{warning}"
    );
    assert!(
        !warning.contains("configured off"),
        "nothing was configured off for an exposed seam: {warning}"
    );

    let mut human = ripr_command();
    human.args(["agent", "stub", "--root"]).arg(root).args([
        "--at",
        "src/lib.rs:2",
        "--kind",
        "predicate",
    ]);
    let human = run_bounded(
        human,
        root,
        "strongly-gripped-human",
        Duration::from_mins(2),
    )?;
    assert!(
        human.status.success(),
        "human ready path stays exit 0: {}{}",
        String::from_utf8_lossy(&human.stdout),
        String::from_utf8_lossy(&human.stderr)
    );
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(
        stdout.contains("is strongly_gripped")
            && stdout.contains("existing tests already discriminate it"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("configured off"),
        "nothing was configured off for an exposed seam: {stdout}"
    );
    assert!(
        stdout.contains("Test stub"),
        "scaffold text remains after the disclosure: {stdout}"
    );
    scratch.cleanup()
}

#[test]
fn kind_suffix_refusal_does_not_claim_filtered_family_is_absent() -> Result<(), String> {
    let scratch = Scratch::new()?;
    let root = &scratch.directory;
    let member = root.join("crates/a");
    std::fs::create_dir_all(member.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"3\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    let source = format!("{STRONGLY_GRIPPED_CLAMP}\npub fn other(n: u8) -> u8 {{ n + 1 }}\n");
    std::fs::write(member.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
    let other_line = source.lines().count();
    for (at, kind, owner) in [
        ("crates/a/src/lib.rs:2".to_string(), "predicate", "clamp_to"),
        (format!("src/lib.rs:{other_line}"), "return_value", "other"),
    ] {
        let ready = run_bounded(
            kind_refusal_command(root, &at, Some(kind)),
            root,
            owner,
            Duration::from_mins(2),
        )?;
        assert!(
            ready.status.success(),
            "{}",
            String::from_utf8_lossy(&ready.stderr)
        );
        let document: serde_json::Value =
            serde_json::from_slice(&ready.stdout).map_err(|error| error.to_string())?;
        assert_eq!(document["state"], "ready");
        assert_eq!(document["owner"], format!("crates/a/src/lib.rs::{owner}"));
        assert_eq!(document["written"], false);
        if kind == "predicate" {
            assert_eq!(document["grip_class"], "strongly_gripped");
        }
    }

    // The suffix uses reported gaps, which omit the existing gripped predicate.
    // Its empty nearest list cannot establish that the family has no seam.
    let before = fixture_files(root)?;
    let mut command = kind_refusal_command(root, "src/lib.rs:2", Some("predicate"));
    command.arg("--write");
    let refused = run_bounded(command, root, "filtered-family", Duration::from_mins(2))?;
    assert_eq!(refused.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let stdout = String::from_utf8_lossy(&refused.stdout);
    let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
    assert_selector_refusal(&envelope, "seam_not_found");
    assert_eq!(
        envelope["refusal"]["reason"],
        "no predicate reported gap is in the function at src/lib.rs:2; nearest: none"
    );
    assert!(prose.starts_with(
        "ripr: agent stub: no predicate reported gap is in the function at src/lib.rs:2; nearest: none. Run "
    ), "{prose}");
    assert_eq!(fixture_files(root)?, before);
    scratch.cleanup()
}

#[test]
fn kind_nearest_hint_filters_before_the_cap_and_recovers_the_error_stub() -> Result<(), String> {
    let scratch = kind_refusal_crate(KIND_NEAREST_SOURCE)?;
    let root = &scratch.directory;
    assert_eq!(
        KIND_NEAREST_SOURCE.lines().nth(1),
        Some("    if a > 1 && b > 2 && c > 3 && d > 4 && e > 5 && f > 6 { a } else { b }")
    );
    assert_eq!(
        KIND_NEAREST_SOURCE.lines().nth(6),
        Some("        return Err(E::Bad);")
    );
    // Six closer predicate seams make filtering after take(5) lose the
    // matching seam. The ready error control also identifies the seam:
    // a return-value seam shares line 7 and is not an error-path suggestion.
    let direct = run_bounded(
        kind_refusal_command(root, "src/lib.rs:7", Some("error_path")),
        root,
        "error-control",
        Duration::from_mins(2),
    )?;
    assert!(
        direct.status.success(),
        "the matching subject must be stubbable: {}{}",
        String::from_utf8_lossy(&direct.stdout),
        String::from_utf8_lossy(&direct.stderr)
    );
    let control: serde_json::Value =
        serde_json::from_slice(&direct.stdout).map_err(|error| error.to_string())?;
    assert_eq!(control["state"], "ready");
    assert_eq!(control["owner"], "src/lib.rs::fallible");
    assert_eq!(control["test_name"], "fallible_exact_error_variant");
    assert_eq!(control["written"], false);
    let expected_id = control["seam_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("the ready error control needs a seam ID: {control}"))?;
    let text = control["text"]
        .as_str()
        .ok_or_else(|| format!("the ready error control needs test text: {control}"))?;
    assert!(text.contains("let actual = fallible(input);"), "{text}");
    assert!(
        text.contains(
            "assert!(matches!(actual, Err(E::Bad { .. })), \"expected Err(E::Bad {{ .. }})\");",
        ),
        "the control observes the error variant, not a nearby predicate: {text}"
    );

    let refused = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("error_path")),
        root,
        "nearest-refusal",
        Duration::from_mins(2),
    )?;
    assert_eq!(refused.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let stdout = String::from_utf8_lossy(&refused.stdout);
    let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
    assert_eq!(envelope["refusal"]["kind"], "seam_not_found");
    let (_, tail) = prose
        .split_once("; nearest: ")
        .ok_or_else(|| format!("the refusal needs a nearest section: {stderr}"))?;
    let (nearest, _) = tail
        .split_once(". Run ")
        .ok_or_else(|| format!("the refusal needs its follow-up route: {stderr}"))?;
    assert_eq!(
        nearest,
        format!("src/lib.rs:7 (--seam-id {expected_id})"),
        "only the matching error seam may be suggested: {stderr}"
    );

    // Follow the actual emitted location with the original family.
    let (at, emitted_id) = nearest
        .split_once(" (--seam-id ")
        .ok_or_else(|| format!("the suggestion needs a location and seam ID: {nearest}"))?;
    let emitted_id = emitted_id
        .strip_suffix(')')
        .ok_or_else(|| format!("the suggestion needs a complete seam ID: {nearest}"))?;
    let recovered = run_bounded(
        kind_refusal_command(root, at, Some("error_path")),
        root,
        "nearest-recovery",
        Duration::from_mins(2),
    )?;
    assert!(
        recovered.status.success(),
        "the emitted location must recover with the same family: {}{}",
        String::from_utf8_lossy(&recovered.stdout),
        String::from_utf8_lossy(&recovered.stderr)
    );
    let recovered: serde_json::Value =
        serde_json::from_slice(&recovered.stdout).map_err(|error| error.to_string())?;
    assert_eq!(recovered["seam_id"], emitted_id);
    assert_eq!(
        recovered, control,
        "recovery must select the same error stub"
    );

    let repeated = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("error_path")),
        root,
        "nearest-repeat",
        Duration::from_mins(2),
    )?;
    assert_eq!(repeated.status.code(), Some(3));
    assert_eq!(repeated.stdout, refused.stdout);
    assert_eq!(repeated.stderr, refused.stderr);
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        KIND_NEAREST_SOURCE
    );
    scratch.cleanup()
}

#[test]
fn kind_not_found_without_a_matching_family_suggests_no_other_seams() -> Result<(), String> {
    const PLAIN_ONLY: &str = "pub fn plain(n: u8) -> u8 {\n    if n > 3 { n } else { 0 }\n}\n";
    let scratch = kind_refusal_crate(PLAIN_ONLY)?;
    let root = &scratch.directory;
    for (kind, label) in [
        (Some("predicate"), "predicate-control"),
        (None, "bare-control"),
    ] {
        let ready = run_bounded(
            kind_refusal_command(root, "src/lib.rs:2", kind),
            root,
            label,
            Duration::from_mins(2),
        )?;
        assert!(
            ready.status.success(),
            "the plain seam remains available to its family and bare selectors: {}{}",
            String::from_utf8_lossy(&ready.stdout),
            String::from_utf8_lossy(&ready.stderr)
        );
        let document: serde_json::Value =
            serde_json::from_slice(&ready.stdout).map_err(|error| error.to_string())?;
        assert_eq!(document["state"], "ready");
        assert_eq!(document["owner"], "src/lib.rs::plain");
        assert_eq!(document["test_name"], "plain_boundary_test");
        assert_eq!(document["written"], false);
    }

    let refused = run_bounded(
        kind_refusal_command(root, "src/lib.rs:2", Some("error_path")),
        root,
        "absent-family",
        Duration::from_mins(2),
    )?;
    assert_eq!(refused.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let stdout = String::from_utf8_lossy(&refused.stdout);
    let (envelope, prose) = split_refusal_envelope(&stdout, &stderr)?;
    assert_eq!(envelope["refusal"]["kind"], "seam_not_found");
    let (_, tail) = prose
        .split_once("; nearest: ")
        .ok_or_else(|| format!("the refusal needs a nearest section: {stderr}"))?;
    let (nearest, _) = tail
        .split_once(". Run ")
        .ok_or_else(|| format!("the refusal needs its follow-up route: {stderr}"))?;
    assert_eq!(
        nearest, "none",
        "a file with only other families must not offer their seams: {stderr}"
    );
    assert!(
        prose.starts_with(
            "ripr: agent stub: no error_path seam ripr can stub is in the function at src/lib.rs:2; nearest: none",
        ),
        "{stderr}"
    );
    scratch.cleanup()
}

// #7055 A1: this bridge consumes real review cards through first-action,
// using this file's existing bounded process and exclusive scratch owners.
fn repair_start_fixture(
    fixture: &str,
    test_file: &str,
    old: &str,
    new: &str,
) -> Result<Scratch, String> {
    let scratch = Scratch::new()?;
    let root = &scratch.directory;
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(fixture)
        .join("input");
    std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    for relative in ["Cargo.toml", "src/lib.rs", test_file] {
        let mut text = std::fs::read_to_string(source.join(relative))
            .map_err(|error| format!("read {fixture}/{relative}: {error}"))?;
        if relative == "Cargo.toml" {
            text.push_str("\n[workspace]\n");
        }
        std::fs::write(root.join(relative), text).map_err(|error| error.to_string())?;
    }
    let head =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    assert_eq!(
        head.matches(new).count(),
        1,
        "fixture change must be unique"
    );
    std::fs::write(root.join("src/lib.rs"), head.replace(new, old))
        .map_err(|error| error.to_string())?;
    git(root, root, &["init", "-q"])?;
    git(root, root, &["add", "Cargo.toml", "src", "tests"])?;
    git(root, root, &["commit", "-q", "-m", "base"])?;
    std::fs::write(root.join("src/lib.rs"), head).map_err(|error| error.to_string())?;
    git(root, root, &["add", "src/lib.rs"])?;
    git(root, root, &["commit", "-q", "-m", "change"])?;
    Ok(scratch)
}

fn repair_start_review(scratch: &Scratch) -> Result<serde_json::Value, String> {
    let root = &scratch.directory;
    let out = root.join("review.json");
    let mut command = ripr_command();
    isolate_from_outer_repo(&mut command)
        .current_dir(root)
        .env("RIPR_CACHE_DIR", root.join("fixture-cache"))
        .args(["review-comments", "--root"])
        .arg(root)
        .args(["--base", "HEAD~1", "--head", "HEAD", "--out"])
        .arg(&out);
    let output = run_bounded(command, root, "review", Duration::from_mins(2))?;
    assert!(
        output.status.success(),
        "review producer must complete: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&read_bounded_stream(&out)?)
        .map_err(|error| format!("parse real review cards: {error}"))
}

fn repair_start_action(
    scratch: &Scratch,
    guidance: &serde_json::Value,
    label: &str,
) -> Result<(serde_json::Value, String), String> {
    let root = &scratch.directory;
    let input = root.join("guidance.json");
    let out = root.join("action.json");
    let md = root.join("action.md");
    // A successful no-op must not inherit an earlier report.
    for path in [&out, &md] {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("remove owned report {}: {error}", path.display())),
        }
    }
    std::fs::write(
        &input,
        serde_json::to_vec(guidance).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let mut command = ripr_command();
    isolate_from_outer_repo(&mut command)
        .current_dir(root)
        .env("RIPR_CACHE_DIR", root.join("fixture-cache"))
        .args(["first-action", "--root"])
        .arg(root)
        .arg("--pr-guidance")
        .arg(&input)
        .arg("--out")
        .arg(&out)
        .arg("--out-md")
        .arg(&md);
    let output = run_bounded(command, root, label, Duration::from_mins(2))?;
    assert!(
        output.status.success(),
        "first-action must render a decision: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = serde_json::from_slice(&read_bounded_stream(&out)?)
        .map_err(|error| format!("parse first-action decision: {error}"))?;
    let markdown =
        String::from_utf8(read_bounded_stream(&md)?).map_err(|error| error.to_string())?;
    Ok((report, markdown))
}

/// Only the independently validated generation timestamp varies by call.
fn repair_start_semantic_report(report: &serde_json::Value) -> Result<serde_json::Value, String> {
    let generated = report["generated_at"]
        .as_str()
        .and_then(|value| value.strip_prefix("unix_ms:"))
        .ok_or_else(|| format!("report needs its actual generation timestamp: {report}"))?;
    let millis = generated
        .parse::<u128>()
        .map_err(|error| format!("invalid generation timestamp {generated}: {error}"))?;
    assert!(
        millis > 0,
        "the report must carry an actual generation timestamp"
    );
    let mut semantic = report.clone();
    semantic
        .as_object_mut()
        .ok_or("report must be an object")?
        .remove("generated_at")
        .ok_or("report must carry generated_at")?;
    Ok(semantic)
}

#[test]
fn first_action_real_repair_card_uses_neutral_rationale_and_recovers() -> Result<(), String> {
    let scratch = repair_start_fixture(
        "boundary_gap",
        "tests/pricing.rs",
        "amount > discount_threshold",
        "amount >= discount_threshold",
    )?;
    let root = &scratch.directory;
    let original = std::fs::read(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    let guidance = repair_start_review(&scratch)?;
    let cards = guidance["comments"]
        .as_array()
        .ok_or("producer has no comments array")?;
    let card = cards
        .iter()
        .find(|card| {
            card["owner"] == "src/lib.rs::discounted_total"
                && card["kind"] == "predicate_boundary"
                && card["seam"]["line"] == 2
        })
        .ok_or_else(|| format!("producer must emit the changed predicate card: {guidance}"))?;
    assert_eq!(card["grip_class"], "weakly_gripped");
    assert_eq!(card["gap_state"], "actionable");
    assert_eq!(card["seam"]["expression"], "amount >= discount_threshold");
    assert_eq!(
        card["missing_discriminator"],
        "discount_threshold (equality boundary)"
    );
    let repair = card["llm_guidance"]["repair_command"]
        .as_str()
        .filter(|command| !command.is_empty())
        .ok_or_else(|| format!("real card must carry an admitted repair start: {card}"))?;

    let (action, markdown) = repair_start_action(&scratch, &guidance, "action-first")?;
    assert_eq!(action["status"], "actionable");
    assert_eq!(action["action_kind"], "write_focused_test");
    assert_eq!(action["selected"]["source"], "pr_guidance");
    assert_eq!(action["selected"]["seam_id"], card["seam_id"]);
    assert_eq!(action["selected"]["path"], "src/lib.rs");
    assert_eq!(action["selected"]["line"], 2);
    assert_eq!(action["selected"]["classification"], "weakly_exposed");
    assert_eq!(
        action["selected"]["changed_behavior"],
        "amount >= discount_threshold"
    );
    assert_eq!(
        action["selected"]["missing_discriminator"],
        "discount_threshold (equality boundary)"
    );
    assert_eq!(action["commands"]["repair"], repair);
    for field in ["analysis_outcome", "verify"] {
        assert_eq!(
            action["commands"][field],
            card["llm_guidance"][format!("{field}_command")],
            "carried {field} command"
        );
    }
    assert_eq!(action["commands"]["receipt"], card["receipt_command"]);
    // Independently authored literal; no production vocabulary/helper oracle.
    assert_eq!(
        action["why"],
        "The review card identifies missing discriminator `discount_threshold (equality boundary)` and names its repair start."
    );
    assert_eq!(
        markdown.lines().find(|line| line.starts_with("- Why: ")),
        Some(
            "- Why: The review card identifies missing discriminator `discount_threshold (equality boundary)` and names its repair start.",
        )
    );
    assert!(
        !markdown.contains("a related test reaches this change"),
        "{markdown}"
    );
    let (repeated, repeated_md) = repair_start_action(&scratch, &guidance, "action-repeat")?;
    assert_eq!(
        repair_start_semantic_report(&repeated)?,
        repair_start_semantic_report(&action)?,
        "all fields except the validated timestamp must be deterministic"
    );
    assert_eq!(repeated_md, markdown);

    // Consumer-input recovery controls, preserving the real card's identity.
    for (blank, label) in [(false, "action-missing"), (true, "action-blank")] {
        let mut missing = guidance.clone();
        for bucket in ["comments", "summary_only"] {
            if let Some(cards) = missing
                .get_mut(bucket)
                .and_then(serde_json::Value::as_array_mut)
            {
                for card in cards {
                    if let Some(fields) = card["llm_guidance"].as_object_mut() {
                        fields.remove("repair_command");
                        if blank {
                            fields.insert("repair_command".to_string(), serde_json::json!("  "));
                        }
                    }
                }
            }
        }
        let (refused, refused_md) = repair_start_action(&scratch, &missing, label)?;
        assert_eq!(refused["status"], "missing_required_artifact");
        assert_eq!(refused["action_kind"], "generate_missing_artifact");
        assert!(refused["commands"].get("repair").is_none());
        assert!(!refused_md.contains("## Start Repair"));
    }
    let (recovered, recovered_md) = repair_start_action(&scratch, &guidance, "action-recovery")?;
    assert_eq!(
        repair_start_semantic_report(&recovered)?,
        repair_start_semantic_report(&action)?,
        "restored evidence recovers every field except the validated timestamp"
    );
    assert_eq!(recovered_md, markdown);
    assert_eq!(
        std::fs::read(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        original
    );
    scratch.cleanup()
}

#[test]
fn first_action_real_callee_only_wrapper_keeps_its_refusal() -> Result<(), String> {
    let scratch = repair_start_fixture(
        "wrapper_seam_callee_call_attribution",
        "tests/attribution.rs",
        "try_parse_summary(raw).map_err(Into::into)",
        "try_parse_summary(raw).map_err(|error| error.to_string().into())",
    )?;
    let root = &scratch.directory;
    let mut check = ripr_command();
    isolate_from_outer_repo(&mut check)
        .current_dir(root)
        .env("RIPR_CACHE_DIR", root.join("fixture-cache"))
        .args(["check", "--root"])
        .arg(root)
        .args(["--base", "HEAD~1", "--mode", "draft", "--json"]);
    let output = run_bounded(check, root, "callee-check", Duration::from_mins(2))?;
    assert!(
        output.status.success(),
        "actual callee-only analysis must complete: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let document: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("parse callee-only analysis: {error}"))?;
    let findings = document["findings"]
        .as_array()
        .ok_or("check has no findings array")?;
    let subjects: Vec<_> = findings
        .iter()
        .filter(|finding| {
            finding["probe"]["line"] == 14
                && finding["probe"]["expression"]
                    == "try_parse_summary(raw).map_err(|error| error.to_string().into())"
        })
        .collect();
    assert_eq!(subjects.len(), 2, "genuine wrapper subjects: {document}");
    assert!(
        subjects
            .iter()
            .any(|f| f["probe"]["family"] == "error_path")
    );
    assert!(
        subjects
            .iter()
            .any(|f| f["probe"]["family"] == "return_value")
    );
    for finding in subjects {
        assert_eq!(finding["classification"], "weakly_exposed");
        assert_eq!(finding["ripr"]["reach"]["state"], "weak");
        assert_eq!(
            finding["static_limit_kind"],
            "wrapper_error_binding_unresolved"
        );
        assert_eq!(finding["missing_discriminators"], serde_json::json!([]));
        let related = finding["related_tests"]
            .as_array()
            .ok_or("subject has no related tests")?;
        // The return-value probe emits one record per assertion. The
        // before-shadow test has two; that test-level association does
        // not prove its later shadowed assertion invokes the owner.
        let mut expected = vec![
            (
                "calls_callee_before_shadow_binding",
                "tests/attribution.rs",
                13,
                "assert_eq!(parsed.map(|n| n), Ok(3));",
            ),
            (
                "observes_callee_outcome",
                "tests/attribution.rs",
                4,
                "assert_eq!(parsed.map(|n| n), Ok(3));",
            ),
        ];
        match finding["probe"]["family"].as_str() {
            Some("error_path") => {}
            Some("return_value") => expected.push((
                "calls_callee_before_shadow_binding",
                "tests/attribution.rs",
                13,
                "assert_eq!(ignored, Ok(5));",
            )),
            other => return Err(format!("unexpected wrapper family: {other:?}")),
        }
        let mut actual = related
            .iter()
            .map(|test| {
                Ok::<_, String>((
                    test["name"].as_str().ok_or("related test has no name")?,
                    test["file"].as_str().ok_or("related test has no file")?,
                    test["line"].as_u64().ok_or("related test has no line")?,
                    test["oracle"]
                        .as_str()
                        .ok_or("related test has no oracle")?,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(
            actual, expected,
            "every genuine callee assertion record must match: {finding}"
        );
        for test in related {
            assert_eq!(test["relation_reason"], "seam_callee_call");
            assert_eq!(test["relation_confidence"], "medium");
        }
    }

    let guidance = repair_start_review(&scratch)?;
    // A genuine check Finding is not a RepoSeam card. Keep only actual
    // wrapper cards in this consumer control; no card is invented if the
    // producer refuses to render one.
    let mut wrapper_guidance = guidance.clone();
    for bucket in ["comments", "summary_only"] {
        let cards = wrapper_guidance[bucket]
            .as_array_mut()
            .ok_or_else(|| format!("producer has no {bucket} array"))?;
        cards.retain(|card| card["owner"] == "src/lib.rs::parse_summary");
        for card in cards {
            assert!(
                card["llm_guidance"]["repair_command"]
                    .as_str()
                    .is_none_or(|command| command.trim().is_empty()),
                "the currently limited wrapper must not carry a repair start: {card}"
            );
        }
    }
    // The wrapper line carries an error_variant card and a return_value card;
    // the brief ranks error_variant first on a shared line (#14702), so pick
    // the return_value card by kind rather than by position.
    let wrapper_card = ["comments", "summary_only"]
        .iter()
        .filter_map(|bucket| wrapper_guidance[*bucket].as_array())
        .flatten()
        .find(|card| card["kind"] == "return_value")
        .ok_or("producer must retain its genuine non-actionable wrapper card")?;
    assert_eq!(wrapper_card["owner"], "src/lib.rs::parse_summary");
    assert_eq!(wrapper_card["kind"], "return_value");
    assert_eq!(wrapper_card["grip_class"], "ungripped");
    assert_eq!(wrapper_card["seam"]["line"], 14);
    assert_eq!(
        wrapper_card["seam"]["expression"],
        "try_parse_summary(raw).map_err(|error| error.to_string().into())"
    );
    wrapper_card["seam_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("the genuine wrapper card must carry its identity")?;
    // The producer's "configured off for strongly_gripped" warnings name other
    // seams (lines 7, 8 and 10, not this card's line 14) and `suppressed[]` is
    // empty, so nothing is suppressed: the only card is a static limitation
    // with no repair start, which is a refusal, not an action. The report must
    // not call it "suppressed" (RIPR-SPEC-0020) and must not invent a repair.
    assert_eq!(wrapper_card["gap_state"], "static_limitation");
    assert_eq!(wrapper_guidance["suppressed"], serde_json::json!([]));
    let (action, markdown) = repair_start_action(&scratch, &wrapper_guidance, "callee-action")?;
    assert_eq!(action["schema_version"], "0.1");
    assert_eq!(action["kind"], "first_useful_action");
    assert!(action["commands"].get("repair").is_none(), "{action}");
    assert_eq!(action["status"], "no_actionable_seam", "{action}");
    assert_eq!(action["action_kind"], "no_action");
    assert_eq!(action["fallback"]["kind"], "no_actionable_seam");
    assert_eq!(
        action["why"],
        "Fresh inputs do not contain a PR-local actionable seam."
    );
    assert!(action["selected"].is_null(), "{action}");
    assert!(!markdown.contains("suppressed"), "{markdown}");
    assert!(!markdown.contains("## Start Repair"));
    scratch.cleanup()
}

/// Clears inherited repository selectors so a hook or wrapper that exports
/// them cannot redirect the fixture into the outer repository.
fn isolate_from_outer_repo(command: &mut Command) -> &mut Command {
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
}

/// Runs git in `repo`; its captured streams land in `scratch`, outside it.
fn git(scratch: &Path, repo: &Path, args: &[&str]) -> Result<(), String> {
    let mut git = Command::new("git");
    isolate_from_outer_repo(&mut git)
        .current_dir(repo)
        .args([
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            // Since Git 2.47 a commit detaches `git maintenance run --auto`,
            // which creates and deletes `.git/objects/maintenance.lock` after
            // the commit returns. `fixture_files` snapshots `.git`, so keep
            // fixture commits from leaving that running (#3742, #16575).
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args);
    let output = run_bounded(git, scratch, "git", Duration::from_secs(30))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// #5471: the stub resolver reads the file on disk. A committed-history
/// check reads HEAD content for a file with uncommitted edits, so the route
/// could stub an expression the finding never saw; it is not printed then.
#[test]
fn check_prints_no_stub_route_when_it_analyzed_other_bytes_than_the_disk() -> Result<(), String> {
    let scratch = Scratch::new()?;
    let streams = scratch.directory.clone();
    let root = streams.join("repo");
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_snapshot\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    let lib = root.join("src/lib.rs");
    let source = |op: &str| {
        format!(
            "pub fn fee(n: u32, cap: u32) -> u32 {{\n    if n {op} cap {{ cap }} else {{ n + 1 }}\n}}\n"
        )
    };
    std::fs::write(&lib, source(">")).map_err(|error| error.to_string())?;
    git(&streams, &root, &["init", "-q"])?;
    git(&streams, &root, &["add", "."])?;
    git(&streams, &root, &["commit", "-qm", "base"])?;
    std::fs::write(&lib, source(">=")).map_err(|error| error.to_string())?;
    git(&streams, &root, &["commit", "-qam", "change boundary"])?;
    let check = |root: &Path, extra: &[&str]| -> Result<String, String> {
        let mut check = ripr_command();
        isolate_from_outer_repo(&mut check)
            .args(["check", "--root"])
            .arg(root)
            .args(["--base", "HEAD~1"])
            .args(extra);
        let output = run_bounded(check, &streams, "check", Duration::from_mins(2))?;
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    };

    // Clean tree: HEAD is the disk, so the route is offered.
    let clean = check(&root, &[])?;
    assert!(clean.contains("src/lib.rs:2"), "{clean}");
    assert!(offers_stub(&clean), "{clean}");

    // An uncommitted edit with a forced committed-history read: HEAD was
    // analyzed, the disk differs. `--committed` is load-bearing: the
    // dirty-tree default would read the working tree (the disk) instead.
    std::fs::write(&lib, source("<")).map_err(|error| error.to_string())?;
    let dirty = check(&root, &["--committed"])?;
    assert!(dirty.contains("src/lib.rs:2"), "{dirty}");
    assert!(
        !offers_stub(&dirty) && !dirty.contains("No test stub here"),
        "a route over other bytes must not be offered: {dirty}"
    );
    scratch.cleanup()
}
/// #5453: a producer-admitted `new_integration_file` stub must compile under
/// the cargo command the CLI prints, including a `crate::` parameter type and
/// a crate-root `pub const` boundary. rustc-on-lib.rs cannot see this path.
#[test]
fn written_integration_stub_compiles_under_cargo_test_and_stops_at_its_own_todo()
-> Result<(), String> {
    const SOURCE: &str = r#"pub const LIMIT: u32 = 10;

pub struct Tag;

pub fn price(amount: u32, tag: crate::Tag) -> u32 {
    let _ = tag;
    if amount >= LIMIT { amount - 10 } else { amount }
}

pub mod extra {
    pub struct Unused;
}
"#;
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_integration\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n# Keep this scratch crate out of a parent Cargo workspace.\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), SOURCE).map_err(|error| error.to_string())?;
    std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/smoke.rs"),
        "#[test]\nfn crate_compiles() {}\n",
    )
    .map_err(|error| error.to_string())?;

    let line = SOURCE
        .lines()
        .position(|text| text.contains("amount >= LIMIT"))
        .map(|index| index + 1)
        .ok_or_else(|| "fixture has `amount >= LIMIT`".to_string())?;
    let mut stub = ripr_stub_write(&root, &format!("src/lib.rs:{line}"));
    // #13383: the selector emitted by check must share classified placement,
    // while the generated placeholder still fails as an unfinished test.
    stub.args(["--kind", "predicate"]);
    let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "stub: {stdout}{stderr}");
    let document: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("stub JSON: {error}: {stdout}"))?;
    assert_eq!(
        document["placement"]["kind"], "new_integration_file",
        "precondition: established tests/ layout must route to an integration file: {stdout}"
    );
    assert_eq!(document["written"], true, "{stdout}");
    let derived = document["derived_inputs"]
        .as_array()
        .ok_or_else(|| format!("derived_inputs: {stdout}"))?;
    assert!(
        derived
            .iter()
            .any(|value| value.as_str() == Some("amount = LIMIT")),
        "public const boundary must be a derived input: {stdout}"
    );
    let test_name = document["test_name"]
        .as_str()
        .ok_or_else(|| "test_name".to_string())?;
    let file = document["placement"]["file"]
        .as_str()
        .ok_or_else(|| "placement.file".to_string())?;
    assert_eq!(file, "tests/price.rs", "{stdout}");
    let written = std::fs::read_to_string(root.join(file)).map_err(|error| error.to_string())?;
    assert!(written.contains("use stub_integration::*;"), "{written}");
    assert!(
        written.contains("let amount: u32 = LIMIT;"),
        "public const boundary must remain a derived input: {written}"
    );
    assert!(
        written.contains("let tag: stub_integration::Tag = todo!("),
        "crate:: parameter types must rebase to the crate name: {written}"
    );
    assert!(
        !written.contains("crate::"),
        "leftover crate:: would name the test crate, not the library: {written}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        SOURCE,
        "an integration write must not touch the owner file"
    );

    let run = document["run_command"]
        .as_str()
        .ok_or_else(|| format!("run_command: {stdout}"))?;
    assert!(
        run.contains("--test price") && run.contains(test_name),
        "{run}"
    );
    let cargo = cargo_from_run_command(run, &root)?;
    let cargo_run = run_bounded(cargo, &root, "cargo-test", Duration::from_mins(2))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&cargo_run.stdout),
        String::from_utf8_lossy(&cargo_run.stderr)
    );
    if cargo_run.status.success() {
        return Err(format!(
            "the stub must fail at its labelled todo, but cargo test passed:\n{text}\n{written}"
        ));
    }
    if (text.contains("could not compile") || text.contains("error: "))
        && !text.contains("not yet implemented: ripr:")
    {
        return Err(format!(
            "the written stub must compile under cargo test:\n{text}\n{written}"
        ));
    }
    if !text.contains("not yet implemented: ripr:") {
        return Err(format!(
            "the stub must stop at its own todo: {text}\n{written}"
        ));
    }
    scratch.cleanup()?;
    Ok(())
}

/// #8741: when the gap's related test is an existing `tests/*.rs` file, the
/// stub is appended to that file (the only path the repair packet's edit cage
/// allows) instead of adding an inline module to the production file.
#[test]
fn stub_for_an_existing_integration_test_target_appends_to_that_file() -> Result<(), String> {
    const SOURCE: &str =
        "pub fn discount(qty: u32, rate: u32) -> u32 {\n    if qty > 10 { rate } else { 0 }\n}\n";
    const TEST: &str = "use stub_existing::discount;\n\n#[test]\nfn small() {\n    assert!(discount(5, 2) == 0);\n}\n";
    let scratch = Scratch::new()?;
    let root = scratch.directory.clone();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"stub_existing\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n# Keep this scratch crate out of a parent Cargo workspace.\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), SOURCE).map_err(|error| error.to_string())?;
    std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/discount.rs"), TEST).map_err(|error| error.to_string())?;

    let stub = ripr_stub_write(&root, "src/lib.rs:2");
    let output = run_bounded(stub, &root, "stub", Duration::from_mins(2))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "stub: {stdout}{stderr}");
    let document: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("stub JSON: {error}: {stdout}"))?;
    assert_eq!(
        document["placement"]["kind"], "existing_integration_file",
        "an existing tests/ target must receive the stub: {stdout}"
    );
    assert_eq!(
        document["placement"]["file"], "tests/discount.rs",
        "{stdout}"
    );
    assert_eq!(document["written"], true, "{stdout}");
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        SOURCE,
        "the production file must not be touched"
    );
    let test_name = document["test_name"]
        .as_str()
        .ok_or_else(|| "test_name".to_string())?;
    let written = std::fs::read_to_string(root.join("tests/discount.rs"))
        .map_err(|error| error.to_string())?;
    assert!(
        written.starts_with(TEST),
        "existing content kept:\n{written}"
    );
    assert!(
        written.contains(&format!("fn {test_name}(")) && written.contains("use stub_existing::*;"),
        "{written}"
    );
    assert!(
        !written.contains("mod ripr_tests"),
        "no inline module in the integration file: {written}"
    );

    let run = document["run_command"]
        .as_str()
        .ok_or_else(|| format!("run_command: {stdout}"))?;
    assert!(
        run.contains("--test discount") && run.contains(test_name),
        "{run}"
    );
    let cargo = cargo_from_run_command(run, &root)?;
    let cargo_run = run_bounded(cargo, &root, "cargo-test", Duration::from_mins(2))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&cargo_run.stdout),
        String::from_utf8_lossy(&cargo_run.stderr)
    );
    assert!(
        !cargo_run.status.success() && text.contains("not yet implemented: ripr:"),
        "the appended stub must compile and stop at its own todo:\n{text}\n{written}"
    );
    scratch.cleanup()?;
    Ok(())
}

const EXISTING_LIB: &str =
    "pub fn discount(qty: u32, rate: u32) -> u32 {\n    if qty > 10 { rate } else { 0 }\n}\n";
const EXISTING_TEST: &str =
    "use stub_existing::discount;\n\n#[test]\nfn small() {\n    assert!(discount(5, 2) == 0);\n}\n";

fn existing_target_scratch(
    manifest_tail: &str,
    lib_path: &str,
    lib: &str,
    test_path: &str,
    test: &str,
) -> Result<Scratch, String> {
    let scratch = Scratch::new()?;
    let root = &scratch.directory;
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"stub_existing\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{manifest_tail}\n# Keep this scratch crate out of a parent Cargo workspace.\n[workspace]\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    for (path, text) in [(lib_path, lib), (test_path, test)] {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(full, text).map_err(|error| error.to_string())?;
    }
    Ok(scratch)
}

/// #8794: edition 2015 disables legacy test auto-discovery once any explicit
/// `[[test]]` exists, so the file is not a registered target and no command is
/// offered; edition 2018+ still auto-discovers, and `autotests = true` restores
/// discovery in 2015. The human output says the file is not a registered target.
/// #15877: Cargo never builds the undiscovered `tests/discount.rs`, so it is not
/// a related test and the stub proposes a new file, which is equally unregistered.
#[test]
fn legacy_edition_discovery_fails_closed_and_controls_register() -> Result<(), String> {
    let other = "\n[[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
    // The fourth field leaves the root package out of `default-members`
    // (#17235): the printed run must name it with `-p` or Cargo looks for
    // the target in the default member instead.
    let cases = [
        ("2015", other.to_string(), false, false),
        ("2015", format!("autotests = true\n{other}"), true, false),
        ("2018", other.to_string(), true, false),
        ("2015", other.to_string(), false, true),
        // #17260: an edition inherited from `[workspace.package]` resolves
        // to 2015 the same way, so the unrelated `[[test]]` turns discovery
        // off and the undiscovered tests/discount.rs is not a target.
        ("workspace 2015", other.to_string(), false, false),
    ];
    for (edition, tail, registered, outside_defaults) in cases {
        let scratch = existing_target_scratch(
            &tail,
            "src/lib.rs",
            EXISTING_LIB,
            "tests/discount.rs",
            &format!("extern crate stub_existing;\n{EXISTING_TEST}"),
        )?;
        let root = &scratch.directory;
        let manifest = root.join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest).map_err(|error| error.to_string())?;
        std::fs::write(
            &manifest,
            match edition.strip_prefix("workspace ") {
                Some(inherited) => text
                    .replace("edition = \"2024\"", "edition.workspace = true")
                    .replace(
                        "\n[workspace]\n",
                        &format!(
                            "\n[workspace]\n\n[workspace.package]\nedition = \"{inherited}\"\n"
                        ),
                    ),
                None => text.replace("edition = \"2024\"", &format!("edition = \"{edition}\"")),
            },
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("tests/other.rs"), "#[test]\nfn unrelated() {}\n")
            .map_err(|error| error.to_string())?;
        if outside_defaults {
            let text = std::fs::read_to_string(&manifest).map_err(|error| error.to_string())?;
            std::fs::write(
                &manifest,
                text.replace(
                    "\n[workspace]\n",
                    "\n[workspace]\nmembers = [\"tools\"]\ndefault-members = [\"tools\"]\n",
                ),
            )
            .map_err(|error| error.to_string())?;
            std::fs::create_dir_all(root.join("tools/src")).map_err(|error| error.to_string())?;
            std::fs::write(
                root.join("tools/Cargo.toml"),
                "[package]\nname = \"tools\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .map_err(|error| error.to_string())?;
            std::fs::write(root.join("tools/src/lib.rs"), "").map_err(|error| error.to_string())?;
        }
        let mut registered_run = None;
        if !registered {
            let human = ripr_stub(root, "src/lib.rs:2");
            let out = run_bounded(human, root, "human-stub", Duration::from_mins(2))?;
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            assert!(
                out.status.success()
                    && text.contains(
                        "tests/discount_boundary.rs is not a registered cargo test target"
                    ),
                "{edition}: {text}"
            );
            // #16061: the line names the `[[test]]` entry that makes the
            // placed file build and the command that runs it afterwards.
            for expected in [
                "\n  [[test]]\n  name = \"discount_boundary\"\n  path = \"tests/discount_boundary.rs\"\n",
                "Then run it: cargo test --manifest-path ",
            ] {
                assert!(text.contains(expected), "{edition}: {expected:?} in {text}");
            }
            registered_run = text
                .lines()
                .find_map(|line| line.strip_prefix("Then run it: "))
                .map(ToString::to_string);
            let selects_package = registered_run
                .as_deref()
                .is_some_and(|run| run.contains(" -p stub_existing "));
            assert_eq!(selects_package, outside_defaults, "{edition}: {text}");
        }
        let document = stub_json(root, "src/lib.rs:2")?;
        let case = format!("{edition} {tail} outside_defaults={outside_defaults}: {document}");
        let placed = if registered {
            "tests/discount.rs"
        } else {
            "tests/discount_boundary.rs"
        };
        assert_eq!(document["placement"]["file"], placed, "{case}");
        if registered {
            let run = document["run_command"].as_str().ok_or(case.clone())?;
            assert!(run.contains("--test discount "), "{case}");
            let out = run_bounded(
                cargo_from_run_command(run, root)?,
                root,
                "cargo-test",
                Duration::from_mins(2),
            )?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                text.contains("not yet implemented: ripr:"),
                "{case}: {text}"
            );
        } else {
            assert!(document["run_command"].is_null(), "{case}");
            // #16061: a 2015 integration file is its own crate root and names
            // the library only after `extern crate`.
            assert!(
                document["text"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("extern crate stub_existing;\n")),
                "{case}"
            );
            // #16061: following the printed registration makes the placed
            // stub build and run under the printed command.
            let run = registered_run
                .ok_or_else(|| format!("{case}: the human stub printed no registered run line"))?;
            let manifest_text =
                std::fs::read_to_string(&manifest).map_err(|error| error.to_string())?;
            std::fs::write(
                &manifest,
                format!(
                    "{manifest_text}\n[[test]]\nname = \"discount_boundary\"\npath = \"tests/discount_boundary.rs\"\n"
                ),
            )
            .map_err(|error| error.to_string())?;
            let out = run_bounded(
                cargo_from_run_command(&run, root)?,
                root,
                "cargo-test-registered",
                Duration::from_mins(2),
            )?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                text.contains("not yet implemented: ripr:"),
                "{case}: {run}: {text}"
            );
        }
        scratch.cleanup()?;
    }
    Ok(())
}

fn stub_json(root: &Path, location: &str) -> Result<serde_json::Value, String> {
    let output = run_bounded(
        ripr_stub_write(root, location),
        root,
        "stub",
        Duration::from_mins(2),
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        return Ok(serde_json::json!({
            "refused": true,
            "output": format!("{stdout}{}", String::from_utf8_lossy(&output.stderr)),
        }));
    }
    serde_json::from_str(&stdout).map_err(|error| format!("stub JSON: {error}: {stdout}"))
}

fn count_fn(text: &str, name: &str) -> usize {
    text.matches(&format!("fn {name}(")).count()
}

/// A repeated `--write`, and a same-named test already in the target, must
/// never append a duplicate `fn` (which would break the target's compilation).
#[test]
fn stub_for_an_existing_integration_target_is_unique_within_that_file() -> Result<(), String> {
    let scratch = existing_target_scratch(
        "",
        "src/lib.rs",
        EXISTING_LIB,
        "tests/discount.rs",
        EXISTING_TEST,
    )?;
    let root = scratch.directory.clone();
    let first = stub_json(&root, "src/lib.rs:2")?;
    assert_eq!(first["placement"]["kind"], "existing_integration_file");
    let name = first["test_name"]
        .as_str()
        .ok_or_else(|| format!("test_name: {first}"))?
        .to_string();

    // Second write: cleanly refused, already present, or a distinct name -
    // never a duplicate. #14810: the stub's expected value is still an
    // unfilled `todo!()`, so the seam stays an open gap and the second write
    // reaches the #8891 "already written" path instead of refusing.
    let second = stub_json(&root, "src/lib.rs:2")?;
    let written = std::fs::read_to_string(root.join("tests/discount.rs"))
        .map_err(|error| error.to_string())?;
    assert_eq!(count_fn(&written, &name), 1, "duplicate fn:\n{written}");
    if second["refused"] != true && second["already_present"] != true {
        assert_ne!(second["test_name"], first["test_name"], "{second}");
        let compile = cargo_from_run_command(
            second["run_command"]
                .as_str()
                .unwrap_or("cargo test --test discount"),
            &root,
        )?;
        let out = run_bounded(compile, &root, "cargo-test", Duration::from_mins(2))?;
        let text = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            !text.contains("error["),
            "second write must compile:\n{text}"
        );
    }

    // A same-named test already present in the target is not shadowed.
    let collided = format!("{EXISTING_TEST}\n#[test]\nfn {name}() {{}}\n");
    std::fs::write(root.join("tests/discount.rs"), &collided).map_err(|error| error.to_string())?;
    let third = stub_json(&root, "src/lib.rs:2")?;
    let written = std::fs::read_to_string(root.join("tests/discount.rs"))
        .map_err(|error| error.to_string())?;
    assert_eq!(count_fn(&written, &name), 1, "collision:\n{written}");
    // The colliding fn has a different body, so a byte-identical render is
    // not on disk: `already_present` would be a dishonest answer here, and
    // the old `&& already_present != true` guard skipped the name check
    // entirely when it was set. The honest outcomes are a refusal or a
    // distinct name, and a distinct name must not be the colliding one.
    assert_ne!(third["already_present"], true, "{third}");
    if third["refused"] != true {
        assert_ne!(third["test_name"].as_str(), Some(name.as_str()), "{third}");
    }
    scratch.cleanup()?;
    Ok(())
}

/// Owners and targets the integration route cannot serve keep the old
/// placement (or refuse); the named target file is never appended to.
fn assert_not_appended(
    manifest_tail: &str,
    lib_path: &str,
    lib: &str,
    location: &str,
    test_path: &str,
    test: &str,
) -> Result<(), String> {
    let scratch = existing_target_scratch(manifest_tail, lib_path, lib, test_path, test)?;
    let root = scratch.directory.clone();
    let result = stub_json(&root, location)?;
    assert_ne!(
        result["placement"]["kind"], "existing_integration_file",
        "{test_path}: {result}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join(test_path)).map_err(|error| error.to_string())?,
        test,
        "{test_path} must be untouched: {result}"
    );
    scratch.cleanup()
}

/// #8794: `[[test]] name = "pricing" path = "tests/discount.rs"` registers the
/// file as `pricing`, so the printed command must say `--test pricing` and,
/// executed, must reach the stub's own todo (not "no test target named").
/// With `autotests = false` the explicit entry is still honored; without one
/// the file is no target at all and no command is printed.
#[test]
fn run_command_uses_the_effective_cargo_target_name() -> Result<(), String> {
    let renamed = "\n[[test]]\nname = \"pricing\"\npath = \"tests/discount.rs\"\n";
    for tail in [renamed.to_string(), format!("autotests = false\n{renamed}")] {
        let scratch = existing_target_scratch(
            &tail,
            "src/lib.rs",
            EXISTING_LIB,
            "tests/discount.rs",
            EXISTING_TEST,
        )?;
        let root = scratch.directory.clone();
        let document = stub_json(&root, "src/lib.rs:2")?;
        assert_eq!(
            document["placement"]["kind"], "existing_integration_file",
            "{document}"
        );
        let run = document["run_command"]
            .as_str()
            .ok_or_else(|| format!("run_command: {document}"))?;
        assert!(
            run.contains("--test pricing ") && !run.contains("--test discount"),
            "{run}"
        );
        let cargo = cargo_from_run_command(run, &root)?;
        let out = run_bounded(cargo, &root, "cargo-test", Duration::from_mins(2))?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out.status.success() && text.contains("not yet implemented: ripr:"),
            "the emitted command must run the stub under its renamed target:\n{text}"
        );
        scratch.cleanup()?;
    }

    // Under `autotests = false` with no `[[test]]`, `tests/discount.rs` is
    // not a Cargo target, so its tests never run and it is not a related
    // test (RIPR-SPEC-0356, #14972). The stub must not land there, and no
    // command may name it (`--test discount`, which cargo would reject).
    let scratch = existing_target_scratch(
        "autotests = false\n",
        "src/lib.rs",
        EXISTING_LIB,
        "tests/discount.rs",
        EXISTING_TEST,
    )?;
    let root = scratch.directory.clone();
    let document = stub_json(&root, "src/lib.rs:2")?;
    assert_eq!(
        document["placement"]["kind"], "new_inline_module",
        "{document}"
    );
    assert!(
        !document["run_command"]
            .as_str()
            .unwrap_or_default()
            .contains("--test discount"),
        "no command may name the unregistered file: {document}"
    );
    scratch.cleanup()
}

#[test]
fn stub_for_an_unservable_existing_target_keeps_the_old_placement() -> Result<(), String> {
    assert_not_appended(
        "",
        "src/lib.rs",
        &EXISTING_LIB.replace("pub fn", "pub(crate) fn"),
        "src/lib.rs:2",
        "tests/discount.rs",
        EXISTING_TEST,
    )?;
    assert_not_appended(
        "",
        "src/lib.rs",
        "pub mod inner {\n    pub fn discount(qty: u32, rate: u32) -> u32 {\n        if qty > 10 { rate } else { 0 }\n    }\n}\n",
        "src/lib.rs:3",
        "tests/discount.rs",
        EXISTING_TEST,
    )?;
    assert_not_appended(
        "",
        "src/main.rs",
        &format!("{EXISTING_LIB}fn main() {{}}\n"),
        "src/main.rs:2",
        "tests/discount.rs",
        EXISTING_TEST,
    )?;
    assert_not_appended(
        "",
        "src/lib.rs",
        EXISTING_LIB,
        "src/lib.rs:2",
        "tests/common/mod.rs",
        EXISTING_TEST,
    )?;
    Ok(())
}

fn cargo_from_run_command(run: &str, root: &Path) -> Result<Command, String> {
    let mut parts = run.split_whitespace();
    let program = parts
        .next()
        .ok_or_else(|| format!("empty run_command: {run}"))?;
    if program != "cargo" {
        return Err(format!("run_command must start with cargo, got {run}"));
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command
        .args(parts)
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TERM_COLOR", "never");
    Ok(command)
}

fn ripr_stub(root: &Path, at: &str) -> Command {
    let mut stub = Command::new(env!("CARGO_BIN_EXE_ripr"));
    stub.args(["agent", "stub", "--root"])
        .arg(root)
        .args(["--at", at]);
    stub
}

fn ripr_stub_write(root: &Path, at: &str) -> Command {
    let mut stub = ripr_stub(root, at);
    stub.args(["--write", "--json"]);
    stub
}

struct Scratch {
    directory: PathBuf,
    cleanup_attempted: bool,
}

fn io_error_at(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("{action} {}: {error}", path.display())
}

/// `.cargo/config.toml` force-redirects `TMPDIR` to `<workspace>/target`.
/// That directory is gitignored and absent in a fresh worktree whose build
/// output lives in another `CARGO_TARGET_DIR`.
fn ensure_scratch_parent(parent: &Path) -> Result<(), String> {
    std::fs::create_dir_all(parent)
        .map_err(|error| io_error_at("create scratch parent", parent, error))
}

fn create_exclusive_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir(path).map_err(|error| io_error_at("create exclusive scratch", path, error))
}

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self::create(
            fixture_temp_dir(),
            &format!(
                "ripr-agent-stub-compiles-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
        )
    }

    fn create(parent: impl AsRef<Path>, name: &str) -> Result<Self, String> {
        let parent = parent.as_ref();
        ensure_scratch_parent(parent)?;
        let directory = parent.join(name);
        // Own the directory exclusively; never adopt a preexisting one.
        create_exclusive_dir(&directory)?;
        let scratch = Self {
            directory,
            cleanup_attempted: false,
        };
        create_exclusive_dir(&scratch.directory.join("src"))?;
        Ok(scratch)
    }

    fn cleanup(mut self) -> Result<(), String> {
        self.cleanup_attempted = true;
        std::fs::remove_dir_all(&self.directory)
            .map_err(|error| format!("cleanup failed at {}: {error}", self.directory.display()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.cleanup_attempted {
            return;
        }
        if std::thread::panicking() {
            eprintln!(
                "retained failed stub fixture at {}",
                self.directory.display()
            );
            return;
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn unused_scratch_probe(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fixture_temp_dir().join(format!(
        "ripr-agent-stub-temp-root-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

struct RemovePath(PathBuf);

impl Drop for RemovePath {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn scratch_creates_a_missing_temp_parent() -> Result<(), String> {
    let root = unused_scratch_probe("missing");
    let _cleanup = RemovePath(root.clone());
    let parent = root.join("nested");
    assert!(
        !parent.exists(),
        "discriminator requires an absent parent: {}",
        parent.display()
    );
    let scratch = Scratch::create(&parent, "scratch")?;
    assert!(
        parent.is_dir(),
        "create_dir_all must materialize {}: missing parent is the #6712 repro",
        parent.display()
    );
    assert_eq!(scratch.directory, parent.join("scratch"));
    assert!(scratch.directory.join("src").is_dir());
    scratch.cleanup()
}

#[test]
fn scratch_reuses_an_existing_temp_parent() -> Result<(), String> {
    let parent = unused_scratch_probe("existing");
    let _cleanup = RemovePath(parent.clone());
    ensure_scratch_parent(&parent)?;
    let scratch = Scratch::create(&parent, "scratch")?;
    assert_eq!(scratch.directory, parent.join("scratch"));
    assert!(scratch.directory.join("src").is_dir());
    scratch.cleanup()
}

#[test]
fn scratch_refuses_to_adopt_a_preexisting_directory() -> Result<(), String> {
    let parent = unused_scratch_probe("exclusive");
    let _cleanup = RemovePath(parent.clone());
    let first = Scratch::create(&parent, "scratch")?;
    let error = match Scratch::create(&parent, "scratch") {
        Ok(unexpected) => {
            let path = unexpected.directory.display().to_string();
            unexpected.cleanup()?;
            return Err(format!("must not adopt a preexisting scratch at {path}"));
        }
        Err(error) => error,
    };
    assert!(
        error.contains(&first.directory.display().to_string()),
        "exclusive-create error must name the path, got {error}"
    );
    first.cleanup()
}

#[test]
fn scratch_names_the_path_when_the_temp_parent_is_a_file() -> Result<(), String> {
    let parent = unused_scratch_probe("file");
    let _cleanup = RemovePath(parent.clone());
    if let Some(temp_root) = parent.parent() {
        ensure_scratch_parent(temp_root)?;
    }
    std::fs::write(&parent, b"not a directory").map_err(|error| {
        io_error_at("write file standing in for scratch parent", &parent, error)
    })?;
    let error = match Scratch::create(&parent, "scratch") {
        Ok(unexpected) => {
            unexpected.cleanup()?;
            return Err(format!(
                "a file cannot be a scratch parent: {}",
                parent.display()
            ));
        }
        Err(error) => error,
    };
    assert!(
        error.contains(&parent.display().to_string()),
        "parent-is-file error must name the path, got {error}"
    );
    Ok(())
}

#[test]
fn exclusive_scratch_dir_error_names_the_path_when_parent_is_missing() -> Result<(), String> {
    let parent = unused_scratch_probe("enoent");
    let child = parent.join("child");
    assert!(
        !parent.exists(),
        "discriminator requires an absent parent: {}",
        parent.display()
    );
    let error = match create_exclusive_dir(&child) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&parent);
            return Err(format!(
                "create_dir cannot invent a missing parent: {}",
                child.display()
            ));
        }
        Err(error) => error,
    };
    assert!(
        error.contains(&child.display().to_string()),
        "bare ENOENT hid the missing path; got {error}"
    );
    Ok(())
}

const STREAM_LIMIT: u64 = 256 * 1024;

fn read_bounded_stream(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(STREAM_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > STREAM_LIMIT {
        return Err(format!(
            "stream {} exceeds {STREAM_LIMIT} bytes",
            path.display()
        ));
    }
    Ok(bytes)
}

/// File-backed streams avoid pipe backpressure; the shared process owner
/// terminates and reaps on timeout before the scratch directory is removed.
fn run_bounded(
    mut command: Command,
    root: &Path,
    label: &str,
    budget: Duration,
) -> Result<Output, String> {
    let stdout = root.join(format!("{label}.stdout"));
    let stderr = root.join(format!("{label}.stderr"));
    command
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&stdout).map_err(|error| error.to_string())?)
        .stderr(std::fs::File::create(&stderr).map_err(|error| error.to_string())?);
    let mut child =
        ripr::process_owner::OwnedProcess::spawn(command).map_err(|error| error.to_string())?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() >= budget {
            child.terminate_tree()?;
            return Err(format!(
                "{label} exceeded its {budget:?} budget; owned process terminated and reaped"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok(Output {
        status,
        stdout: read_bounded_stream(&stdout)?,
        stderr: read_bounded_stream(&stderr)?,
    })
}

/// The two headings `check` prints above a stub command.
const STUB_HEADINGS: [&str; 2] = [
    "Write a test for it:",
    "If no existing test covers it, start one:",
];

fn offers_stub(screen: &str) -> bool {
    STUB_HEADINGS.iter().any(|heading| screen.contains(heading))
}
