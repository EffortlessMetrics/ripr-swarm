//! Assertions that pass on both versions of a change and look like a pin of
//! it. Each reads `weakly_exposed`; the row beside it that does tell the
//! versions apart keeps `exposed`.
//!
//! - a brace in a string beside values the write never reaches (#20707)
//! - a `{:?}` rendering of an object the write never touches (#20713)
//! - one reading of one owner value on both sides (#20712)

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `source` with `«old||new»` read as `old` (`side` 0) or `new` (`side` 1).
fn version(source: &str, side: usize) -> Result<String, String> {
    let (head, rest) = source.split_once('«').ok_or("the edit is marked")?;
    let (edit, tail) = rest.split_once('»').ok_or("the edit is closed")?;
    let text = edit.split("||").nth(side).ok_or("the edit has two sides")?;
    Ok(format!("{head}{text}{tail}"))
}

/// A one-hunk diff between two versions of `src/lib.rs`.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let shared = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let most = old.len().min(new.len()) - shared;
    let trailing = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    let mut text = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new.len()
    );
    let mut push = |sign: char, lines: &[&str]| {
        for line in lines {
            text.push_str(&format!("{sign}{line}\n"));
        }
    };
    push(' ', &old[..shared]);
    push('-', &old[shared..old.len() - trailing]);
    push('+', &new[shared..new.len() - trailing]);
    push(' ', &old[old.len() - trailing..]);
    text
}

/// The class of the changed line's probe of `family` when the crate is `lib`
/// and its one inline test has the body `body`.
fn class_of(lib: &str, family: ProbeFamily, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-unobserved-change-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let source = format!(
        "{lib}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    let (old, new) = (version(&source, 0)?, version(&source, 1)?);
    let patch = diff(&old, &new);
    std::fs::create_dir_all(fixture.0.join("src")).map_err(|error| error.to_string())?;
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", new.as_str()),
        ("diff.patch", patch.as_str()),
    ] {
        std::fs::write(fixture.0.join(relative), text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == family)
        .ok_or_else(|| format!("no {family:?} probe: {:?}", output.findings))?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "t"),
        "the test must be related to the change: {finding:?}"
    );
    Ok(finding.class.clone())
}

fn assert_rows(
    lib: &str,
    family: ProbeFamily,
    expected: ExposureClass,
    bodies: &[&str],
) -> Result<(), String> {
    for body in bodies {
        assert_eq!(
            class_of(lib, family.clone(), body)?,
            expected,
            "{family:?} under: {body}"
        );
    }
    Ok(())
}

const BUF: &str = "\
#[derive(Default, Debug, PartialEq)]
pub struct Buf { cells: Vec<u32>, log: Vec<u32> }
#[derive(Default, Debug)]
pub struct Other(pub u32);
impl std::fmt::Display for Buf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, \"{}\", self.cells.len())
    }
}
impl Buf {
    pub fn name(&self) -> &'static str { \"{buf}\" }
    pub fn len(&self) -> usize { self.cells.len() }
    pub fn add(&mut self, value: u32) {
        self.cells.push(value);
«||        self.log.push(value);
»    }
}
";

