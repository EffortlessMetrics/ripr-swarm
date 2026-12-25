//! #21440, #21436, #21437, #21439: a test that passes on one version of a changed
//! function and fails on the other is credited, whatever values the function
//! works on: lists, texts, maps, `Option`, `Result` and structs. The same functions
//! with a test that passes on both versions stay uncredited.
use ripr::domain::ExposureClass;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A source file whose `[[old|new]]` marks the change, the items beside the
/// test, its statements, and whether that test is credited: it passes on
/// exactly one version and ripr reads all of it.
struct Row {
    name: &'static str,
    source: &'static str,
    beside: &'static str,
    test: &'static str,
    credited: bool,
}

const FILTERED: &str = r"pub fn own(xs: &[i64]) -> Vec<i64> {
    xs.iter().copied().filter(|&x| x [[>|>=]] 10).collect()
}
";

const LENGTH: &str = r"pub fn own(xs: &[i64]) -> bool {
    xs.len() [[>|>=]] 3
}
";

const MEMBERSHIP: &str = r#"pub fn own(role: &str) -> bool {
    ["admin", [["root"|"owner"]]].contains(&role)
}
"#;

const PREFIX: &str = r#"pub fn own(name: &str) -> bool {
    name.starts_with([["test_"|"test"]])
}
"#;

const DEFAULT: &str = r#"use std::collections::HashMap;

pub fn own(k: &str) -> i64 {
    let m: HashMap<&str, i64> = [("a", 1), ("b", 2)].into_iter().collect();
    *m.get(k).unwrap_or([[&0|&1]])
}
"#;

const ENTRY: &str = r#"use std::collections::HashMap;

pub fn own(k: &str) -> i64 {
    let m: HashMap<&str, i64> = [("a", 1), ("b", [[2|3]])].into_iter().collect();
    *m.get(k).unwrap_or(&0)
}
"#;

const GUARD: &str = r#"pub fn own(x: i64) -> Result<i64, String> {
    if x < [[0|-1]] {
        return Err("negative".to_string());
    }
    Ok(x)
}
"#;

const MESSAGE: &str = r#"pub fn own(x: i64) -> Result<i64, String> {
    if x < 0 {
        return Err([["negative"|"negative age"]].to_string());
    }
    Ok(x)
}
"#;

const WRAPPED: &str = r"pub fn own(a: u32, b: u32) -> Option<u32> {
    Some(a [[-|+]] b)
}
";

const CHECKED: &str = r"pub fn own(a: u32, b: u32) -> Option<u32> {
    a.[[checked_sub|checked_add]](b)
}
";

const CASE: &str = r"pub fn own(s: &str) -> String {
    s.trim().[[to_lowercase|to_uppercase]]()
}
";

const WIDTH: &str = r#"pub fn own(n: i64) -> String {
    [[format!("{:03}", n)|format!("{:02}", n)]]
}
"#;

const LOOP: &str = r"pub fn own(xs: &[&str]) -> usize {
    let mut found = 0;
    for x in xs {
        if x.[[is_empty()|len() < 2]] {
            continue;
        }
        found += 1;
    }
    found
}
";

const ARM: &str = r#"pub fn own(code: u16) -> Option<&'static str> {
    match code {
        200..=299 => Some("ok"),
        [[404|410]] => Some("missing"),
        _ => None,
    }
}
"#;

const SETTER: &str = r"#[derive(Default)]
pub struct Counter {
    pub count: i64,
}

impl Counter {
    pub fn add(&mut self, k: i64) {
        self.count += if k > [[0|1]] { k } else { 0 };
    }
}
";

const GETTER: &str = r"const LIMIT: i64 = 10;

pub struct Counter {
    count: i64,
}

fn capped(k: i64) -> i64 {
    k.min(LIMIT)
}

impl Counter {
    pub fn new() -> Self {
        Self { count: 0 }
    }

