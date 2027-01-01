//! #21971: a method the diff adds, whose whole body reads a field, is credited
//! by a test that pins its whole result. A changed getter, a name that another
//! function may have answered before the diff, and a test that checks only
//! part of the result, or nothing, keep the reading they had.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TYPES: &str = "#[derive(Debug, Clone, PartialEq)]
pub struct Tag(pub u64, pub u64);

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub size: u64,
    pub cap: u64,
    pub name: String,
}
";

/// One owner and its test. `owner` holds the method's lines inside
/// `impl <type>`; a line that starts with `-` is on the old side only, one
/// that starts with `+` on the new side only.
struct Row {
    name: &'static str,
    implementor: &'static str,
    owner: &'static str,
    /// Source after the `impl` block, in the notation of `owner`.
    beside: &'static str,
    test: String,
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(row: &Row) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-added-field-read-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let marked = format!(
            "{TYPES}
impl {} {{
    pub fn one(&self) -> u64 {{
        1
    }}
{}
}}
{}
",
            row.implementor, row.owner, row.beside
        );
        let (mut old, mut new) = (0, 0);
        let (mut hunk, mut lib) = (String::new(), String::new());
        for line in marked.lines() {
            let (mark, text) = match line.as_bytes().first() {
                Some(b'+') => ('+', &line[1..]),
                Some(b'-') => ('-', &line[1..]),
                _ => (' ', line),
            };
            old += usize::from(mark != '+');
            if mark != '-' {
                new += 1;
                lib.push_str(text);
                lib.push('\n');
            }
            hunk.push(mark);
            hunk.push_str(text);
            hunk.push('\n');
        }
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{old} +1,{new} @@
{hunk}"
        );
        let test = format!(
            "use field_read::*;

#[test]
fn reads_the_field() {{
    {}
}}
",
            row.test
        );
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, text))
                .map_err(|error| error.to_string())
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"field_read\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write("src/lib.rs", &lib)?;
        write("tests/field.rs", &test)?;
        write("diff.patch", &patch)?;
        Ok(Self { root })
    }

    /// The class of the one return-value finding.
    fn class(&self) -> Result<ExposureClass, String> {
        let findings = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings;
        let mut returns = findings
            .iter()
            .filter(|finding| finding.probe.family == ProbeFamily::ReturnValue);
        match (returns.next(), returns.next()) {
            (Some(only), None) => Ok(only.class.clone()),
            _ => Err(format!("want one return-value finding: {findings:#?}")),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn row(name: &'static str, implementor: &'static str, owner: &'static str, test: &str) -> Row {
    Row {
        name,
        implementor,
        owner,
        beside: "",
        test: test.to_string(),
    }
}

const SIZE: &str = "+    pub fn read(&self) -> u64 {\n+        self.size\n+    }";
const NAME: &str = "+    pub fn read(&self) -> &str {\n+        &self.name\n+    }";
/// Shares its field's name, so an assertion on any part of the call names the
/// changed field too.
const NAMESAKE: &str = "+    pub fn name(&self) -> &str {\n+        &self.name\n+    }";
const ITEM_SIZE: &str = "assert_eq!(Item { size: 2, cap: 5, name: String::new() }.read(), 2);";

/// Checks every row and reports all that read otherwise.
fn check(rows: &[Row], want_exposed: bool) -> Result<(), String> {
    let mut wrong = Vec::new();
    for row in rows {
        let class = TempRepo::create(row)?
            .class()
            .map_err(|error| format!("{}: {error}", row.name))?;
        if (class == ExposureClass::Exposed) != want_exposed {
            wrong.push(format!("{}: {class:?}", row.name));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn an_added_field_read_is_exposed_by_a_test_that_pins_its_result() -> Result<(), String> {
    check(
        &[
            row("field", "Item", SIZE, ITEM_SIZE),
            row(
                "borrowed field",
                "Item",
                NAME,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(item.read(), \"ab\");",
            ),
            row(
                "tuple field",
                "Tag",
                "+    pub fn read(&self) -> u64 {\n+        self.0\n+    }",
                "assert_eq!(Tag(1, 2).read(), 1);",
            ),
            row(
                "operator over tuple fields",
                "Tag",
                "+    pub fn read(&self) -> u64 {\n+        self.0 + self.1\n+    }",
                "assert_eq!(Tag(3, 4).read(), 7);",
            ),
            // Another reader completes this one, so a gate the new edge
            // refuses on must not withdraw it.
            row(
                "computed value in a gated impl",
                "Item",
                "}\n+#[cfg(unix)]\n+impl Item {\n+    pub fn read(&self) -> u64 {\n+        self.size * 2\n+    }",
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(item.read(), 4);",
            ),
        ],
        true,
    )
}

#[test]
fn a_test_that_does_not_pin_the_whole_result_is_not_credited() -> Result<(), String> {
    check(
        &[
            row(
                "result dropped",
                "Item",
                SIZE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    let _ = item.read();
    assert_eq!(item.cap, 5);",
            ),
            row(
                "compared with itself",
                "Item",
                SIZE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(item.read(), item.read());",
            ),
            row(
                "differs from one value",
                "Item",
                SIZE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_ne!(item.read(), 9);",
            ),
            row(
                "length only",
                "Item",
                NAME,
                "assert_eq!(Item { size: 2, cap: 5, name: \"ab\".to_string() }.read().len(), 2);",
            ),
            row(
                "length through a binding",
                "Item",
                NAME,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    let read = item.read();
    assert_eq!(read.len(), 2);",
            ),
            // A whole result elsewhere does not make up for a partial check.
            row(
                "length beside a dropped whole result",
                "Item",
                NAMESAKE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    let _ = item.name();
    assert_eq!(item.name().len(), 2);",
            ),
            row(
                "length of a parenthesized call",
                "Item",
                NAMESAKE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!((item.name()).len(), 2);",
            ),
            row(
                "length by a function around the call",
                "Item",
                NAMESAKE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(str::len(item.name()), 2);",
            ),
            row(
                "compared with itself by path",
                "Item",
                NAMESAKE,
                "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    assert_eq!(Item::name(&item), item.name());",
            ),
            Row {
                name: "method of another module's type of the same name",
                implementor: "Item",
                owner: NAMESAKE,
                beside: "pub mod other {
    pub struct Item { pub label: String }
    impl Item {
        pub fn name(&self) -> &str {
            &self.label
        }
    }
}",
                test: "let item = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    let _ = item.name();
    let other = other::Item { label: \"ab\".to_string() };
    assert_eq!(other.name(), \"ab\");"
                    .to_string(),
            },
        ],
        false,
    )
}

#[test]
fn a_name_that_answered_before_the_diff_is_not_credited() -> Result<(), String> {
    check(
        &[
            // The test passes on both versions of each of these.
            Row {
                name: "moved method named like the raw identifier marker",
                implementor: "Item",
                owner: "+    pub fn r(&self) -> u64 {\n+        self.size\n+    }",
                beside: "-impl Item {
-    pub fn r(&self) -> u64 {
-        self.cap - 3
-    }
-}",
                test: "assert_eq!(Item { size: 2, cap: 5, name: String::new() }.r(), 2);"
                    .to_string(),
            },
            row(
                "changed getter whose fields agree",
                "Item",
                "    pub fn read(&self) -> u64 {\n-        self.cap\n+        self.size\n    }",
                "let item = Item { size: 5, cap: 5, name: \"ab\".to_string() };
    assert_eq!(item.read(), 5);",
            ),
            Row {
                name: "trait default overridden by an inherent method",
                implementor: "Item",
                owner: SIZE,
                beside: "pub trait Read {
    fn read(&self) -> u64 {
        2
    }
}
impl Read for Item {}",
                test: ITEM_SIZE.to_string(),
            },
            Row {
                name: "method moved from another block",
                implementor: "Item",
                owner: SIZE,
                beside: "-impl Item {
-    pub fn read(&self) -> u64 {
-        self.cap - 3
-    }
-}",
                test: ITEM_SIZE.to_string(),
            },
            Row {
                name: "method of the type behind a removed Deref",
                implementor: "Item",
                owner: SIZE,
                beside: "impl Tag {
    pub fn read(&self) -> u64 {
        self.0
    }
}
-impl std::ops::Deref for Item {
-    type Target = Tag;
-    fn deref(&self) -> &Tag {
-        &Tag(2, 2)
-    }
-}",
                test: ITEM_SIZE.to_string(),
            },
            Row {
                name: "method of the type behind Deref",
                implementor: "Item",
                owner: SIZE,
                beside: "impl Tag {
    pub fn read(&self) -> u64 {
        self.0
    }
}
impl std::ops::Deref for Item {
    type Target = Tag;
    fn deref(&self) -> &Tag {
        &Tag(2, 2)
    }
}",
                test: ITEM_SIZE.to_string(),
            },
        ],
        false,
    )
}

const SIZE_NAMESAKE: &str = "+    pub fn size(&self) -> u64 {\n+        self.size\n+    }";
const NAME_NAMESAKE: &str = "+    pub fn name(&self) -> &str {\n+        &self.name\n+    }";

fn item_v() -> String {
    "let v = Item { size: 2, cap: 5, name: \"ab\".to_string() };".to_string()
}

/// #22217: ordinary `assert_eq!` spellings on a getter that shares its field name.
#[test]
fn ordinary_correct_test_spellings_expose_a_namesake_field_getter() -> Result<(), String> {
    let v = item_v();
    check(
        &[
            row(
                "local binds the call result",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} let size = v.size(); assert_eq!(size, 2);"),
            ),
            row(
                "local binds the expected literal",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} let size = 2; assert_eq!(v.size(), size);"),
            ),
            row(
                "getter compared with the field",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert_eq!(v.size(), v.size);"),
            ),
            row(
                "UFCS call",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert_eq!(Item::size(&v), 2);"),
            ),
            row(
                "Some wrapper",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert_eq!(Some(v.size()), Some(2));"),
            ),
            row(
                "tuple wrapper",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert_eq!((v.size(), v.cap), (2, 5));"),
            ),
            Row {
                name: "receiver from a test helper",
                implementor: "Item",
                owner: SIZE_NAMESAKE,
                beside: "pub fn make_v() -> Item {
    Item { size: 2, cap: 5, name: String::new() }
}",
                test: "let v = make_v();
assert_eq!(v.size(), 2);"
                    .to_string(),
            },
            row(
                "deref on the result",
                "Item",
                NAME_NAMESAKE,
                &format!("{v} assert_eq!(*v.name(), *\"ab\");"),
            ),
        ],
        true,
    )
}

