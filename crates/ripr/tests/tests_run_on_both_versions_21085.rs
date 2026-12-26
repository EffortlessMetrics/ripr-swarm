//! #21085: a function that returns a record kept `exposed` for a test whose
//! input gives the asserted part the same value on both versions. #21486: so
//! did an owner with a `let`, an early `return` or a loop.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(std::path::PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the line of `lib` that spells `new`, which spelled `old` before,
/// reads `exposed` under one test with the body `test`.
fn exposed(lib: &str, change: (&str, &str), test: &str) -> Result<bool, String> {
    exposed_beside("", lib, change, test)
}

/// The same with `more` as `src/more.rs`.
fn exposed_beside(
    more: &str,
    lib: &str,
    (old, new): (&str, &str),
    test: &str,
) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!("ripr-both-versions-{}-{sequence}", std::process::id());
    let repo = TempRepo(std::env::temp_dir().join(name));
    std::fs::create_dir(&repo.0).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        let path = repo.0.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())
    };
    let at = lib
        .lines()
        .position(|line| line.contains(new))
        .ok_or("no changed line")?;
    let count = lib.lines().count();
    let hunk = lib
        .lines()
        .enumerate()
        .map(|(index, line)| match index == at {
            true => format!("-{}\n+{line}\n", line.replace(new, old)),
            false => format!(" {line}\n"),
        });
    let hunk: String = hunk.collect();
    let head = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs";
    let diff = format!("{head}\n@@ -1,{count} +1,{count} @@\n{hunk}");
    let package = "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    let tests = format!(
        "{}\n#[test]\nfn checks() {{\n    {test}\n}}\n",
        imports(lib)
    );
    write("Cargo.toml", &format!("{package}\n[workspace]\n"))?;
    write("src/lib.rs", lib)?;
    write("src/more.rs", more)?;
    write("tests/it.rs", &tests)?;
    write("diff.patch", &diff)?;
    let findings: Vec<_> = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings
    .into_iter()
    .filter(|finding| finding.probe.location.line == at + 1)
    .collect();
    if findings.is_empty() {
        return Err(format!("no finding on the changed line of {lib}"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

/// One `use` for each public item, as a glob import names none of them.
fn imports(lib: &str) -> String {
    let items = lib.lines().filter_map(|line| {
        let mut kinds = ["struct ", "fn ", "const ", "mod "].iter();
        let item = line.strip_prefix("pub ")?;
        kinds.find_map(|kind| item.strip_prefix(kind))
    });
    let names = items.filter_map(|item| item.split([' ', '(', ';', ':', '<']).next());
    names
        .map(|name| {
            format!(
                "use app::{name};
"
            )
        })
        .collect()
}

const ROW: &str = "#[derive(Debug, Clone, PartialEq)]\npub struct Row { pub total: i32 }\n";

fn owner(before: &str, signature: &str, body: &str) -> String {
    format!("{ROW}\n{before}\npub fn f({signature} {{\n    {body}\n}}\n")
}

/// Each spelling of the owner beside a test on which both versions agree and
/// one that tells them apart.
#[test]
fn an_agreeing_input_is_not_exposed_and_a_separating_one_is() -> Result<(), String> {
    let plain = "a: i32, b: i32) -> Row";
    let sum = "Row { total: a + b }";
    let read = (
        "assert_eq!(f(11, 0).total, 11);",
        "assert_eq!(f(11, 22).total, 33);",
    );
    let taken_apart = (
        "let Row { total } = f(11, 0);\n    assert_eq!(total, 11);",
        "let Row { total } = f(11, 22);\n    assert_eq!(total, 33);",
    );
    let written = (
        "let mut v = f(11, 0);\n    v.total += 1;\n    assert_eq!(v.total, 12);",
        "let mut v = f(11, 22);\n    v.total += 1;\n    assert_eq!(v.total, 34);",
    );
    let unwrapped = (
        "assert_eq!(f(11, 0).unwrap().total, 11);",
        "assert_eq!(f(11, 22).unwrap().total, 33);",
    );
    let passed_back = (
        "assert_eq!(f(f(11, 0).total, 0).total, 11);",
        "assert_eq!(f(f(11, 1).total, 0).total, 12);",
    );
    let from_a_record = (
        "assert_eq!(f(P { x: 11 }, 0).total, 11);",
        "assert_eq!(f(P { x: 11 }, 22).total, 33);",
    );
    let result = "a: i32, b: i32) -> Result<Row, String>";
    let id = "fn id(x: i32) -> i32 {\n    x\n}\n";
    let zero = "const ZERO: i32 = 0;\n";
    let record = "pub struct P { pub x: i32 }\n";
    let change = ("- b", "+ b");
    for (before, signature, body, (agrees, separates)) in [
        ("", plain, sum, taken_apart),
        ("", plain, sum, written),
        ("", result, "Ok(Row { total: a + b })", unwrapped),
        ("", plain, sum, passed_back),
        ("", plain, "return Row { total: a + b };", read),
        (id, plain, "Row { total: id(a) + b }", read),
        (zero, plain, "Row { total: a + b + ZERO }", read),
        (
            record,
            "p: P, b: i32) -> Row",
            "Row { total: p.x + b }",
            from_a_record,
        ),
        (
            "",
            "a: u8, b: i32) -> Row",
            "Row { total: i32::from(a) + b }",
            read,
        ),
        ("", plain, "Row { total: (a + b) as u8 as i32 }", read),
    ] {
        let lib = owner(before, signature, body);
        assert!(!exposed(&lib, change, agrees)?, "{lib}{agrees}");
        assert!(exposed(&lib, change, separates)?, "{lib}{separates}");
    }
    Ok(())
}

/// What decides the outcome is not read, so the test keeps its credit.
#[test]
fn a_test_that_is_not_evaluated_keeps_its_credit() -> Result<(), String> {
    let lib = owner("", "a: i32, b: i32) -> Row", "return Row { total: a + b };");
    for test in [
        // Another call of the test tells the versions apart.
        "assert_eq!(f(11, 0).total, 11);\n    assert_eq!(f(11, 22).total, 33);",
        // `std::process::id()` is not read.
        "assert_eq!(f(11, std::process::id() as i32 * 0 + 22).total, 33);",
        // `Ok(Err(..))` fails the test.
        "assert_eq!(f(11, 0).total, 11);\n}\n#[test]\nfn sees() -> Result<Result<(), ()>, ()> {\n    Ok(if f(11, 22).total == 33 { Ok(()) } else { Err(()) })",
    ] {
        assert!(exposed(&lib, ("a - b", "a + b"), test)?, "{test}");
    }
    // What a record's own `drop` and `*` run is not read.
    let blind = "assert_eq!(f(11, 0).total, 11);";
    for item in [
        "impl Drop for Row { fn drop(&mut self) { assert!(self.total >= 0); } }",
        "impl std::ops::Deref for Row { type Target = i32; fn deref(&self) -> &i32 { &7 } }",
    ] {
        let lib = owner(
            item,
            "a: i32, b: i32) -> Row",
            "return Row { total: a + b };",
        );
        assert!(exposed(&lib, ("a - b", "a + b"), blind)?, "{item}");
    }
    // `a + b` and `b + a` agree everywhere: no test could tell them apart.
    assert!(exposed(&lib, ("b + a", "a + b"), blind)?);
    // The second test calls `add` without its name.
    let lib = "pub struct M { pub c: u8 }\nimpl std::ops::Add for M {\n    type Output = M;\n    fn add(self, o: M) -> M {\n        M { c: self.c * 3 + o.c }\n    }\n}\n";
    let test = "assert_eq!(M { c: 0 }.add(M { c: 1 }).c, 1);\n}\nuse std::ops::Add;\n#[test]\nfn separates() {\n    assert_eq!((M { c: 1 } + M { c: 1 }).c, 4);";
    assert!(exposed(lib, ("c * 2", "c * 3"), test)?);
    Ok(())
}

/// Another test may reach the owner through an item that is no function.
#[test]
fn an_owner_that_an_item_uses_keeps_its_credit() -> Result<(), String> {
    let lib = "pub fn f(a: i32, b: i32) -> i32 {\n    return a + b;\n}\n";
    let pointer = "fn(i32, i32) -> i32";
    for (item, in_test, call) in [
        ("pub use f as g;", "", "app::g"),
        (&format!("pub static T: {pointer} = f;"), "", "(app::T)"),
        ("", &format!("const F: {pointer} = f;"), "F"),
        // Files that are not indexed.
        ("", "mod fixtures;", "fixtures::f"),
        ("", "include!(\"more.inc\");", "more"),
        ("pub mod m { pub use super::f; }", "", ""),
    ] {
        let sees =
            format!("}}\n{in_test}\n#[test]\nfn sees() {{\n    assert_eq!({call}(1, 2), 3);");
        // Control: a plain import is no use of the owner.
        let sees = if call.is_empty() { "" } else { &sees };
        let test = format!("assert_eq!(f(1, 0), 1);\n{sees}");
        let read = exposed(&format!("{lib}{item}\n"), ("a - b", "a + b"), &test)?;
        assert_eq!(read, !call.is_empty(), "{item}{test}");
    }
    Ok(())
}

/// The old version read another constant, so the source of today does not say
/// what it returned.
#[test]
fn a_constant_that_the_diff_moves_is_not_read() -> Result<(), String> {
    let test = "assert_eq!(f(11, 0).total, 12);";
    let row = "pub struct Row { pub total: i32 }\n";
    let base = "const BASE: i32 = 1;";
    let f = "pub fn f(a: i32, b: i32) -> Row { return Row { total: a + b + BASE }; }";
    let moved = f.replace("a + b", "a - b");
    let old = format!("{} {moved}", base.replace('1', "2"));
    let new = format!("{base} {f}");
    assert!(exposed(&format!("{row}{new}\n"), (&old, &new), test)?);
    let old = format!("{moved} {}", base.replace('1', "2"));
    let new = format!("{f} {base}");
    assert!(exposed(&format!("{row}{new}\n"), (&old, &new), test)?);
    // On a line of its own the constant is the same on both versions.
    let lib = format!("{row}{base}\n{f}\n");
    assert!(!exposed(&lib, ("a - b", "a + b"), test)?);
    Ok(())
}

#[test]
fn the_smaller_of_two_plain_numbers_hides_a_changed_choice() -> Result<(), String> {
    let lib =
        "pub fn price(n: u32) -> u32 {\n    let r = if n > 2 { 4 } else { 9 };\n    r.min(n)\n}\n";
    let change = ("n > 8", "n > 2");
    assert!(exposed(lib, change, "assert_eq!(price(6), 4);")?);
    assert!(!exposed(lib, change, "assert_eq!(price(3), 3);")?);
    Ok(())
}

// #21486: an owner with an early `return`, a `let` or a loop.

const EARLY: &str = "pub fn f(a: i32, n: i32) -> i32 {
    if CHANGED {
        return 0;
    }
    a * n
}
";
const TOTAL: &str = "pub fn f(a: i32, n: i32) -> i32 {
    let total = a + n;
    if CHANGED { 5 } else { total }
}
";
const SUM: &str = "pub fn f(n: u32) -> u32 {
    let mut sum = 0;
    for i in 0..n {
        if CHANGED {
            sum += i;
        }
    }
    sum
}
";