    pub fn add(&mut self, k: i64) {
        self.count [[+=|-=]] capped(k);
    }

    pub fn count(&self) -> i64 {
        self.count
    }
}
";

/// Years like 1900 are the ones the change is about.
const LEAP: &str = r"pub fn own(year: u32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 [[!=|==]] 0)
}
";

const CHECK: &str = r"fn check(year: u32, want: bool) {
    assert_eq!(own(year), want);
}";

const ORDER: &str = r"pub fn own(xs: &[i64]) -> Vec<i64> {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| [[a.cmp(b)|b.cmp(a)]]);
    v
}
";

const LONGEST: &str = r#"pub fn own(words: &[&str]) -> String {
    words.iter().[[min_by_key|max_by_key]](|w| w.len()).copied().unwrap_or("").to_string()
}
"#;

const ID: &str = r"pub struct Id(u32);

impl Id {
    pub fn new(n: u32) -> Self {
        Id(n [[*|+]] n)
    }

    pub fn raw(n: u32) -> Self {
        Self(n)
    }

    pub fn get(&self) -> u32 {
        self.0
    }
}
";

const ROWS: &[Row] = &[
    Row {
        name: "unwrapped",
        source: WRAPPED,
        beside: "",
        test: "assert_eq!(own(7, 3).unwrap(), 10);",
        credited: true,
    },
    Row {
        name: "unwrapped_same",
        source: WRAPPED,
        beside: "",
        test: "assert_eq!(own(7, 0).unwrap(), 7);",
        credited: false,
    },
    Row {
        name: "checked",
        source: CHECKED,
        beside: "",
        test: "assert_eq!(own(7, 3), Some(10));",
        credited: true,
    },
    Row {
        name: "checked_same",
        source: CHECKED,
        beside: "",
        test: "assert_eq!(own(7, 0), Some(7));",
        credited: false,
    },
    Row {
        name: "filter",
        source: FILTERED,
        beside: "",
        test: "assert_eq!(own(&[10, 20]), vec![20]);",
        credited: true,
    },
    Row {
        name: "filter_past",
        source: FILTERED,
        beside: "",
        test: "assert_eq!(own(&[5, 20]), vec![20]);",
        credited: false,
    },
    Row {
        name: "filter_empty",
        source: FILTERED,
        beside: "",
        test: "assert!(own(&[10]).is_empty());",
        credited: true,
    },
    Row {
        name: "length",
        source: LENGTH,
        beside: "",
        test: "assert!(!own(&[1, 2, 3]));",
        credited: true,
    },
    Row {
        name: "length_past",
        source: LENGTH,
        beside: "",
        test: "assert!(own(&[1, 2, 3, 4]));",
        credited: false,
    },
    Row {
        name: "membership",
        source: MEMBERSHIP,
        beside: "",
        test: r#"assert!(own("root"));"#,
        credited: true,
    },
    Row {
        name: "membership_past",
        source: MEMBERSHIP,
        beside: "",
        test: r#"assert!(own("admin"));"#,
        credited: false,
    },
    Row {
        name: "prefix",
        source: PREFIX,
        beside: "",
        test: r#"assert!(!own("tests"));"#,
        credited: true,
    },
    Row {
        name: "prefix_past",
        source: PREFIX,
        beside: "",
        test: r#"assert!(own("test_x"));"#,
        credited: false,
    },
    Row {
        name: "default",
        source: DEFAULT,
        beside: "",
        test: r#"assert_eq!(own("z"), 0);"#,
        credited: true,
    },
    Row {
        name: "default_past",
        source: DEFAULT,
        beside: "",
        test: r#"assert_eq!(own("a"), 1);"#,
        credited: false,
    },
    Row {
        name: "entry",
        source: ENTRY,
        beside: "",
        test: r#"assert_eq!(own("b"), 2);"#,
        credited: true,
    },
    Row {
        name: "entry_past",
        source: ENTRY,
        beside: "",
        test: r#"assert_eq!(own("a"), 1);"#,
        credited: false,
    },
    Row {
        name: "guard",
        source: GUARD,
        beside: "",
        test: "assert!(own(-1).is_err());",
        credited: true,
    },
    Row {
        name: "guard_past",
        source: GUARD,
        beside: "",
        test: "assert!(own(-5).is_err());",
        credited: false,
    },
    Row {
        name: "message",
        source: MESSAGE,
        beside: "",
        test: r#"assert_eq!(own(-5), Err("negative".to_string()));"#,
        credited: true,
    },
    Row {
        name: "message_unread",
        source: MESSAGE,
        beside: "",
        test: "assert!(own(-5).is_err());",
        credited: false,
    },
    Row {
        name: "case",
        source: CASE,
        beside: "",
        test: r#"assert_eq!(own("Ab"), "ab");"#,
        credited: true,
    },
    // No input of the test has a letter, so both versions pass.
    Row {
        name: "case_same",
        source: CASE,
        beside: "",
        test: r#"assert_eq!(own(" 123 "), "123");"#,
        credited: false,
    },
    Row {
        name: "width",
        source: WIDTH,
        beside: "",
        test: r#"assert_eq!(own(7), "007");"#,
        credited: true,
    },
    Row {
        name: "width_same",
        source: WIDTH,
        beside: "",
        test: r#"assert_eq!(own(123), "123");"#,
        credited: false,
    },
    Row {
        name: "loop_body",
        source: LOOP,
        beside: "",
        test: r#"let words = vec!["", "a", "bc"];
    let found = own(&words);
    assert_eq!(found, 2);"#,
        credited: true,
    },
    Row {
        name: "loop_body_past",
        source: LOOP,
        beside: "",
        test: r#"let words = vec!["", "bc"];
    assert_eq!(own(&words), 1);"#,
        credited: false,
    },
    Row {
        name: "arm",
        source: ARM,
        beside: "",
        test: r#"assert_eq!(own(404), Some("missing"));"#,
        credited: true,
    },
    Row {
        name: "arm_past",
        source: ARM,
        beside: "",
        test: r#"assert_eq!(own(204), Some("ok"));"#,
        credited: false,
    },
    // The first assertion holds on both versions.
    Row {
        name: "second_call",
        source: FILTERED,
        beside: "",
        test: "assert_eq!(own(&[1]), vec![]);\n    assert_eq!(own(&[10, 11]), vec![11]);",
        credited: true,
    },
    // The test compares the function with itself.
    Row {
        name: "self_comparison",
        source: FILTERED,
        beside: "",
        test: "assert_eq!(own(&[10, 20]), own(&[10, 20]));",
        credited: false,
    },
    // An assertion before it fails on both versions.
    Row {
        name: "wrong_before",
        source: FILTERED,
        beside: "",
        test: "assert_eq!(own(&[1]), vec![1]);\n    assert_eq!(own(&[10, 20]), vec![20]);",
        credited: false,
    },
    // The test's input is not known.
    Row {
        name: "unread_input",
        source: FILTERED,
        beside: "",
        test: "let n = std::process::id() as i64;\n    assert_eq!(own(&[10, n]).len(), 1);",
        credited: false,
    },
    Row {
        name: "setter",
        source: SETTER,
        beside: "",
        test: "let mut c = Counter::default();\n    c.add(1);\n    assert_eq!(c.count, 1);",
        credited: true,
    },
    Row {
        name: "setter_past",
        source: SETTER,
        beside: "",
        test: "let mut c = Counter::default();\n    c.add(5);\n    assert_eq!(c.count, 5);",
        credited: false,
    },
    // The method calls a function of the file, which reads a constant.
    Row {
        name: "getter",
        source: GETTER,
        beside: "",
        test: "let mut c = Counter::new();\n    c.add(3);\n    c.add(30);\n    assert_eq!(c.count(), 13);",
        credited: true,
    },
    Row {
        name: "getter_past",
        source: GETTER,
        beside: "",
        test: "let mut c = Counter::new();\n    c.add(0);\n    assert_eq!(c.count(), 0);",
        credited: false,
    },
    // Code runs when the value is dropped, and no call shows it.
    Row {
        name: "dropped",
        source: r"pub struct Counter {
    pub count: i64,
}

impl Drop for Counter {
    fn drop(&mut self) {
        self.count = 0;
    }
}

impl Counter {
    pub fn add(&mut self, k: i64) {
        self.count += if k > [[0|1]] { k } else { 0 };
    }
}
",
        beside: "",
        test: "let mut c = Counter { count: 0 };\n    c.add(1);\n    assert_eq!(c.count, 1);",
        credited: false,
    },
    // Another `add` could be the one the test calls.
    Row {
        name: "operator",
        source: r"pub struct Counter {
    pub count: i64,
}