/// #22217: partial checks and homonym spellings must stay uncredited.
#[test]
fn namesake_getter_partial_and_homonym_spellings_stay_not_credited() -> Result<(), String> {
    let v = item_v();
    check(
        &[
            row(
                "wrapper that is always present",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert!(Some(v.size()).is_some());"),
            ),
            row(
                "length only",
                "Item",
                NAME_NAMESAKE,
                &format!("{v} assert_eq!(v.name().len(), 2);"),
            ),
            row(
                "compared with itself",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert_eq!(v.size(), v.size());"),
            ),
            row(
                "UFCS compared with a method call",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} assert_eq!(Item::size(&v), v.size());"),
            ),
            row(
                "mut local rebound before assert",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} let mut size = v.size(); size = 2; assert_eq!(size, 2);"),
            ),
            row(
                "expected local is not a plain literal",
                "Item",
                SIZE_NAMESAKE,
                &format!("{v} let size = 0 + v.size(); assert_eq!(v.size(), size);"),
            ),
            Row {
                name: "shadowed crate helper",
                implementor: "Item",
                owner: SIZE_NAMESAKE,
                beside: "pub fn make_v() -> Item {
    Item { size: 2, cap: 5, name: String::new() }
}",
                test: format!(
                    "{v} let make_v = || Item {{ size: 2, cap: 5, name: String::new() }}; let v = make_v(); assert_eq!(v.size(), 2);"
                ),
            },
            Row {
                name: "custom deref unrelated to string peel",
                implementor: "Item",
                owner: SIZE_NAMESAKE,
                beside: "impl std::ops::Deref for Item {
    type Target = u64;
    fn deref(&self) -> &u64 {
        &self.size
    }
}",
                test: format!("{v} assert_eq!(*v, 2);"),
            },
            Row {
                name: "another type's method of the same name",
                implementor: "Item",
                owner: NAME_NAMESAKE,
                beside: "pub mod other {
    pub struct Item { pub label: String }
    impl Item {
        pub fn name(&self) -> &str {
            &self.label
        }
    }
}",
                test: "let v = Item { size: 2, cap: 5, name: \"ab\".to_string() };
    let _ = v.name();
    let other = other::Item { label: \"ab\".to_string() };
    assert_eq!(other.name(), \"ab\");"
                    .to_string(),
            },
        ],
        false,
    )
}