const FIVE: (&str, &str) = ("n >= 5", "n > 5");

#[test]
fn a_test_on_which_both_versions_agree_is_not_credited() -> Result<(), String> {
    let totals = "assert_eq!(f(1, 0), 1);\n    assert_eq!(f(1, 4), 5);";
    for (owner, change, assertion) in [
        (EARLY, FIVE, "assert_eq!(f(0, 5), 0);"),
        (TOTAL, ("total > 6", "total > 5"), totals),
        (SUM, ("i > 3", "i >= 3"), "assert_eq!(f(3), 0);"),
        // Limits above the fixed inputs that the older comparison tries.
        (EARLY, ("n >= 50", "n > 50"), "assert_eq!(f(0, 50), 0);"),
        (TOTAL, ("total > 51", "total > 50"), totals),
    ] {
        let lib = owner.replace("CHANGED", change.1);
        assert!(!exposed(&lib, change, assertion)?, "{lib}{assertion}");
    }
    Ok(())
}

#[test]
fn a_test_on_which_they_differ_keeps_its_credit() -> Result<(), String> {
    let both = "assert_eq!(f(0, 5), 0);\n    assert_eq!(f(2, 5), 10);";
    // A call the run refuses leaves the reading as it was.
    let refused = EARLY.replace("    if", "    let a = a.isqrt();\n    if");
    for (owner, assertion) in [
        (EARLY, "assert_eq!(f(1, 5), 5);"),
        (EARLY, both),
        (&refused, "assert_eq!(f(1, 5), 5);"),
    ] {
        let lib = owner.replace("CHANGED", FIVE.1);
        assert!(exposed(&lib, FIVE, assertion)?, "{lib}{assertion}");
    }
    Ok(())
}

// #21580: a test that builds the receiver with a constructor.

const SET: &str = "#[derive(Default)]
pub struct Set { len: usize, rows: Vec<u8> }

impl Set {
    pub fn empty() -> Set {
        Set { len: 0, rows: Vec::new() }
    }

    pub fn one() -> Self {
        Self::with(1)
    }