impl std::ops::Add<i64> for Counter {
    type Output = i64;
    fn add(self, k: i64) -> i64 {
        k
    }
}

impl Counter {
    pub fn add(&mut self, k: i64) {
        self.count += if k > [[0|1]] { k } else { 0 };
    }
}
",
        beside: "",
        test: "let mut c = Counter { count: 0 };\n    c.add(1);\n    assert_eq!(c.count, 1);",
        credited: false,
    },
    Row {
        name: "table",
        source: LEAP,
        beside: "",
        test: r"let rows: Vec<(u32, bool)> = vec![(2000, true), (1900, false)];
    for (year, want) in rows { assert_eq!(own(year), want); }",
        credited: true,
    },
    Row {
        name: "table_past",
        source: LEAP,
        beside: "",
        test: r"let rows: Vec<(u32, bool)> = vec![(2004, true), (2001, false)];
    for (year, want) in rows { assert_eq!(own(year), want); }",
        credited: false,
    },
    Row {
        name: "table_beside",
        source: LEAP,
        beside: "const ROWS: &[(u32, bool)] = &[(2000, true), (1900, false)];",
        test: "for (year, want) in ROWS { assert_eq!(own(*year), *want); }",
        credited: true,
    },
    Row {
        name: "helper",
        source: LEAP,
        beside: CHECK,
        test: "check(1900, false);",
        credited: true,
    },
    Row {
        name: "helper_past",
        source: LEAP,
        beside: CHECK,
        test: "check(2004, true);",
        credited: false,
    },
    Row {
        name: "helper_returns",
        source: LEAP,
        beside: r"fn check(year: u32, want: bool) {
    if year == 1900 {
        return;
    }
    assert_eq!(own(year), want);
}",
        test: "check(1900, false);",
        credited: false,
    },
    Row {
        name: "helper_ignores",
        source: LEAP,
        beside: "fn check(year: u32, _want: bool) { let _ = own(year); }",
        test: "check(1900, false);",
        credited: false,
    },
    Row {
        name: "helper_value",
        source: LEAP,
        beside: "fn century() -> u32 { 1900 }",
        test: "assert!(!own(century()));",
        credited: true,
    },
    Row {
        name: "order",
        source: ORDER,
        beside: "",
        test: "assert_eq!(own(&[2, 1]), vec![2, 1]);",
        credited: true,
    },
    Row {
        name: "order_same",
        source: ORDER,
        beside: "",
        test: "assert_eq!(own(&[2, 2]), vec![2, 2]);",
        credited: false,
    },
    Row {
        name: "longest",
        source: LONGEST,
        beside: "",
        test: r#"assert_eq!(own(&["a", "bbb"]), "bbb");"#,
        credited: true,
    },
    Row {
        name: "longest_same",
        source: LONGEST,
        beside: "",
        test: r#"assert_eq!(own(&["bbb"]), "bbb");"#,
        credited: false,
    },
    Row {
        name: "constructor",
        source: ID,
        beside: "",
        test: "let a = Id::new(16); assert_eq!(a.get(), 32);",
        credited: true,
    },
    Row {
        name: "constructor_same",
        source: ID,
        beside: "",
        test: "let a = Id::new(2); assert_eq!(a.get(), 4);",
        credited: false,
    },
    Row {
        name: "sibling",
        source: ID,
        beside: "",
        test: "let a = Id::new(16); let b = Id::raw(32); assert_eq!(a.get(), b.get());",
        credited: true,
    },
    Row {
        name: "sibling_itself",
        source: ID,
        beside: "",
        test: "let a = Id::new(16); let b = Id::new(16); assert_eq!(a.get(), b.get());",
        credited: false,
    },
];