#[test]
fn a_brace_in_a_string_is_not_a_whole_object_comparison() -> Result<(), String> {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        assert_rows(
            BUF,
            family,
            ExposureClass::WeaklyExposed,
            &[
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(s.name(), \"{buf}\");",
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(\"1\", format!(\"{}\", s));",
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(s.to_string(), \"1\");",
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(s.len(), 1);",
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(s.len(), 1, \"{:?}\", s);",
            ],
        )?;
    }
    Ok(())
}

#[test]
fn a_debug_rendering_of_another_object_observes_no_write() -> Result<(), String> {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        assert_rows(
            BUF,
            family,
            ExposureClass::WeaklyExposed,
            &[
                "let mut s = Buf::default();\n        s.add(1);\n        let o = Other(3);\n        assert_eq!(\"Other(3)\", format!(\"{:?}\", o));",
            ],
        )?;
    }
    Ok(())
}

/// The owner writes into a buffer the test lends it, or from its type's
/// `Display`; the rendered text is then the write itself.
#[test]
fn a_rendering_of_the_written_text_observes_the_write() -> Result<(), String> {
    const PUT: &str = "\
use std::fmt::Write;
pub fn put(out: &mut String, n: u32) {
«    out.push_str(\"a\");
||»    let _ = write!(out, \"{}\", n);
}
";
    const VERSION: &str = "\
use std::fmt;
pub struct Version { pub major: u64 }
fn emit(f: &mut fmt::Formatter<'_>, major: u64) -> fmt::Result {
«    f.write_str(\"v\")?;
||»    write!(f, \"{}\", major)
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { emit(f, self.major) }
}
pub const LUCKY: u8 = 7;
pub const FIRST: Version = Version { major: 7 };
impl Version {
    pub fn first() -> Self { FIRST }
    pub fn count(&self) -> u8 { 7 }
}
";
    assert_rows(
        PUT,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s), \"7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(\"7\", format!(\"{s}\"));",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{text}\", text = s), \"7\");",
        ],
    )?;
    assert_rows(
        PUT,
        ProbeFamily::CallDeletion,
        ExposureClass::WeaklyExposed,
        &[
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", 7), \"7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        let r = String::from(\"7\");\n        assert_eq!(format!(\"{}\", r), \"7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        s.clear();\n        s.push('7');\n        assert_eq!(format!(\"{}\", s), \"7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        s = String::from(\"7\");\n        assert_eq!(format!(\"{}\", s), \"7\");",
            "let mut s = String::new();\n        assert_eq!(format!(\"{}\", s), \"\");\n        put(&mut s, 7);",
        ],
    )?;
    assert_rows(
        VERSION,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let v = super::Version { major: 7 };\n        assert_eq!(format!(\"{}\", v), \"7\");",
            "let v = super::Version { major: 7 };\n        assert_eq!(format!(\"{v}\"), \"7\");",
            "assert_eq!(format!(\"{}\", Version::first()), \"7\");",
            "let _ = super::Version { major: 7 }.to_string();\n        assert_eq!(format!(\"{}\", FIRST), \"7\");",
        ],
    )?;
    assert_rows(
        VERSION,
        ProbeFamily::CallDeletion,
        ExposureClass::WeaklyExposed,
        &[
            "let v = super::Version { major: 7 };\n        let _ = v.to_string();\n        assert_eq!(format!(\"{}\", 7), \"7\");",
            "let v = super::Version { major: 7 };\n        let _ = v.to_string();\n        assert_eq!(format!(\"{}\", LUCKY), \"7\");",
            "let v = super::Version { major: 7 };\n        let _ = v.to_string();\n        assert_eq!(format!(\"{}\", Version::first().count()), \"7\");",
            "let v = super::Version { major: 7 };\n        let _ = v.to_string();\n        assert_eq!(format!(\"{}\", Version::first().major), \"7\");",
        ],
    )
}

/// The pushed value counts through a borrow, so the count shows the push.
#[test]
fn a_push_that_also_writes_elsewhere_keeps_its_observer() -> Result<(), String> {
    const COUNTED: &str = "\
#[derive(Default)]
pub struct Log { log: Vec<u32> }
#[derive(Debug, PartialEq)]
pub struct Receipt { pub n: u32 }
impl Log {
    pub fn add(&mut self, count: &mut u32) {
«||        self.log.push({ *count += 1; 7 });
»    }
    pub fn len(&self) -> usize { self.log.len() }
}
";
    assert_rows(
        COUNTED,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut count = 0;\n        let mut l = Log::default();\n        l.add(&mut count);\n        assert_eq!(Receipt { n: count }, Receipt { n: 1 });",
        ],
    )?;
    // The pushed value empties the buffer it is taken from.
    const TAKEN: &str = "\
#[derive(Default)]
pub struct Log { log: Vec<Vec<u32>> }
impl Log {
    pub fn add(&mut self, pending: &mut Vec<u32>) {
«||        self.log.push(std::mem::take(pending));
»    }
    pub fn len(&self) -> usize { self.log.len() }
}
";
    assert_rows(
        TAKEN,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut l = Log::default();\n        let batch = &mut Vec::from([1u32]);\n        l.add(batch);\n        assert_eq!(format!(\"{:?}\", batch), \"[]\");",
        ],
    )
}

/// A function between the test and the owner has to hand the buffer on.
#[test]
fn a_wrapper_that_keeps_the_buffer_to_itself_shows_no_write() -> Result<(), String> {
    const BAG: &str = "\
#[derive(Default)]
pub struct Bag { log: Vec<u32> }
impl Bag {
    pub fn update(&mut self) {
«||        self.log.push(1);
»    }
    pub fn len(&self) -> usize { self.log.len() }
}
pub fn run(bag: &mut Bag, out: &mut String) {
    bag.update();
    out.push_str(\"ok\");
}
";
    const TWO: &str = "\
pub fn put(out: &mut String, log: &mut String) {
«||    log.push_str(\"a\");
»    out.push_str(\"b\");
}
pub fn run(out: &mut String, log: &mut String) {
    put(out, log);
}
";
    for (lib, body, expected) in [
        (
            BAG,
            "let mut bag = Bag::default();\n        let mut s = String::new();\n        run(&mut bag, &mut s);\n        assert_eq!(format!(\"{}\", s), \"ok\");",
            false,
        ),
        (
            TWO,
            "let mut s = String::new();\n        let mut l = String::new();\n        run(&mut s, &mut l);\n        assert_eq!(format!(\"{}\", s), \"b\");",
            false,
        ),
        (
            TWO,
            "let mut s = String::new();\n        let mut l = String::new();\n        put(&mut s, &mut l);\n        assert_eq!(format!(\"{}\", s), \"b\");",
            false,
        ),
        (
            TWO,
            "let mut s = String::new();\n        let mut l = String::new();\n        run(&mut s, &mut l);\n        assert_eq!(format!(\"{}\", l), \"a\");",
            true,
        ),
    ] {
        let class = class_of(lib, ProbeFamily::CallDeletion, body)?;
        assert_eq!(
            class == ExposureClass::Exposed,
            expected,
            "{class:?}: {body}"
        );
    }
    Ok(())
}

/// The write reaches the compared value by a second step: the owner prints the
/// field into a buffer it was lent, another method copies it, or the workspace's own
/// `take` is the owner.
#[test]
fn a_write_that_travels_on_keeps_its_observer() -> Result<(), String> {
    const BAG: &str = "\
#[derive(Default)]
pub struct Bag { n: usize, log: Vec<u32> }
#[derive(Debug, PartialEq)]
pub struct Item { pub v: usize }
impl Bag {
    pub fn update(&mut self) {
«||        self.log.push(1);
»    }
    pub fn len(&self) -> usize { self.log.len() }
    pub fn sync(&mut self) { self.n = self.log.len(); }
}
";
    const TALLY: &str = "\
#[derive(Default)]
pub struct Bag { log: Vec<u32> }
impl Bag {
    pub fn tally(&mut self, out: &mut String) {
«||        self.log.push(1);
»        out.push_str(&self.log.len().to_string());
    }
}
";
    const TAKE: &str = "\
pub fn take(out: &mut String) {
«||    out.push_str(\"a\");
»}
";
    assert_rows(
        BAG,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut b = Bag::default();\n        b.update();\n        b.sync();\n        assert_eq!(Item { v: b.n }, Item { v: 1 });",
        ],
    )?;
    assert_rows(
        TALLY,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut b = Bag::default();\n        let mut s = String::new();\n        b.tally(&mut s);\n        assert_eq!(format!(\"{}\", s), \"1\");",
        ],
    )?;
    assert_rows(
        TAKE,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut s = String::new();\n        take(&mut s);\n        assert_eq!(format!(\"{}\", s), \"a\");",
        ],
    )
}

/// A rendered buffer the changed line does not write, and a value that only
/// comes out of the displayed type.
#[test]
fn a_rendering_of_other_text_observes_no_write() -> Result<(), String> {
    const STORE: &str = "\
#[derive(Default)]
pub struct Store { log: Vec<u32> }
pub struct Other;
impl Other {
    pub fn put(out: &mut String) { out.push('a'); }
}
impl Store {
    pub fn save(&mut self, _out: &mut String) {
«||        self.log.push(1);
»    }
    pub fn len(&self) -> usize { self.log.len() }
}
";
    const PUT: &str = "\
pub struct A;
pub struct B;
impl A {
    pub fn put(out: &mut String) {
«||        out.push_str(\"a\");
»    }
}
impl B {
    pub fn put(out: &mut String) { out.push_str(\"b\"); }
}
";
    for (lib, body) in [
        (
            STORE,
            "let mut st = Store::default();\n        let mut s = String::new();\n        st.save(&mut s);\n        assert_eq!(format!(\"{}\", s), \"\");",
        ),
        (
            PUT,
            "let mut s = String::new();\n        A::put(&mut s);\n        let mut t = String::new();\n        B::put(&mut t);\n        assert_eq!(format!(\"{}\", t), \"b\");",
        ),
    ] {
        assert_ne!(
            class_of(lib, ProbeFamily::CallDeletion, body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    assert_eq!(
        class_of(
            PUT,
            ProbeFamily::CallDeletion,
            "let mut s = String::new();\n        A::put(&mut s);\n        assert_eq!(format!(\"{}\", s), \"a\");",
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Two types have a `Display`; the change is in the one of `First`.
#[test]
fn a_rendering_of_another_type_observes_no_write() -> Result<(), String> {
    const TYPES: &str = "\
use std::fmt;
pub struct First { major: u64 }
pub struct Second { major: u64 }
impl First { pub fn of(major: u64) -> Self { First { major } } }
impl Second { pub fn of(major: u64) -> Self { Second { major } } }
impl fmt::Display for First {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
«        f.write_str(\"v\")?;
||»        write!(f, \"{}\", self.major)
    }
}
impl fmt::Display for Second {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, \"{}\", self.major) }
}
";
    for (name, expected) in [
        ("First", ExposureClass::Exposed),
        ("Second", ExposureClass::WeaklyExposed),
    ] {
        assert_rows(
            TYPES,
            ProbeFamily::CallDeletion,
            expected,
            &[&format!(
                "let _ = First::of(1).to_string();\n        let v = {name}::of(7);\n        assert_eq!(format!(\"{{}}\", v), \"7\");"
            )],
        )?;
    }
    Ok(())
}

#[test]
fn the_whole_receiver_still_observes_the_write() -> Result<(), String> {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        assert_rows(
            BUF,
            family,
            ExposureClass::Exposed,
            &[
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(format!(\"{:?}\", s), \"Buf { cells: [7], log: [7] }\");",
                "let mut s = Buf::default();\n        s.add(7);\n        assert_eq!(s, Buf { cells: vec![7], log: vec![7] });",
                "let mut s = Buf::default();\n        s.add(7);\n        let text = format!(\"{:?}\", s);\n        assert_eq!(text, \"Buf { cells: [7], log: [7] }\");",
            ],
        )?;
    }
    Ok(())
}

/// The text the owner wrote, in a buffer built or shown in ways that are not
/// followed: each row is red when the change is undone.
#[test]
fn a_rendered_buffer_is_credited_however_it_is_built_or_shown() -> Result<(), String> {
    const PUT: &str = "\
pub fn put(out: &mut String, n: u32) {
«    out.push_str(\"a\");
||»    out.push_str(&n.to_string());
}
";
    assert_rows(
        PUT,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut s: String = Default::default();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s), \"7\");",
            "let mut s: String = \"x\".into();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s), \"x7\");",
            "let mut s = format!(\"x\");\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s), \"x7\");",
            "let mut s;\n        s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s), \"7\");",
            "let mut s = String::new();\n        let o = &mut s;\n        put(o, 7);\n        assert_eq!(format!(\"{}\", s), \"7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"[{}]\", s), \"[7]\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{:>4}\", s), \"   7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}{}\", s, 1), \"71\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s.trim()), \"7\");",
            "let mut s = String::new();\n        put(&mut s, 7);\n        assert_eq!(format!(\"{}\", s.clone()), \"7\");",
        ],
    )
}

/// The written field read through `Deref`, `Index`, a rendering in a method
/// or in `Display`, and an iterator the owner drained.
#[test]
fn a_written_field_read_through_another_reader_keeps_its_credit() -> Result<(), String> {
    const BAG: &str = "\
#[derive(Default, Debug, PartialEq)]
pub struct Bag { pub n: u32, pub log: Vec<u32> }
#[derive(Debug, PartialEq)]
pub struct Item { pub v: u32 }
impl Bag {
    pub fn add(&mut self, v: u32) {
        self.n += 1;
«||        self.log.push(v);
»    }
    pub fn json(&self) -> String { format!(\"{{\\\"log\\\":{:?}}}\", self.log) }
}
impl std::ops::Deref for Bag {
    type Target = Vec<u32>;
    fn deref(&self) -> &Vec<u32> { &self.log }
}
impl std::fmt::Display for Bag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, \"{:?}\", self.log) }
}
";
    const INDEXED: &str = "\
#[derive(Default)]
pub struct Bag { log: Vec<u32> }
#[derive(Debug, PartialEq)]
pub struct Item { pub v: u32 }
impl Bag {
    pub fn add(&mut self, v: u32) {
«||        self.log.push(v);
»    }
}
impl std::ops::Index<usize> for Bag {
    type Output = u32;
    fn index(&self, i: usize) -> &u32 { self.log.get(i).unwrap_or(&0) }
}
";
    const DRAINED: &str = "\
#[derive(Default)]
pub struct Bag { log: Vec<u32> }
#[derive(Debug, PartialEq)]
pub struct Rest { pub next: Option<u32> }
impl Bag {
    pub fn add(&mut self, it: &mut std::vec::IntoIter<u32>) {
«||        self.log.extend(it);
»    }
}
";
    assert_rows(
        BAG,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut b = Bag::default();\n        b.add(7);\n        assert_eq!(Item { v: b.len() as u32 }, Item { v: 1 });",
            "let mut b = Bag::default();\n        b.add(7);\n        assert_eq!(b.json(), \"{\\\"log\\\":[7]}\");",
            "let mut b = Bag::default();\n        b.add(7);\n        assert_eq!(format!(\"{}\", b), \"[7]\");",
        ],
    )?;
    // The other field does not show the push.
    assert_rows(
        BAG,
        ProbeFamily::CallDeletion,
        ExposureClass::WeaklyExposed,
        &[
            "let mut b = Bag::default();\n        b.add(7);\n        assert_eq!(Item { v: b.n }, Item { v: 1 });",
        ],
    )?;
    assert_rows(
        INDEXED,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut b = Bag::default();\n        b.add(7);\n        assert_eq!(Item { v: b[0] }, Item { v: 7 });",
        ],
    )?;
    assert_rows(
        DRAINED,
        ProbeFamily::CallDeletion,
        ExposureClass::Exposed,
        &[
            "let mut b = Bag::default();\n        let mut it = vec![1u32].into_iter();\n        b.add(&mut it);\n        assert_eq!(Rest { next: it.next() }, Rest { next: None });",
        ],
    )
}

const MIB: &str = "\
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Size(pub u64);
impl Size {
    pub fn as_mb(self) -> u64 { self.0 / 1_000_000 }
    pub fn get(self) -> u64 { self.0 }
    pub fn scaled(self, by: u64) -> u64 { self.0 / by }
}
impl Size {
    pub fn mib(n: u64) -> Self {
        Size(n «/||*» 1_048_576)
    }
}
";
/// The same constructor of a type with two fields: one side can pin the other.
const PAIR: &str = "\
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Pair { left: u64, right: u64 }
impl Pair {
    pub fn left(self) -> u64 { self.left }
    pub fn right(self) -> u64 { self.right }
}
impl Pair {
    pub fn even(n: u64) -> Self {
        Pair { left: n, right: «n + 1||n» }
    }
}
";

#[test]
fn one_owner_value_on_both_sides_pins_nothing() -> Result<(), String> {
    assert_rows(
        MIB,
        ProbeFamily::ReturnValue,
        ExposureClass::WeaklyExposed,
        &[
            "assert_eq!(\n            Size::mib(4).scaled(1_000_000),\n            Size::mib(4).as_mb()\n        );",
            "assert_eq!(Size::mib(4).get(), Size::mib(4).0);",
        ],
    )
}

#[test]
fn a_written_value_or_a_second_field_still_pins_the_owner() -> Result<(), String> {
    assert_rows(
        MIB,
        ProbeFamily::ReturnValue,
        ExposureClass::Exposed,
        &["assert_eq!(Size::mib(4).as_mb(), 4);"],
    )?;
    assert_rows(
        PAIR,
        ProbeFamily::FieldConstruction,
        ExposureClass::Exposed,
        &["assert_eq!(Pair::even(4).left(), Pair::even(4).right());"],
    )
}

/// The two sides start from one owner value and compute different things from
/// it, so they part when the owner is wrong.
#[test]
fn two_different_readings_of_one_owner_value_pin_it() -> Result<(), String> {
    const TYPE: &str = "\
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Num(pub u64);
impl Num {
    pub fn get(self) -> u64 { self.0 }
    pub fn norm(self) -> Self { Num(self.0 % 360) }
    pub fn ceil(self) -> u64 { self.0.div_ceil(1024) }
    pub fn floor(self) -> u64 { self.0 / 1024 }
    pub fn clamped(self) -> u64 { self.0.min(100) }
}
";
    for (made, body) in [
        (
            "«n % 360||n»",
            "assert_eq!(Num::new(370).norm(), Num::new(370));",
        ),
        (
            "«n % 360||n»",
            "assert_eq!(Num::new(370).norm().get(), Num::new(370).get());",
        ),
        (
            "n * «1024||1000»",
            "assert_eq!(Num::new(3).ceil(), Num::new(3).floor());",
        ),
        (
            "«n.min(100)||n»",
            "assert_eq!(Num::new(200).get(), Num::new(200).clamped());",
        ),
    ] {
        let lib = format!(
            "{TYPE}impl Num {{\n    pub fn new(n: u64) -> Self {{\n        Num({made})\n    }}\n}}\n"
        );
        assert_rows(
            &lib,
            ProbeFamily::ReturnValue,
            ExposureClass::Exposed,
            &[body],
        )?;
    }
    Ok(())
}