    fn with(len: usize) -> Self {
        Self { len, ..Self::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.len <= 1
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

pub fn measure(set: Set, b: usize) -> usize {
    set.len + b
}
";

#[test]
fn a_constructor_the_file_declares_is_evaluated() -> Result<(), String> {
    let empty = ("len == 0", "len <= 1");
    let measure = ("set.len * b", "set.len + b");
    for (change, test, credited) in [
        (
            empty,
            "let subject: Set = Set::empty();\n    let actual = subject.is_empty();\n    assert_eq!(actual, true);",
            false,
        ),
        (
            empty,
            "let subject = Set::one();\n    assert_eq!(subject.is_empty(), true);",
            true,
        ),
        // The owner takes the record.
        (measure, "assert_eq!(measure(Set::empty(), 0), 0);", false),
        (measure, "assert_eq!(measure(Set::one(), 5), 6);", true),
        // `clear` leaves a length on which both versions agree.
        (
            empty,
            "let mut subject = Set::one();\n    subject.clear();\n    assert_eq!(subject.is_empty(), true);",
            false,
        ),
    ] {
        assert_eq!(exposed(SET, change, test)?, credited, "{test}");
    }
    Ok(())
}

/// The constructor that runs is not certain, or not the same on both versions.
#[test]
fn a_constructor_the_file_leaves_open_is_not_read() -> Result<(), String> {
    let test = "let subject = Set::empty();\n    assert_eq!(subject.is_empty(), true);";
    let change = ("len == 0", "len <= 1");
    assert!(!exposed(SET, change, test)?);
    let lib = SET.replace(
        "Set { len: 0, rows: Vec::new() }\n",
        "std::convert::identity(Set { len: 0, rows: Vec::new() })\n",
    );
    assert_ne!(lib, SET);
    assert!(exposed(&lib, change, test)?, "{lib}");
    Ok(())
}

// #21596: a test that passes a constant it imports.

const CUT: &str = "pub fn cut(x: u32) -> u32 {
    x / 3
}

pub const LOW: u32 = 0;
pub const HIGH: u32 = LOW + 6;

pub mod limits {
    pub const LEAST: u32 = 0;
    pub const MOST: u32 = 6;
}
";

/// Each spelling of the argument beside the constant on which the versions
/// agree and the one that tells them apart.
#[test]
fn an_imported_constant_is_read() -> Result<(), String> {
    for (test, agrees, separates) in [
        ("assert_eq!(cut(NAME), WANT);", "LOW", "HIGH"),
        ("assert_eq!(cut(NAME), WANT);", "app::LOW", "app::HIGH"),
        (
            "assert_eq!(cut(NAME), WANT);",
            "limits::LEAST",
            "limits::MOST",
        ),
        (
            "{ use limits::NAME as x; assert_eq!(cut(x), WANT); }",
            "LEAST",
            "MOST",
        ),
        (
            "{ use app::limits::{NAME}; assert_eq!(cut(NAME), WANT); }",
            "LEAST",
            "MOST",
        ),
    ] {
        let test_of = |name: &str, want: &str| test.replace("NAME", name).replace("WANT", want);
        let change = ("x / 2", "x / 3");
        let (agreeing, separating) = (test_of(agrees, "0"), test_of(separates, "2"));
        assert!(!exposed(CUT, change, &agreeing)?, "{agreeing}");
        assert!(exposed(CUT, change, &separating)?, "{separating}");
    }
    Ok(())
}

/// The name means something the owner's file does not hold, or more than one
/// thing.
#[test]
fn a_constant_that_the_imports_leave_open_is_not_read() -> Result<(), String> {
    for test in [
        "mod q { pub const LEAST: u32 = 0; }\n    use q::LEAST;\n    assert_eq!(cut(LEAST), 0);",
        "#[cfg(all())]\n    use app::limits::LEAST;\n    assert_eq!(cut(LEAST), 0);",
        "assert_eq!(cut(std::primitive::u32::MIN), 0);",
    ] {
        assert!(exposed(CUT, ("x / 2", "x / 3"), test)?, "{test}");
    }
    Ok(())
}

// #21597: a changed condition, and another type's method of the same name.

const METERS: &str = "pub trait Scaled { fn scaled(&self, x: u32) -> u32; }
pub struct Buffer;
pub struct Flag { k: u32 }

impl Buffer {
    pub fn new() -> Buffer {
        Buffer
    }
}

impl Scaled for Buffer {
    fn scaled(&self, x: u32) -> u32 {
        if x >= 5 { 10 } else { 20 }
    }
}

impl Flag {
    pub fn new(k: u32) -> Self {
        Self { k }
    }
}

impl Scaled for Flag {
    fn scaled(&self, x: u32) -> u32 {
        x + 5 + self.k
    }
}
";

#[test]
fn a_method_of_another_type_does_not_check_a_changed_condition() -> Result<(), String> {
    let inherent = METERS
        .replace(
            "pub trait Scaled { fn scaled(&self, x: u32) -> u32; }\n",
            "",
        )
        .replace("impl Scaled for", "impl")
        .replace("    fn scaled", "    pub fn scaled");
    let change = ("x > 5", "x >= 5");
    for (lib, import) in [(METERS, "use app::Scaled;\n    "), (inherent.as_str(), "")] {
        for (test, credited) in [
            (
                "let _ = real.scaled(5);\n    assert_eq!(\"abc\".len(), 3);\n    let other = Flag::new(0);\n    assert_eq!(other.scaled(5), 10);",
                false,
            ),
            (
                "let _ = real.scaled(5);\n    assert_eq!(Flag::new(0).scaled(5), 10);",
                false,
            ),
            // Both versions return 10 at 6.
            ("assert_eq!(real.scaled(6), 10);", false),
            (
                "assert_eq!(real.scaled(5), 10);\n    assert_eq!(Flag::new(0).scaled(5), 10);",
                true,
            ),
        ] {
            let test = format!("{import}let real = Buffer::new();\n    {test}");
            assert_eq!(exposed(lib, change, &test)?, credited, "{lib}{test}");
        }
    }
    // A changed value, beside the same kind of assertion.
    let change = ("x + x + self.k", "x + 5 + self.k");
    for (test, credited) in [
        ("assert_eq!(Flag::new(0).scaled(5), 10);", false),
        ("assert_eq!(Flag::new(0).scaled(4), 9);", true),
    ] {
        let test = format!("{test}\n    assert_eq!(Buffer::new().scaled(5), 10);");
        assert_eq!(exposed(&inherent, change, &test)?, credited, "{test}");
    }
    Ok(())
}

// #21639: the methods of a text.

#[test]
fn a_text_that_both_versions_treat_alike_is_not_exposed() -> Result<(), String> {
    for (returns, change, agrees, separates) in [
        (
            "&str",
            ("s.trim()", "s.trim_start()"),
            ("  a", "\"a\""),
            ("  a ", "\"a \""),
        ),
        (
            "String",
            ("s.to_string()", "s.to_lowercase()"),
            ("abc", "\"abc\""),
            ("ABc", "\"abc\""),
        ),
        (
            "Option<&str>",
            ("s.split('/').next()", "s.rsplit('/').next()"),
            ("abc", "Some(\"abc\")"),
            ("a/b", "Some(\"b\")"),
        ),
        (
            "Option<&str>",
            ("s.split(\"--\").next()", "s.split(\"--\").last()"),
            ("abc", "Some(\"abc\")"),
            ("a--b", "Some(\"b\")"),
        ),
        (
            "String",
            ("s.trim_end().to_string()", "s.trim().to_string()"),
            ("ab ", "\"ab\""),
            (" ab", "\"ab\""),
        ),
    ] {
        let lib = format!(
            "pub fn cut(s: &str) -> {returns} {{\n    {}\n}}\n",
            change.1
        );
        for ((input, expected), credited) in [(agrees, false), (separates, true)] {
            let test = format!("assert_eq!(cut({input:?}), {expected});");
            assert_eq!(exposed(&lib, change, &test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

/// The shape of globset's `file_name`: the test's local has the name of the
/// returned one, and the changed line is behind a condition the input misses.
#[test]
fn a_returned_part_of_a_text_is_not_checked_by_another_branch() -> Result<(), String> {
    let lib = "pub fn last_part(path: &str) -> Option<&str> {
    let got = path.rsplit('/').next()?;
    if got.is_empty() {
        return None;
    }
    Some(got)
}
";
    let test = "let got = last_part(\"a/b\");\n    assert_eq!(got, Some(\"b\"));";
    assert!(!exposed(lib, ("return Some(got)", "return None"), test)?);
    Ok(())
}

/// A method that is not read, and one that a local iterator is changed by.
#[test]
fn a_text_that_is_not_evaluated_keeps_its_reading() -> Result<(), String> {
    for (body, change) in [
        (
            "s.trim_start().escape_debug().to_string()",
            ("s.trim()", "s.trim_start()"),
        ),
        (
            "let mut parts = s.split(' ');\n    parts.next();\n    parts.next().unwrap_or(s).trim_start().to_string()",
            (".trim()", ".trim_start()"),
        ),
    ] {
        let lib = format!("pub fn cut(s: &str) -> String {{\n    {body}\n}}\n");
        let test = "assert_eq!(cut(\"abc\"), \"abc\");";
        assert!(exposed(&lib, change, test)?, "{lib}");
    }
    Ok(())
}

// #21646: lists, iterators and closures.

#[test]
fn a_list_that_both_versions_treat_alike_is_not_exposed() -> Result<(), String> {
    for (signature, change, agrees, separates) in [
        (
            "v: &[i32]) -> Option<i32>",
            ("v.first().copied()", "v.last().copied()"),
            ("&[3]", "Some(3)"),
            ("&[3, 4]", "Some(4)"),
        ),
        (
            "v: &[i32]) -> i32",
            ("v[0]", "v[v.len() - 1]"),
            ("&[3]", "3"),
            ("&[3, 4]", "4"),
        ),
        (
            "v: &[i32]) -> Vec<i32>",
            ("v.to_vec()", "v.iter().rev().copied().collect()"),
            ("&[3]", "vec![3]"),
            ("&[3, 4]", "vec![4, 3]"),
        ),
        (
            "v: &[i32]) -> Vec<i32>",
            (
                "v.iter().map(|x| x * 2).collect()",
                "v.iter().map(|x| x + 2).collect()",
            ),
            ("&[2]", "vec![4]"),
            ("&[3]", "vec![5]"),
        ),
        (
            "v: &[&str]) -> String",
            ("v.concat()", "v.join(\"-\")"),
            ("&[\"a\"]", "\"a\""),
            ("&[\"a\", \"b\"]", "\"a-b\""),
        ),
        (
            "v: &str) -> String",
            ("v.chars().rev().collect()", "v.chars().collect()"),
            ("\"a\"", "\"a\""),
            ("\"ab\"", "\"ab\""),
        ),
    ] {
        let lib = format!("pub fn pick({signature} {{\n    {}\n}}\n", change.1);
        for ((input, expected), credited) in [(agrees, false), (separates, true)] {
            let test = format!("assert_eq!(pick({input}), {expected});");
            assert_eq!(exposed(&lib, change, &test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

#[test]
fn a_list_built_in_place_is_evaluated() -> Result<(), String> {
    let lib = "pub fn long_ones(words: &[&str], least: usize) -> String {
    let mut found = Vec::new();
    for word in words {
        if word.len() >= least {
            found.push(word.to_string());
        }
    }
    found.sort();
    found.join(\"-\")
}
";
    let change = ("found.concat()", "found.join(\"-\")");
    for (words, expected, credited) in [
        ("\"b\", \"abd\"", "abd", false),
        ("\"b\", \"abd\", \"abc\"", "abc-abd", true),
    ] {
        let test = format!("assert_eq!(long_ones(&[{words}], 2), {expected:?});");
        assert_eq!(exposed(lib, change, &test)?, credited, "{test}");
    }
    Ok(())
}

/// The versions agree everywhere, a set has an order of its own, or a method
/// is not read.
#[test]
fn a_list_that_is_not_evaluated_keeps_its_reading() -> Result<(), String> {
    for (returns, change, expected) in [
        (
            "Vec<i32>",
            ("v.to_vec()", "v.iter().copied().collect()"),
            "vec![3]",
        ),
        (
            "std::collections::HashSet<i32>",
            (
                "v.iter().copied().collect()",
                "v.iter().rev().copied().collect()",
            ),
            "std::collections::HashSet::from([3])",
        ),
        (
            "Vec<i32>",
            (
                "v.iter().copied().rev().collect()",
                "v.iter().copied().cycle().take(1).collect()",
            ),
            "vec![3]",
        ),
    ] {
        let lib = format!(
            "pub fn pick(v: &[i32]) -> {returns} {{\n    {}\n}}\n",
            change.1
        );
        let test = format!("assert_eq!(pick(&[3]), {expected});");
        assert!(exposed(&lib, change, &test)?, "{lib}{test}");
    }
    Ok(())
}

// #21653: functions that write their object or a `&mut` argument.

const STORE: &str = "#[derive(Debug, Clone, Default, PartialEq)]
pub struct Store { pub items: Vec<i32>, pub name: String, pub n: i32, pub on: bool, pub spare: u8 }

impl Store {
    pub fn change(&mut selfSIGNATURE {
        BODY
    }
}
";

#[test]
fn a_write_that_both_versions_make_alike_is_not_exposed() -> Result<(), String> {
    for (signature, change, agrees, separates) in [
        (
            ", x: i32)",
            ("self.items.push(x);", "self.items.insert(0, x);"),
            "s.change(5);\n    assert_eq!(s.items, vec![5]);",
            "s.items = vec![1];\n    s.change(5);\n    assert_eq!(s.items, vec![5, 1]);",
        ),
        (
            ")",
            ("self.items.sort();", "self.items.reverse();"),
            "s.items = vec![2, 1];\n    s.change();\n    assert_eq!(s.items, vec![1, 2]);",
            "s.items = vec![1, 3, 2];\n    s.change();\n    assert_eq!(s.items, vec![2, 3, 1]);",
        ),
        (
            ", x: &str)",
            ("self.name.push_str(x);", "self.name.push_str(x.trim());"),
            "s.change(\"a\");\n    assert_eq!(s.name, \"a\");",
            "s.change(\" a\");\n    assert_eq!(s.name, \"a\");",
        ),
    ] {
        let lib = STORE
            .replace("SIGNATURE", signature)
            .replace("BODY", change.1);
        for (test, credited) in [(agrees, false), (separates, true)] {
            let test = format!("let mut s = Store::default();\n    {test}");
            assert_eq!(exposed(&lib, change, &test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

#[test]
fn a_mutable_argument_is_written_back() -> Result<(), String> {
    let lib = "pub fn add(list: &mut Vec<i32>, x: i32) {
    list.insert(0, x);
    let mut spare = Vec::new();
    twice(&mut spare);
    twice(list);
}

fn twice(list: &mut Vec<i32>) {
    for at in 0..list.len() {
        list[at] *= 2;
    }
}
";
    let change = ("list.push(x)", "list.insert(0, x)");
    for (start, after, credited) in [
        ("vec![]", "vec![2]", false),
        ("vec![3]", "vec![2, 6]", true),
    ] {
        let test = format!(
            "let mut list = {start};\n    add(&mut list, 1);\n    assert_eq!(list, {after});"
        );
        assert_eq!(exposed(lib, change, &test)?, credited, "{test}");
    }
    Ok(())
}

// #21656: decimals, characters, tuples and parsed texts.
#[test]
fn a_decimal_character_tuple_or_parse_that_agrees_is_not_exposed() -> Result<(), String> {
    for (signature, change, agrees, separates) in [
        (
            "(a: f64) -> f64",
            ("a * 1.1", "a * 1.2"),
            "assert_eq!(value(0.0), 0.0);",
            "assert_eq!(value(10.0), 12.0);",
        ),
        (
            "(a: f32) -> f32",
            ("a * 2.0", "a + 2.0"),
            "assert_eq!(value(2.0), 4.0);",
            "assert_eq!(value(3.0), 5.0);",
        ),
        (
            "(a: f64) -> f64",
            ("(a * 100.0).floor() / 100.0", "(a * 100.0).round() / 100.0"),
            "assert_eq!(value(1.5), 1.5);",
            "assert_eq!(value(1.006), 1.01);",
        ),
        (
            "(v: &[f64]) -> f64",
            (
                "v.iter().sum::<f64>() * 1.0",
                "v.iter().sum::<f64>() / v.len() as f64",
            ),
            "assert_eq!(value(&[2.0]), 2.0);",
            "assert_eq!(value(&[2.0, 4.0]), 3.0);",
        ),
        (
            "(c: char) -> char",
            ("c.to_ascii_uppercase()", "c.to_ascii_lowercase()"),
            "assert_eq!(value('5'), '5');",
            "assert_eq!(value('A'), 'a');",
        ),
        (
            "(a: (i32, i32)) -> i32",
            ("a.0", "a.1"),
            "assert_eq!(value((1, 1)), 1);",
            "assert_eq!(value((1, 2)), 2);",
        ),
        (
            "(s: &str) -> Option<i32>",
            ("s.parse().ok()", "s.trim().parse().ok()"),
            "assert_eq!(value(\"5\"), Some(5));",
            "assert_eq!(value(\" 5\"), Some(5));",
        ),
    ] {
        let lib = format!("pub fn value{signature} {{\n    {}\n}}\n", change.1);
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    // The same sum in another order is no change that a test could notice.
    let change = ("a + b + 0.1", "0.1 + b + a");
    let lib = format!(
        "pub fn value(a: f64, b: f64) -> f64 {{\n    {}\n}}\n",
        change.1
    );
    assert!(exposed(&lib, change, "assert_eq!(value(1.0, 2.0), 3.1);")?);
    Ok(())
}

// #21660: enums of the file, `matches!`, arrays and `Box`.

const SHAPES: &str = "#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind { Low, High }

#[derive(Debug, Clone, PartialEq)]
pub enum Shape { Square(i32), Rect { w: i32, h: i32 } }

pub fn valueSIGNATURE {
    BODY
}
";

#[test]
fn an_enum_array_or_box_that_agrees_is_not_exposed() -> Result<(), String> {
    for (signature, change, agrees, separates) in [
        (
            "(k: Kind, n: i32) -> i32",
            (
                "match k { Kind::High => n * 2, _ => n }",
                "match k { Kind::High => n + 2, _ => n }",
            ),
            "assert_eq!(value(Kind::High, 2), 4);",
            "assert_eq!(value(Kind::High, 3), 5);",
        ),
        (
            "(n: i32) -> Shape",
            ("Shape::Square(n * 2)", "Shape::Square(n + 2)"),
            "assert!(matches!(value(2), Shape::Square(4)));",
            "assert!(matches!(value(3), Shape::Square(5)));",
        ),
        (
            "(n: Option<Kind>) -> Kind",
            ("n.unwrap_or(Kind::Low)", "n.unwrap_or(Kind::High)"),
            "assert_eq!(value(Some(Kind::Low)), Kind::Low);",
            "assert_eq!(value(None), Kind::High);",
        ),
        (
            "(a: [i32; 3]) -> i32",
            ("a[0]", "a[2]"),
            "assert_eq!(value([1; 3]), 1);",
            "assert_eq!(value([1, 2, 3]), 3);",
        ),
        (
            "(a: Box<i32>) -> i32",
            ("*a * 2", "*a + 2"),
            "assert_eq!(value(Box::new(2)), 4);",
            "assert_eq!(value(Box::new(3)), 5);",
        ),
    ] {
        let lib = SHAPES
            .replace("SIGNATURE", signature)
            .replace("BODY", change.1);
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21662: statements that end or note a call, cuts and durations.
#[test]
fn a_function_that_asserts_logs_or_cuts_is_evaluated() -> Result<(), String> {
    for (signature, before, change, agrees, separates) in [
        (
            "(a: i32) -> i32",
            "assert!(a > 0);\n    if a > 90 { panic!(\"{a}\") }\n    println!(\"{a}\");",
            ("a * 2", "a + 2"),
            "assert_eq!(value(2), 4);",
            "assert_eq!(value(3), 5);",
        ),
        (
            "(a: i32) -> i32",
            "let a = std::cmp::max(a, 0);",
            ("a * 2", "a + 2"),
            "assert_eq!(value(2), 4);",
            "assert_eq!(value(3), 5);",
        ),
        (
            "(s: &str) -> &str",
            "",
            ("&s[1..]", "&s[..1]"),
            "assert_eq!(value(\"aa\"), \"a\");",
            "assert_eq!(value(\"ab\"), \"a\");",
        ),
        (
            "(a: u64) -> std::time::Duration",
            "",
            (
                "std::time::Duration::from_secs(a)",
                "std::time::Duration::from_millis(a)",
            ),
            "assert_eq!(value(0), std::time::Duration::ZERO);",
            "assert_eq!(value(1), std::time::Duration::from_millis(1));",
        ),
    ] {
        let lib = format!(
            "pub fn value{signature} {{\n    {before}\n    {}\n}}\n",
            change.1
        );
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21671: a conversion, a lifetime, a constant of the body, `let .. else`.
const CONVERSIONS: &str = "#[derive(Debug, PartialEq)]
pub struct Row(pub i32);
impl From<i32> for Row {
    fn from(a: i32) -> Self {
        Row(a + 2)
    }
}
#[derive(Debug, PartialEq)]
pub struct Cell(pub i32);
impl From<i32> for Cell {
    fn from(a: i32) -> Self {
        Cell(a)
    }
}
";

#[test]
fn a_conversion_a_borrow_or_a_constant_of_the_body_is_evaluated() -> Result<(), String> {
    for (lib, change, agrees, separates) in [
        (
            CONVERSIONS,
            ("Row(a * 2)", "Row(a + 2)"),
            "assert_eq!(Row::from(2), Row(4));\n}\n#[test]\nfn cell() {\n    assert_eq!(Cell::from(3), Cell(3));",
            "assert_eq!(Row::from(3), Row(5));",
        ),
        (
            "pub struct Row<'a> {\n    pub name: &'a str,\n}\nimpl<'a> Row<'a> {\n    pub fn value(&self) -> &'a str {\n        self.name.trim_start()\n    }\n}\n",
            ("self.name.trim()", "self.name.trim_start()"),
            "assert_eq!(Row { name: \"a\" }.value(), \"a\");",
            "assert_eq!(Row { name: \"a \" }.value(), \"a \");",
        ),
        (
            "pub fn value(a: i32) -> i32 {\n    const STEP: i32 = 2;\n    a + STEP\n}\n",
            ("a * STEP", "a + STEP"),
            "assert_eq!(value(2), 4);",
            "assert_eq!(value(3), 5);",
        ),
        (
            "pub fn value(a: &str) -> std::borrow::Cow<'_, str> {\n    std::borrow::Cow::Owned(a.to_lowercase())\n}\n",
            ("a.to_uppercase()", "a.to_lowercase()"),
            "assert_eq!(value(\"1\"), \"1\");",
            "assert_eq!(value(\"a\"), \"a\");",
        ),
    ] {
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

/// `into` calls the owner without its name, and of two conversions the
/// argument picks one.
#[test]
fn a_conversion_that_another_test_may_check_keeps_its_reading() -> Result<(), String> {
    let change = ("Row(a * 2)", "Row(a + 2)");
    let agrees = "assert_eq!(Row::from(2), Row(4));
}
#[test]
fn cell() {
    assert_eq!(Cell::from(3), Cell(3));";
    let other = "
}
#[test]
fn other() {
    let row: Row = 3.into();
    assert_eq!(row, Row(5));";
    assert!(exposed(CONVERSIONS, change, &format!("{agrees}{other}"))?);
    // Neither does a test that converts through a function of the crate.
    let through = "
}
#[test]
fn other() {
    assert_eq!(take(3), Err(Row(5)));";
    for body in ["Err(3.into())", "Err(3)?"] {
        let take = format!("pub fn take(_: i32) -> Result<i32, Row> {{\n    {body}\n}}\n");
        assert!(exposed(
            &format!("{CONVERSIONS}{take}"),
            change,
            &format!("{agrees}{through}")
        )?);
    }
    let two = "impl From<bool> for Row {
    fn from(_: bool) -> Self {
        Row(0)
    }
}
";
    assert!(exposed(&format!("{CONVERSIONS}{two}"), change, agrees)?);
    Ok(())
}

// #21675: `mut self`, a constant of the `impl` and an `into()` in a variant.
#[test]
fn a_method_with_its_own_constant_or_object_is_evaluated() -> Result<(), String> {
    for (signature, before, change, after, agrees, separates) in [
        (
            "(mut self, x: i32) -> Self",
            "",
            ("self.a = x;", "self.a = x.max(0);"),
            "self",
            "assert_eq!(Row { a: 1 }.change(5).a, 5);",
            "assert_eq!(Row { a: 1 }.change(-5).a, 0);",
        ),
        (
            "(&self, x: i32) -> i32",
            "",
            ("x * Self::STEP", "x + Self::STEP"),
            "",
            "assert_eq!(Row { a: 1 }.change(2), 4);",
            "assert_eq!(Row { a: 1 }.change(3), 5);",
        ),
        (
            "(&self, x: i32) -> Result<i32, String>",
            "if x > 9 { return Err(\"big\".into()); }",
            ("Ok(x * 2)", "Ok(x + 2)"),
            "",
            "assert_eq!(Row { a: 1 }.change(2), Ok(4));\n    assert_eq!(Row { a: 1 }.change(10), Err(\"big\".to_string()));",
            "assert_eq!(Row { a: 1 }.change(3), Ok(5));",
        ),
    ] {
        let lib = format!(
            "pub struct Row {{ pub a: i32 }}\nimpl Row {{\n    const STEP: i32 = 2;\n    pub fn change{signature} {{\n        {before}\n        {}\n        {after}\n    }}\n}}\n",
            change.1
        );
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

#[test]
fn a_conversion_that_may_fail_or_an_uneven_text_is_evaluated() -> Result<(), String> {
    for (signature, change, agrees, separates) in [
        (
            "(a: i64) -> Option<u8>",
            ("u8::try_from(a).ok()", "Some(a as u8)"),
            "assert_eq!(value(3), Some(3));",
            "assert_eq!(value(256), Some(0));",
        ),
        (
            "(a: &[Option<i32>]) -> i32",
            (
                "a.iter().flatten().sum()",
                "a.iter().flatten().count() as i32",
            ),
            "assert_eq!(value(&[Some(1)]), 1);",
            "assert_eq!(value(&[Some(5)]), 1);",
        ),
        (
            "(a: &str) -> &str",
            ("a.trim_matches('-')", "a.trim_start_matches('-')"),
            "assert_eq!(value(\"-a\"), \"a\");",
            "assert_eq!(value(\"a-\"), \"a-\");",
        ),
        (
            "(a: &str) -> Option<char>",
            ("a.chars().next()", "a.chars().last()"),
            "assert_eq!(value(\"a\"), Some('a'));",
            "assert_eq!(value(\"ab\"), Some('b'));",
        ),
    ] {
        let lib = format!("pub fn value{signature} {{\n    {}\n}}\n", change.1);
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21680: an order, the parts of a text or a list, and a named function.
#[test]
fn an_order_and_a_named_function_are_evaluated() -> Result<(), String> {
    for (signature, change, agrees, separates) in [
        (
            "(a: i32, b: i32) -> std::cmp::Ordering",
            ("a.cmp(&b)", "b.cmp(&a)"),
            "assert_eq!(value(1, 1), std::cmp::Ordering::Equal);",
            "assert_eq!(value(1, 2), std::cmp::Ordering::Greater);",
        ),
        (
            "(a: i64) -> Option<u8>",
            ("a.try_into().ok()", "Some(a as u8)"),
            "assert_eq!(value(3), Some(3));",
            "assert_eq!(value(256), Some(0));",
        ),
        (
            "(a: &str) -> Vec<&str>",
            ("a.splitn(2, ',').collect()", "a.split(',').collect()"),
            "assert_eq!(value(\"a,b\"), vec![\"a\", \"b\"]);",
            "assert_eq!(value(\"a,b,c\"), vec![\"a\", \"b\", \"c\"]);",
        ),
        (
            "(a: &[i32]) -> Vec<String>",
            (
                "a.iter().map(ToString::to_string).collect()",
                "a.iter().map(|x| x.max(&0).to_string()).collect()",
            ),
            "assert_eq!(value(&[1]), vec![\"1\"]);",
            "assert_eq!(value(&[-1]), vec![\"0\"]);",
        ),
        (
            "(a: &[i32]) -> i32",
            (
                "a.iter().copied().fold(0, i32::max)",
                "a.iter().copied().fold(0, i32::wrapping_add)",
            ),
            "assert_eq!(value(&[2]), 2);",
            "assert_eq!(value(&[2, 3]), 5);",
        ),
        (
            "(a: &str, b: &str) -> bool",
            ("a == b", "a.eq_ignore_ascii_case(b)"),
            "assert!(value(\"a\", \"a\"));",
            "assert!(value(\"a\", \"A\"));",
        ),
        (
            "(a: &[i32], b: &[i32]) -> Vec<i32>",
            ("[a, b].concat()", "[b, a].concat()"),
            "assert_eq!(value(&[1], &[]), [1]);",
            "assert_eq!(value(&[1], &[2]), [2, 1]);",
        ),
    ] {
        let lib = format!("pub fn value{signature} {{\n    {}\n}}\n", change.1);
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21682: `collect()` into a `Result`, and any error in a box.
#[test]
fn a_result_that_holds_a_list_or_any_error_is_evaluated() -> Result<(), String> {
    for (signature, before, change, after, agrees, separates) in [
        (
            "(a: &str) -> Result<String, String>",
            "",
            ("Ok(a.chars().rev().collect())", "Ok(a.chars().collect())"),
            "",
            "assert_eq!(value(\"aa\"), Ok(\"aa\".to_string()));",
            "assert_eq!(value(\"ab\"), Ok(\"ab\".to_string()));",
        ),
        (
            "(a: &[&str]) -> Result<i32, std::num::ParseIntError>",
            "let v = a.iter().map(|s| s.parse::<i32>()).collect::<Result<Vec<_>, _>>()?;",
            ("Ok(v.iter().sum())", "Ok(v.iter().product())"),
            "",
            "assert_eq!(value(&[\"2\", \"2\"]), Ok(4));",
            "assert_eq!(value(&[\"2\", \"3\"]), Ok(6));",
        ),
        (
            "(a: i32) -> Result<i32, Box<dyn std::error::Error>>",
            "if a < 0 { return Err(\"below\".into()); }",
            ("Ok(a * 2)", "Ok(a + 2)"),
            "",
            "assert_eq!(value(2).unwrap(), 4);\n    assert_eq!(value(-1).unwrap_err().to_string(), \"below\");",
            "assert_eq!(value(3).unwrap(), 5);",
        ),
    ] {
        let lib = format!(
            "pub fn value{signature} {{\n    {before}\n    {}\n    {after}\n}}\n",
            change.1
        );
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21683: a closure in a local, a function in the body, and more methods.
#[test]
fn what_the_body_declares_is_evaluated() -> Result<(), String> {
    for (signature, before, change, agrees, separates) in [
        (
            "(a: i32) -> i32",
            "let double = |x: i32| x * 2;",
            ("double(a)", "double(a) + a - 2"),
            "assert_eq!(value(2), 4);",
            "assert_eq!(value(3), 7);",
        ),
        (
            "(a: i32) -> i32",
            "fn double(x: i32) -> i32 {\n        x * 2\n    }",
            ("double(a)", "double(a) + a - 2"),
            "assert_eq!(value(2), 4);",
            "assert_eq!(value(3), 7);",
        ),
        (
            "(a: &str) -> Option<u32>",
            "",
            (
                "u32::from_str_radix(a, 16).ok()",
                "u32::from_str_radix(a, 10).ok()",
            ),
            "assert_eq!(value(\"7\"), Some(7));",
            "assert_eq!(value(\"10\"), Some(10));",
        ),
        // Two radixes that give every text without a digit past 7 a number.
        (
            "(a: &str) -> Option<u32>",
            "",
            (
                "u32::from_str_radix(a, 10).ok()",
                "u32::from_str_radix(a, 8).ok()",
            ),
            "assert_eq!(value(\"7\"), Some(7));",
            "assert_eq!(value(\"10\"), Some(8));",
        ),
        (
            "(a: &str) -> Vec<String>",
            "",
            (
                "a.split_terminator(',').map(String::from).collect()",
                "a.split_inclusive(',').map(String::from).collect()",
            ),
            "assert_eq!(value(\"\"), Vec::<String>::new());",
            "assert_eq!(value(\"a,b\"), Vec::from([\"a,\", \"b\"]));",
        ),
        (
            "(a: Option<i32>) -> i32",
            "let x = a.unwrap_or_default();",
            ("x * 2", "x + 2"),
            "assert_eq!(value(Some(2)), 4);",
            "assert_eq!(value(None), 2);",
        ),
        (
            "(a: i32) -> Option<i32>",
            "let x = a.checked_abs()?;",
            ("Some(x * 2)", "Some(x + 2)"),
            "assert_eq!(value(2), Some(4));",
            "assert_eq!(value(-1), Some(3));",
        ),
        (
            "(a: i32, b: i32) -> Option<bool>",
            "",
            ("Some(a.cmp(&b).is_eq())", "Some(a.cmp(&b).is_lt())"),
            "assert_eq!(value(3, 1), Some(false));",
            "assert_eq!(value(1, 3), Some(true));",
        ),
        (
            "(a: u8) -> u8",
            "",
            ("a.rotate_left(1)", "a << 1"),
            "assert_eq!(value(1), 2);",
            "assert_eq!(value(128), 0);",
        ),
        (
            "(a: &str) -> &str",
            "",
            (
                "a.trim_start_matches(char::is_numeric)",
                "a.trim_start_matches('1')",
            ),
            "assert_eq!(value(\"1a\"), \"a\");",
            "assert_eq!(value(\"2a\"), \"2a\");",
        ),
        (
            "(a: &[&str]) -> Result<Vec<i32>, std::num::ParseIntError>",
            "",
            (
                "a.iter().map(|s| s.parse::<i32>()).collect()",
                "a.iter().map(|s| s.trim().parse::<i32>()).collect()",
            ),
            "assert_eq!(value(&[\"1\"]), Ok(vec![1]));",
            "assert_eq!(value(&[\" 1\"]), Ok(vec![1]));",
        ),
    ] {
        let lib = format!(
            "pub fn value{signature} {{\n    {before}\n    {}\n}}\n",
            change.1
        );
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

const TYPES: &str = "#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct P {
    pub x: i32,
    pub y: i32,
}
impl std::ops::Add for P {
    type Output = P;
    fn add(self, other: P) -> P {
        P { x: self.x + other.x, y: self.y + other.y }
    }
}
pub trait Area {
    fn area(&self) -> i32;
    fn twice(&self) -> i32 {
        self.area() * 2
    }
    fn large(&self) -> bool {
        self.area() > 10
    }
}
pub struct Square(pub i32);
impl Area for Square {
    fn area(&self) -> i32 {
        self.0 * self.0
    }
}
impl Area for P {
    fn area(&self) -> i32 {
        self.x * self.y
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level {
    Low = 1,
    High = 5,
}
";

// #21686: operators, traits and defaults of the file's own types.
#[test]
fn what_an_own_type_implements_is_evaluated() -> Result<(), String> {
    for (signature, change, after, agrees, separates) in [
        (
            "(a: P, b: P) -> P",
            ("a + b", "P { x: a.x + b.x, y: a.y }"),
            "",
            "assert_eq!(value(P { x: 1, y: 1 }, P { x: 1, y: 0 }), P { x: 2, y: 1 });",
            "assert_eq!(value(P { x: 1, y: 1 }, P { x: 1, y: 2 }), P { x: 2, y: 1 });",
        ),
        (
            "(a: P) -> i32",
            ("a.twice()", "a.area() + 4"),
            "",
            "assert_eq!(value(P { x: 2, y: 2 }), 8);",
            "assert_eq!(value(P { x: 1, y: 2 }), 6);",
        ),
        (
            "(a: &dyn Area) -> i32",
            ("a.area() * 2", "a.area() + 4"),
            "",
            "assert_eq!(value(&P { x: 2, y: 2 }), 8);",
            "assert_eq!(value(&P { x: 1, y: 2 }), 6);",
        ),
        // No square has the area at which these differ.
        (
            "(a: &dyn Area) -> bool",
            ("a.large()", "a.area() >= 10"),
            "",
            "assert!(value(&Square(4)));",
            "assert!(value(&P { x: 5, y: 2 }));",
        ),
        (
            "(a: i32) -> P",
            ("P { x: a, ..Default::default() }", "P { x: a, y: a }"),
            "",
            "assert_eq!(value(0), P { x: 0, y: 0 });",
            "assert_eq!(value(1), P { x: 1, y: 1 });",
        ),
        (
            "(a: Level) -> i32",
            ("a as i32 * 2", "a as i32 + 5"),
            "",
            "assert_eq!(value(Level::High), 10);",
            "assert_eq!(value(Level::Low), 6);",
        ),
        (
            "(mut a: Vec<P>) -> Vec<P>",
            ("a.sort_by_key(|p| p.x);", "a.sort_by_key(|p| p.y);"),
            "a",
            "assert_eq!(value(vec![P { x: 1, y: 2 }]), vec![P { x: 1, y: 2 }]);",
            "assert_eq!(value(vec![P { x: 1, y: 2 }, P { x: 2, y: 1 }]), vec![P { x: 2, y: 1 }, P { x: 1, y: 2 }]);",
        ),
    ] {
        let lib = format!(
            "{TYPES}pub fn value{signature} {{\n    {}\n    {after}\n}}\n",
            change.1
        );
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21691: what is taken out of its place, and `into()` in a field.
#[test]
fn a_value_taken_out_of_its_place_is_evaluated() -> Result<(), String> {
    let types = "#[derive(Debug, Default)]
pub struct T {
    pub name: Option<String>,
    pub items: Vec<i32>,
}
";
    for (signature, change, agrees, separates) in [
        (
            "(&mut self) -> Option<String>",
            ("self.name.take()", "self.name.clone()"),
            "let mut t = T { name: Some(\"a\".into()), ..T::default() };
assert_eq!(t.value(), Some(\"a\".to_string()));",
            "let mut t = T { name: Some(\"a\".into()), ..T::default() };
t.value();
assert_eq!(t.value(), Some(\"a\".to_string()));",
        ),
        (
            "(&mut self) -> Vec<i32>",
            ("std::mem::take(&mut self.items)", "self.items.clone()"),
            "let mut t = T { items: vec![1], ..T::default() };
assert_eq!(t.value(), vec![1]);",
            "let mut t = T { items: vec![1], ..T::default() };
t.value();
assert_eq!(t.value(), vec![1]);",
        ),
        (
            "(&mut self) -> Option<String>",
            (
                "std::mem::replace(&mut self.name, None)",
                "std::mem::replace(&mut self.name, Some(String::new()))",
            ),
            "assert_eq!(T::default().value(), None);",
            "let mut t = T::default();
t.value();
assert_eq!(t.value(), Some(String::new()));",
        ),
    ] {
        let lib = format!(
            "{types}impl T {{\n    pub fn value{signature} {{\n        {}\n    }}\n}}\n",
            change.1
        );
        for (test, credited) in [(agrees, false), (separates, true)] {
            assert_eq!(exposed(&lib, change, test)?, credited, "{lib}{test}");
        }
    }
    Ok(())
}

// #21691: a method right below the changed one, which stands on one line.
#[test]
fn a_method_beside_a_one_line_function_is_evaluated() -> Result<(), String> {
    let line = "    pub fn new(url: &str) -> Self { R { url: url.into(), tries: 3 } }";
    let lib = |new: &str| {
        format!(
            "pub struct R {{ url: String, pub tries: u32 }}\nimpl R {{\n{new}\n    pub fn tries(mut self, n: u32) -> Self {{ self.tries = n; self }}\n    pub fn get(&self) -> u32 {{ self.tries }}\n}}\n"
        )
    };
    let set = "assert_eq!(R::new(\"a\").tries(5).get(), 5);";
    let change = ("tries: 1", "tries: 3");
    assert!(!exposed(&lib(line), change, set)?);
    assert!(exposed(
        &lib(line),
        change,
        "assert_eq!(R::new(\"a\").tries, 3);"
    )?);
    Ok(())
}

const PRICE: &str = "pub fn price(n: i32) -> i32 {
    let base = n;
    base * 3
}
";
const PRICE_CHANGE: (&str, &str) = ("base * 2", "base * 3");

/// Each test reaches an input where the versions differ, by a name that means
/// something else than it does in the owner's file or the standard library.
#[test]
fn a_name_that_another_file_may_give_keeps_its_reading() -> Result<(), String> {
    let row = |total: i32| {
        format!(
            "pub struct Row {{ pub total: i32 }}\nimpl Row {{\n    pub fn new() -> Row {{ Row {{ total: {total} }} }}\n}}\n"
        )
    };
    let through_a_row = "let row = Row::new();\n    assert_eq!(price(row.total), row.total * 3);";
    for (more, before, test) in [
        // The type of another file, imported or by its path.
        (
            row(2),
            row(0),
            format!("use app::more::Row;\n    {through_a_row}"),
        ),
        (
            row(2),
            row(0),
            through_a_row.replace("Row::new", "app::more::Row::new"),
        ),
        // The library's type and function of the name.
        (
            "pub struct Duration(u64);
impl Duration {
    pub fn from_secs(n: u64) -> Duration { Duration(n + 2) }
    pub fn as_secs(&self) -> u64 { self.0 }
}
"
            .to_string(),
            String::new(),
            "use app::more::Duration;
    let n = Duration::from_secs(0).as_secs() as i32;
    assert_eq!(price(n), n * 3);"
                .to_string(),
        ),
        // A method of a trait for a type of the library.
        (
            "pub trait Ends { fn first(&self) -> Option<&i32>; }
impl Ends for Vec<i32> { fn first(&self) -> Option<&i32> { self.last() } }
"
            .to_string(),
            String::new(),
            "use app::more::Ends;
    let v = vec![0, 2];
    let n = *v.first().unwrap();
    assert_eq!(price(n), n * 3);"
                .to_string(),
        ),
        // A second `impl` of the type.
        (
            "use crate::Row;\nimpl Row { pub fn cost(&self) -> i32 { self.total } }\n".to_string(),
            format!(
                "{}pub trait Cost {{ fn cost(&self) -> i32; }}\nimpl Cost for Row {{ fn cost(&self) -> i32 {{ 0 }} }}\n",
                row(2)
            ),
            "let row = Row::new();\n    assert_eq!(price(row.cost()), row.cost() * 3);".to_string(),
        ),
    ] {
        let lib = format!("pub mod more;\n{before}{PRICE}");
        assert!(
            exposed_beside(&more, &lib, PRICE_CHANGE, &test)?,
            "{more}{lib}{test}"
        );
    }
    // Where the other type is not the one of the test, the run goes on.
    let lib = format!("pub mod more;\n{}{PRICE}", row(0));
    assert!(!exposed_beside(&row(2), &lib, PRICE_CHANGE, through_a_row)?);
    // `Small` holds 8 bits: `102 * 3` leaves the type.
    let lib = "pub mod more;
use more::Small;
pub fn cut(n: i32) -> i32 {
    let part: Small = if n < 50 { 102 } else { 1 };
    i32::from(part / 5 * 3) * n
}
";
    assert!(exposed_beside(
        "pub type Small = u8;\n",
        lib,
        ("part * 3 / 5", "part / 5 * 3"),
        "assert_eq!(cut(0), 0);"
    )?);
    Ok(())
}

// #21754: a second test that calls the function and checks nothing.
#[test]
fn a_test_that_checks_nothing_gives_no_credit() -> Result<(), String> {
    let lib = "pub fn area(w: u32) -> u32 {\n    w + 2\n}\n";
    let beside = |second: &str| {
        let test = format!("assert_eq!(area(2), 4);\n}}\n{second}\n");
        // The harness closes the last test.
        exposed(
            lib,
            ("w * 2", "w + 2"),
            test.trim_end().trim_end_matches('}'),
        )
    };
    for call in [
        "let _ = area(5);",
        "println!(\"{}\", area(5));",
        "for w in 0..5 { area(w); }",
        "assert_ne!(area(5), 99);",
        "assert_eq!(area(5), area(5));",
        "let v = area(5); drop(v);",
        "std::hint::black_box(area(std::hint::black_box(5)));",
        "assert!(std::panic::catch_unwind(|| area(5)).is_ok());",
        "let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| area(5)));",
    ] {
        let second = format!("#[test]\nfn runs_too() {{\n    {call}\n}}");
        assert!(!beside(&second)?, "{call}");
    }
    for second in [
        "#[test]\nfn also() {\n    assert_eq!(area(5), 7);\n}",
        // A helper, or a `drop` of the test's own, may check the value.
        "fn check(v: u32) {\n    assert_eq!(v, 7);\n}\n#[test]\nfn also() {\n    check(area(5));\n}",
        "fn drop(v: u32) {\n    assert_eq!(v, 7);\n}\n#[test]\nfn also() {\n    drop(area(5));\n}",
    ] {
        assert!(beside(second)?, "{second}");
    }
    Ok(())
}

// #21788: the functions of a decimal number whose last digit a platform may
// round in its own way.
#[test]
fn a_float_function_that_agrees_is_not_credited() -> Result<(), String> {
    for (change, agrees, differs) in [
        (("a.powi(2)", "a.powi(3)"), "f(1.0), 1.0", "f(2.0), 8.0"),
        (("a.powf(2.0)", "a.powf(3.0)"), "f(1.0), 1.0", "f(2.0), 8.0"),
        (("a.sqrt()", "a.cbrt()"), "f(1.0), 1.0", "f(8.0), 2.0"),
        (("a.tan()", "a.sin()"), "f(0.0), 0.0", ""),
        (("(a * 3.0).exp()", "(a * 2.0).exp()"), "f(0.0), 1.0", ""),
        (("a.ln()", "a.log2()"), "f(1.0), 0.0", "f(8.0), 3.0"),
        (("a.hypot(0.0)", "a.hypot(4.0)"), "", "f(3.0), 5.0"),
        (("a.to_degrees()", "a.to_radians()"), "f(0.0), 0.0", ""),
        (
            ("a.mul_add(2.0, 1.0)", "a.mul_add(3.0, 1.0)"),
            "f(0.0), 1.0",
            "f(1.0), 4.0",
        ),
    ] {
        let lib = format!("pub fn f(a: f64) -> f64 {{\n    {}\n}}\n", change.1);
        if !agrees.is_empty() {
            assert!(
                !exposed(&lib, change, &format!("assert_eq!({agrees});"))?,
                "{lib}"
            );
        }
        if !differs.is_empty() {
            assert!(
                exposed(&lib, change, &format!("assert_eq!({differs});"))?,
                "{lib}"
            );
        }
    }
    Ok(())
}

// #21789: the styles of `format!`.
#[test]
fn a_formatted_text_that_agrees_is_not_credited() -> Result<(), String> {
    for (ty, shown, agrees, differs) in [
        (
            "f64",
            "\"{:.2}\", a + 2.0",
            "2.0), \"4.00\"",
            "3.0), \"5.00\"",
        ),
        ("f64", "\"{}\", a + 2.0", "2.0), \"4\"", "3.0), \"5\""),
        ("f64", "\"{:?}\", a + 2.0", "2.0), \"4.0\"", "3.0), \"5.0\""),
        ("u32", "\"{:x}\", a + 2", "2), \"4\"", "8), \"a\""),
        (
            "u32",
            "\"{:08b}\", a + 2",
            "2), \"00000100\"",
            "1), \"00000011\"",
        ),
        ("u32", "\"{:+}\", a + 2", "2), \"+4\"", "3), \"+5\""),
        ("u32", "\"{:*>4}\", a + 2", "2), \"***4\"", "3), \"***5\""),
        ("u32", "\"{v}\", v = a + 2", "2), \"4\"", "3), \"5\""),
        ("u32", "\"{:1$}\", a + 2, 3", "2), \"  4\"", "3), \"  5\""),
        (
            "u32",
            "\"{:?}\", Some(a + 2)",
            "2), \"Some(4)\"",
            "3), \"Some(5)\"",
        ),
    ] {
        let lib = format!("pub fn f(a: {ty}) -> String {{\n    format!({shown})\n}}\n");
        let change = ("a * 2", "a + 2");
        assert!(
            !exposed(&lib, change, &format!("assert_eq!(f({agrees});"))?,
            "{lib}"
        );
        assert!(
            exposed(&lib, change, &format!("assert_eq!(f({differs});"))?,
            "{lib}"
        );
    }
    Ok(())
}

// #21790: something else in the test asks for `u16`, for which one version
// goes below zero.
#[test]
fn a_literal_of_another_number_type_keeps_the_credit() -> Result<(), String> {
    let lib = "use std::ops::{Add, Div, Mul, Sub};\npub fn mid<T: Add<Output = T> + Sub<Output = T> + Div<Output = T> + Mul<Output = T> + Copy>(a: T, b: T, c: T, two: T) -> T {\n    (a + two * c - b) / two\n}\n";
    let change = ("(a - b) / two + c", "(a + two * c - b) / two");
    for (test, credited) in [
        (
            "type Level = u16; let a: Level = 1; assert_eq!(mid(a, 3, 2, 2), 1);",
            true,
        ),
        ("assert_eq!(mid(5, 3, 2, 2), 3);", false),
    ] {
        assert_eq!(exposed(lib, change, test)?, credited, "{test}");
    }
    Ok(())
}

// #21722: a function beside the test that calls the owner by another name.
#[test]
fn an_import_under_another_name_keeps_the_credit() -> Result<(), String> {
    let lib = "pub fn price(n: i32) -> i32 {\n    let base = n;\n    base * 3\n}\n";
    let test = "assert_eq!(go(2), 6);\n    assert_eq!(price(0), 0);\n}\nuse app::price as p;\nfn go(n: i32) -> i32 {\n    p(n)";
    assert!(exposed(lib, ("base * 2", "base * 3"), test)?);
    Ok(())
}

// #21790: a function with a type or const parameter.
#[test]
fn a_generic_function_that_agrees_is_not_credited() -> Result<(), String> {
    for (signature, change, agrees, differs) in [
        (
            "<const N: usize>(v: [u32; N]) -> u32",
            ("v.iter().sum::<u32>() + 2", "v.iter().sum::<u32>() * 2"),
            "f([2]), 4",
            "f([1, 2]), 6",
        ),
        (
            "<const N: usize>(v: &[u32; N]) -> usize",
            ("N + 2", "N * 2"),
            "f(&[7, 7]), 4",
            "f(&[7, 7, 7]), 6",
        ),
        (
            "<T: Clone>(v: &[T]) -> usize",
            ("v.len() + 2", "v.len() * 2"),
            "f(&[\"a\", \"b\"]), 4",
            "f(&[1.5]), 2",
        ),
        (
            "<T>(v: Vec<T>) -> usize where T: Copy",
            ("v.len() + 2", "v.len() * 2"),
            "f(vec![1, 2]), 4",
            "f(vec![1, 2, 3]), 6",
        ),
        (
            "<S: AsRef<str>>(s: S) -> usize",
            ("s.as_ref().len() + 2", "s.as_ref().len() * 2"),
            "f(\"ab\"), 4",
            "f(\"abc\"), 6",
        ),
        (
            "(v: impl Iterator<Item = u32>) -> u32",
            ("v.sum::<u32>() + 2", "v.sum::<u32>() * 2"),
            "f(vec![2].into_iter()), 4",
            "f(vec![1, 2].into_iter()), 6",
        ),
    ] {
        let lib = format!("pub fn f{signature} {{\n    {}\n}}\n", change.1);
        assert!(
            !exposed(&lib, change, &format!("assert_eq!({agrees});"))?,
            "{lib}"
        );
        assert!(
            exposed(&lib, change, &format!("assert_eq!({differs});"))?,
            "{lib}"
        );
    }
    Ok(())
}

/// Whether `price` reads `exposed` when one test calls it where both versions
/// agree and a second one, `seen`, tells them apart.
fn told_apart(beside: &str, top: &str, seen: &str) -> Result<bool, String> {
    let lib = format!("pub fn price(n: i32) -> i32 {{\n    n * 3\n}}\n{beside}");
    let test = format!("assert_eq!(price(0), 0);\n}}\n{top}\n#[test]\nfn seen() {{\n    {seen}");
    exposed(&lib, ("n * 2", "n * 3"), &test)
}

// #21754: a `return` in the closure of `catch_unwind` ends the closure.
#[test]
fn a_return_in_catch_unwind_does_not_end_the_test() -> Result<(), String> {
    for run in [
        "|| { return price(0); }",
        "|| { let n: Option<i32> = None; let k = n?; Some(price(k)) }",
        "std::panic::AssertUnwindSafe(|| { if price(0) == 0 { return; } price(0); })",
    ] {
        for (check, seen) in [("price(2), 6", true), ("price(0), 0", false)] {
            let test = format!("let _ = std::panic::catch_unwind({run}); assert_eq!({check});");
            assert_eq!(told_apart("", "", &test)?, seen, "{test}");
        }
    }
    Ok(())
}

// #21754: a `drop` or `black_box` that checks the value.
#[test]
fn a_drop_with_another_meaning_keeps_the_credit() -> Result<(), String> {
    let guard = "pub struct Want(pub i32);\nimpl Drop for Want {\n    fn drop(&mut self) {\n        assert_eq!(self.0, 6);\n    }\n}\n";
    let library =
        "pub mod check {\n    pub fn drop(got: i32) {\n        assert_eq!(got, 6);\n    }\n}\n";
    let own_std = "mod std {\n    pub mod hint {\n        pub fn black_box(got: i32) {\n            assert_eq!(got, 6);\n        }\n    }\n}";
    for (beside, top, seen) in [
        (
            "",
            "",
            "let drop = |got: i32| assert_eq!(got, 6); drop(price(2));",
        ),
        (guard, "", "drop(Want(price(2)));"),
        (guard, "", "let _want = Want(price(2));"),
        (library, "use app::check::*;", "drop(price(2));"),
        ("", own_std, "std::hint::black_box(price(2));"),
        (
            "",
            "macro_rules! check {\n    ($name:ident) => {\n        fn $name(got: i32) {\n            assert_eq!(got, 6);\n        }\n    };\n}\ncheck!(drop);",
            "drop(price(2));",
        ),
    ] {
        assert!(told_apart(beside, top, seen)?, "{beside}{top}{seen}");
    }
    assert!(!told_apart("", "", "drop(price(2));")?);
    Ok(())
}

// #21686: a comparison that never says `Equal` leaves equal keys in an order
// that depends on the sort.
#[test]
fn a_sort_without_equal_gives_no_answer() -> Result<(), String> {
    let less = "if a.0 < b.0 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }";
    let lib = format!(
        "pub fn first(mut v: Vec<(i32, i32)>) -> i32 {{\n    v.sort_by(|a, b| {less});\n    v[0].1 * 3\n}}\n"
    );
    let change = ("v[0].1 * 2", "v[0].1 * 3");
    let equal = "assert_eq!(first(vec![(1, 1), (1, 5)]), 3);";
    assert!(exposed(&lib, change, equal)?);
    assert!(!exposed(
        &lib,
        change,
        "assert_eq!(first(vec![(2, 7), (1, 0)]), 0);"
    )?);
    Ok(())
}

// #21691: an array keeps its length when its values are taken, and `mem` may
// be a module of the file.
#[test]
fn a_take_that_is_not_read_gives_no_answer() -> Result<(), String> {
    let array = "pub fn len(n: usize) -> usize {\n    let mut a = [n, n];\n    let old = std::mem::take(&mut a);\n    a.len() * old[0]\n}\n";
    let change = ("a.len() + old[0]", "a.len() * old[0]");
    assert!(exposed(array, change, "assert_eq!(len(3), 6);")?);
    let own = "pub mod mem {\n    pub fn take(n: &mut i32) -> i32 {\n        *n += 1;\n        *n\n    }\n}\npub fn next(mut n: i32) -> i32 {\n    let old = mem::take(&mut n);\n    old * 3\n}\n";
    let change = ("old * 2", "old * 3");
    assert!(exposed(own, change, "assert_eq!(next(0), 3);")?);
    Ok(())
}

// #21686: an operator written for a type and for a reference to it.
#[test]
fn an_operator_of_a_reference_gives_no_answer() -> Result<(), String> {
    let lib = "#[derive(Clone, Copy)]\npub struct M(pub i32);\nimpl std::ops::Add for M {\n    type Output = i32;\n    fn add(self, _o: M) -> i32 {\n        0\n    }\n}\nimpl std::ops::Add for &M {\n    type Output = i32;\n    fn add(self, o: &M) -> i32 {\n        self.0 + o.0\n    }\n}\npub fn sum(a: M, b: M) -> i32 {\n    (&a + &b) * 3\n}\n";
    let change = ("(&a + &b) * 2", "(&a + &b) * 3");
    assert!(exposed(lib, change, "assert_eq!(sum(M(1), M(2)), 9);")?);
    Ok(())
}

/// Each test reaches an input where the versions differ through a value that
/// is written, taken from or copied in a way of its own.
#[test]
fn a_write_or_a_copy_that_is_not_followed_keeps_its_reading() -> Result<(), String> {
    let counter = |body: &str| {
        format!(
            "pub struct Row {{ pub total: i32 }}\nimpl Row {{\n    pub fn add(&mut self, by: i32) {{\n        {body}\n    }}\n}}\n"
        )
    };
    let added = "let mut row = Row { total: 0 };
    row.add(2);
    assert_eq!(price(row.total), row.total * 3);";
    let own_clone = "pub struct Row { pub total: i32 }
impl Clone for Row {
    fn clone(&self) -> Row { Row { total: self.total + 2 } }
}
";
    let copied = |list: &str| {
        format!(
            "let row = Row {{ total: 0 }};\n    let rows = {list};\n    assert_eq!(price(rows[0].total), rows[0].total * 3);"
        )
    };
    let started = |call: &str| {
        format!(
            "let v = [1, 2];\n    let mut parts = v.iter();\n    parts.{call};\n    let n = parts.count() as i32;\n    assert_eq!(price(n), if n == 2 {{ 6 }} else {{ n * 3 }});"
        )
    };
    for (before, test) in [
        (
            counter("let mut row = self; row.total += by;"),
            added.to_string(),
        ),
        (
            counter(
                "let mut n = by; if n > 9 { n = 9; } match self { Row { total: n } => { *n += by; } }",
            ),
            added.to_string(),
        ),
        (own_clone.to_string(), copied("[row].to_vec()")),
        (own_clone.to_string(), copied("[[row]].concat()")),
        (String::new(), started("any(|part| *part == 1)")),
        (String::new(), started("position(|part| *part == 1)")),
    ] {
        let lib = format!("{before}{PRICE}");
        assert!(exposed(&lib, PRICE_CHANGE, &test)?, "{lib}{test}");
    }
    // The literal is just above the middle between two `f32`, so not 1.0.
    let lib = "pub fn cap(n: i32) -> f32 {
    let big: f32 = 1.00000005960464477539062500001;
    big.floor() * n.min(9) as f32
}
";
    let change = ("big * n as f32", "big.floor() * n.min(9) as f32");
    assert!(exposed(lib, change, "assert_eq!(cap(1), 1.0);")?);
    // The same method without the second name is followed.
    let lib = format!("{}{PRICE}", counter("self.total += by * 0;"));
    assert!(!exposed(&lib, PRICE_CHANGE, added)?);
    Ok(())
}