/// `source` on both sides of its `[[old|new]]` mark, and the changed line.
fn versions(source: &str) -> Result<(String, String, usize), String> {
    let open = source.find("[[").ok_or("no mark")?;
    let bar = open + source[open..].find('|').ok_or("no mark")?;
    let close = bar + source[bar..].find("]]").ok_or("no mark")?;
    let (head, tail) = (&source[..open], &source[close + 2..]);
    Ok((
        format!("{head}{}{tail}", &source[open + 2..bar]),
        format!("{head}{}{tail}", &source[bar + 1..close]),
        head.matches('\n').count(),
    ))
}

/// The best class ripr gives each row's changed line.
fn classes(
    name: &str,
    rows: &[Row],
    beside: &str,
) -> Result<BTreeMap<String, Vec<ExposureClass>>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("two_runs_credit")
        .join(name);
    let mut files = vec![(
        "Cargo.toml".to_string(),
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n".to_string(),
    )];
    let mut library = beside.to_string();
    let mut diff = String::new();
    for (at, row) in rows.iter().enumerate() {
        // Each row has names of its own: ripr keeps what it knows about one
        // name together.
        let unique = |text: &str| {
            text.replace("Counter", &format!("Counter{at}"))
                .replace("Id", &format!("Id{at}"))
                .replace("own(", &format!("own{at}("))
        };
        let (old, new, line) = versions(&unique(row.source))?;
        let changed = line + 1;
        let text = |version: &str| {
            version
                .lines()
                .nth(line)
                .map(str::to_string)
                .ok_or("no changed line")
        };
        diff.push_str(&format!(
            "diff --git a/src/{file}.rs b/src/{file}.rs\n--- a/src/{file}.rs\n+++ b/src/{file}.rs\n@@ -{changed},1 +{changed},1 @@\n-{}\n+{}\n",
            text(&old)?,
            text(&new)?,
            file = row.name,
        ));
        library.push_str(&format!("pub mod {};\n", row.name));
        files.push((format!("src/{}.rs", row.name), new));
        let import = if row.source.contains("struct Counter") {
            format!("Counter{at}")
        } else if row.source.contains("struct Id") {
            format!("Id{at}")
        } else {
            format!("own{at}")
        };
        files.push((
            format!("tests/{}.rs", row.name),
            format!(
                "use subject::{}::{import};\n\n{}\n\n#[test]\nfn pins() {{\n    {}\n}}\n",
                row.name,
                unique(row.beside),
                unique(row.test)
            ),
        ));
    }
    files.push(("src/lib.rs".to_string(), library));
    files.push(("diff.patch".to_string(), diff));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    }
    for (path, text) in &files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut classes: BTreeMap<String, Vec<ExposureClass>> = BTreeMap::new();
    for finding in &report.findings {
        let row = finding
            .probe
            .location
            .file
            .file_stem()
            .ok_or("a finding without a file")?
            .to_string_lossy();
        classes
            .entry(row.to_string())
            .or_default()
            .push(finding.class.clone());
    }
    Ok(classes)
}

#[test]
fn a_test_that_one_version_fails_is_credited_and_no_other_is() -> Result<(), String> {
    let classes = classes("rows", ROWS, "")?;
    let mut wrong = Vec::new();
    for row in ROWS {
        let found = classes
            .get(row.name)
            .ok_or_else(|| format!("{}: no finding on the changed line", row.name))?;
        if found.contains(&ExposureClass::Exposed) != row.credited {
            wrong.push(format!("{}: {found:?}", row.name));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

/// A trait of the project can take `xs.len()` before the standard one, a macro
/// of the project can stand for `vec!`, and a type for `Vec` or `Result`.
#[test]
fn a_project_method_macro_or_type_of_a_standard_name_leaves_the_change_unread() -> Result<(), String>
{
    for (name, source, test, beside) in [
        (
            "own_method",
            LENGTH,
            "assert!(!own(&[1, 2, 3]));",
            "pub trait Sized2 {\n    fn len(self) -> usize;\n}\nimpl Sized2 for &[i64] {\n    fn len(self) -> usize {\n        0\n    }\n}\n",
        ),
        (
            "own_macro",
            r"pub fn own(n: i64) -> Vec<i64> {
    vec![n [[+|-]] 1]
}
",
            "assert_eq!(own(1), [2]);",
            "macro_rules! vec {\n    ($($t:tt)*) => { Vec::new() };\n}\n",
        ),
        (
            "own_type",
            r"pub struct Vec<T>(pub T);
pub fn own(xs: &[i64]) -> bool {
    let _: Option<Vec<i64>> = None;
    xs.len() [[>|>=]] 3
}
",
            "assert!(!own(&[1, 2, 3]));",
            "",
        ),
        (
            "own_error",
            r#"type Result<T, E> = std::result::Result<E, T>;
pub fn own(x: i64) -> Result<String, i64> {
    if x < [[0|-1]] {
        return Err("negative".to_string());
    }
    Ok(x)
}
"#,
            "assert!(own(-1).is_err());",
            "",
        ),
    ] {
        let rows = [Row {
            name,
            source,
            beside: "",
            test,
            credited: false,
        }];
        let classes = classes(name, &rows, beside)?;
        let found = classes.get(name).ok_or("no finding")?;
        assert!(
            !found.contains(&ExposureClass::Exposed),
            "{name}: {found:?}"
        );
    }
    Ok(())
}

/// Two modules have an `own`; the import settles which one a test calls.
#[test]
fn functions_of_one_name_are_told_apart_by_the_import() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("two_runs_credit_twins");
    let module = |k: &str| format!("pub fn own(xs: &[i64]) -> bool {{\n    xs.len() {k} 3\n}}\n");
    let test = |module: &str, input: &str| {
        format!(
            "use subject::{module}::own;\n\n#[test]\nfn pins() {{\n    assert!(own({input}));\n}}\n"
        )
    };
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n".to_string(),
        ),
        ("src/lib.rs", "pub mod a;\npub mod b;\n".to_string()),
        ("src/a.rs", module(">=")),
        ("src/b.rs", module(">=")),
        ("tests/a.rs", test("a", "&[1, 2, 3]")),
        ("tests/b.rs", test("b", "&[1, 2, 3, 4]")),
        (
            "diff.patch",
            ["a", "b"]
                .map(|file| {
                    format!(
                        "diff --git a/src/{file}.rs b/src/{file}.rs\n--- a/src/{file}.rs\n+++ b/src/{file}.rs\n@@ -2,1 +2,1 @@\n-    xs.len() > 3\n+    xs.len() >= 3\n"
                    )
                })
                .concat(),
        ),
    ];
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    }
    for (path, text) in &files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let credited = |file: &str| {
        report.findings.iter().any(|finding| {
            finding.probe.location.file.ends_with(file) && finding.class == ExposureClass::Exposed
        })
    };
    assert!(credited("src/a.rs"));
    assert!(!credited("src/b.rs"));
    Ok(())
}
