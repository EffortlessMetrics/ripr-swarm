//! #22220: a new function in a new file comes with a new `mod` line. That
//! line swaps nothing, so a test that pins the function's result credits it as
//! it would in an existing file. A module the diff gates, retargets, moves or
//! replaces keeps the reading it had.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const GETTER: &str = "pub struct Item {
    pub size: u64,
    pub cap: u64,
}
impl Item {
    pub fn read(&self) -> u64 {
        self.size
    }
}
";
const CONSTANT: &str = "pub fn read() -> u64 {
    7
}
";
const CONSTANT_WITH_ITS_TEST: &str = "pub fn read() -> u64 {
    7
}
#[cfg(test)]
mod tests {
    #[test]
    fn read() {
        assert_eq!(super::read(), 7);
    }
}
";
const Q_AND_CONSTANT: &str = "pub struct Q;
pub fn read() -> u64 {
    7
}
";
const NAMED: &str = "pub fn read(value: u64) -> u64 {
    value
}
";
const GETTER_TEST: &str = "let item = Item { size: 2, cap: 5 };
    assert_eq!(item.read(), 2);";
const CONSTANT_TEST: &str = "assert_eq!(read(), 7);";

/// The two sides of a diff. `src/lib.rs` also holds one unchanged function.
struct Row {
    name: &'static str,
    /// Lines of `src/lib.rs` on each side.
    root: (&'static str, &'static str),
    /// Other files on each side: path and text, empty when absent.
    files: &'static [(&'static str, &'static str, &'static str)],
    /// The path the test imports from.
    module: &'static str,
    test: &'static str,
}

const ITEM_FILE: &str = "src/item.rs";

/// A unified diff that replaces the whole file, so each side's lines are all
/// removed or all added unless both sides hold them in order.
fn patch(path: &str, old: &str, new: &str) -> String {
    if old == new {
        return String::new();
    }
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let shared = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let side = |lines: &[&str], prefix: &str| match lines.is_empty() {
        true => ("/dev/null".to_string(), "0,0".to_string()),
        false => (format!("{prefix}/{path}"), format!("1,{}", lines.len())),
    };
    let ((from, old_range), (to, new_range)) = (side(&old, "a"), side(&new, "b"));
    let mode = match (old.is_empty(), new.is_empty()) {
        (true, _) => "new file mode 100644\n",
        (_, true) => "deleted file mode 100644\n",
        _ => "",
    };
    let mut text = format!(
        "diff --git a/{path} b/{path}\n{mode}--- {from}\n+++ {to}\n@@ -{old_range} +{new_range} @@\n"
    );
    let lines = old
        .iter()
        .take(shared)
        .map(|line| (' ', line))
        .chain(old.iter().skip(shared).map(|line| ('-', line)))
        .chain(new.iter().skip(shared).map(|line| ('+', line)));
    for (mark, line) in lines {
        text.push(mark);
        text.push_str(line);
        text.push('\n');
    }
    text
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(row: &Row) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-added-module-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        let lib = |lines: &str| format!("pub fn one() -> u64 {{\n    1\n}}\n{lines}");
        let (old, new) = (lib(row.root.0), lib(row.root.1));
        let mut diff = patch("src/lib.rs", &old, &new);
        write(&repo.root, "src/lib.rs", &new)?;
        for (path, old, new) in row.files {
            diff.push_str(&patch(path, old, new));
            if !new.is_empty() {
                write(&repo.root, path, new)?;
            }
        }
        let test = format!(
            "use added_module::{}::*;\n\n#[test]\nfn reads() {{\n    {}\n}}\n",
            row.module, row.test
        );
        write(&repo.root, "tests/reads.rs", &test)?;
        write(
            &repo.root,
            "Cargo.toml",
            "[package]\nname = \"added_module\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nextra = []\n\n[workspace]\n",
        )?;
        write(&repo.root, "diff.patch", &diff)?;
        Ok(repo)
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

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let path = root.join(path);
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|error| error.to_string())
}

/// Checks every row and reports all that read otherwise.
fn check(rows: &[Row], want: ExposureClass) -> Result<(), String> {
    let mut wrong = Vec::new();
    for row in rows {
        let class = TempRepo::create(row)?
            .class()
            .map_err(|error| format!("{}: {error}", row.name))?;
        if class != want {
            wrong.push(format!("{}: {class:?}", row.name));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

const ITEM: &str = "item";
/// An older module of the same name whose function gives the same value.
const OLD_ITEM: &str = "pub mod item {
    pub fn read() -> u64 {
        7
    }
}
";
const INNER_CONSTANT: &str = "pub mod inner {
    pub fn read() -> u64 {
        7
    }
}
";
const WRAPPER: &str = "pub struct Inner;
impl Inner {
    pub fn read(&self) -> u64 {
        7
    }
}
pub struct Wrapper(pub Inner);
impl std::ops::Deref for Wrapper {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}
";
const WRAPPER_RAW_DEREF: &str = "pub struct Inner;
impl Inner {
    pub fn read(&self) -> u64 {
        7
    }
}
pub struct Wrapper(pub Inner);
impl std::ops::Deref for Wrapper {
    type Target = Inner;
    fn r#deref(&self) -> &Inner {
        &self.0
    }
}
";
const WRAPPER_WITHOUT_DEREF: &str = "pub struct Inner;
impl Inner {
    pub fn read(&self) -> u64 {
        7
    }
}
pub struct Wrapper(pub Inner);
";
const WRAPPER_CONSTANT: &str = "use crate::wrap::Wrapper;
impl Wrapper {
    pub fn read(&self) -> u64 {
        7
    }
}
";
const OLD_RAW_ITEM: &str = "pub mod item {
    pub fn r#read() -> u64 {
        7
    }
}
";
const OLD_GETTER: &str = "pub mod item {
    pub struct Item {
        pub size: u64,
        pub cap: u64,
    }
    impl Item {
        pub fn read(&self) -> u64 {
            self.size
        }
    }
}
";
const NEW_GETTER: &[(&str, &str, &str)] = &[(ITEM_FILE, "", GETTER)];
const NEW_CONSTANT: &[(&str, &str, &str)] = &[(ITEM_FILE, "", CONSTANT)];

#[test]
fn a_new_function_in_a_new_file_is_exposed_by_a_test_that_pins_it() -> Result<(), String> {
    check(
        &[
            Row {
                name: "field read",
                root: ("", "pub mod item;\n"),
                files: NEW_GETTER,
                module: ITEM,
                test: GETTER_TEST,
            },
            Row {
                name: "constant",
                root: ("", "/// Items.\npub mod item;\n"),
                files: NEW_CONSTANT,
                module: ITEM,
                test: CONSTANT_TEST,
            },
            Row {
                name: "unit test named after the function",
                root: ("", "pub mod item;\n"),
                files: &[(ITEM_FILE, "", CONSTANT_WITH_ITS_TEST)],
                module: ITEM,
                test: "",
            },
            Row {
                name: "existing module, unrelated import removed",
                root: ("pub mod item;\nuse std::item;\n", "pub mod item;\n"),
                files: &[(ITEM_FILE, "pub struct Q;\n", Q_AND_CONSTANT)],
                module: ITEM,
                test: CONSTANT_TEST,
            },
            Row {
                name: "bare name",
                root: ("", "pub mod item;\n"),
                files: &[(ITEM_FILE, "", NAMED)],
                module: ITEM,
                test: "assert_eq!(read(3), 3);",
            },
            Row {
                name: "another type has a method of that name",
                root: (
                    "pub struct Bag;\nimpl Bag {\n    pub fn read(&self) -> u64 {\n        2\n    }\n}\n",
                    "pub struct Bag;\nimpl Bag {\n    pub fn read(&self) -> u64 {\n        2\n    }\n}\npub mod item;\n",
                ),
                files: NEW_GETTER,
                module: ITEM,
                test: GETTER_TEST,
            },
            Row {
                name: "two new modules",
                root: ("", "pub mod shop;\n"),
                files: &[
                    ("src/shop/mod.rs", "", "pub mod item;\n"),
                    ("src/shop/item.rs", "", GETTER),
                ],
                module: "shop::item",
                test: GETTER_TEST,
            },
        ],
        ExposureClass::Exposed,
    )
}

#[test]
fn a_module_the_diff_gates_retargets_or_replaces_is_not_credited() -> Result<(), String> {
    let constant = |name, root, files| Row {
        name,
        root,
        files,
        module: ITEM,
        test: CONSTANT_TEST,
    };
    check(
        &[
            constant(
                "gated",
                ("", "#[cfg(feature = \"extra\")]\npub mod item;\n"),
                NEW_CONSTANT,
            ),
            constant(
                "retargeted",
                ("", "#[path = \"item.rs\"]\npub mod item;\n"),
                NEW_CONSTANT,
            ),
            constant(
                "gate removed",
                ("#[cfg(unix)]\npub mod item;\n", "pub mod item;\n"),
                NEW_CONSTANT,
            ),
            constant(
                "path removed",
                ("#[path = \"other.rs\"]\npub mod item;\n", "pub mod item;\n"),
                &[
                    ("src/other.rs", "pub struct Q;\n", "pub struct Q;\n"),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "inline module replaced",
                (
                    "pub mod item {\n    macro_rules! make {\n        ($n:ident) => {\n            pub fn $n() -> u64 {\n                7\n            }\n        };\n    }\n    make!(read);\n}\n",
                    "pub mod item;\n",
                ),
                NEW_CONSTANT,
            ),
            constant(
                "moved from another module",
                ("pub mod old;\n", "pub mod old;\npub mod item;\n"),
                &[
                    (
                        "src/old.rs",
                        "pub fn two() {}\npub fn read() -> u64 {\n    7\n}\n",
                        "pub fn two() {}\n",
                    ),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "moved, with a comment before the old name",
                ("pub mod old;\n", "pub mod old;\npub mod item;\n"),
                &[
                    (
                        "src/old.rs",
                        "pub fn two() {}\npub fn /* old */ read() -> u64 {\n    7\n}\n",
                        "pub fn two() {}\n",
                    ),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "renamed import replaced",
                (
                    "pub mod old;\npub use old as item;\n",
                    "pub mod old;\npub mod item;\n",
                ),
                &[
                    ("src/old.rs", CONSTANT, CONSTANT),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "included module replaced",
                ("include!(\"old.rs\");\n", "pub mod item;\n"),
                &[
                    (
                        "src/old.rs",
                        "pub mod item {\n    pub fn read() -> u64 {\n        7\n    }\n}\n",
                        "pub mod item {\n    pub fn read() -> u64 {\n        7\n    }\n}\n",
                    ),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "any attribute",
                ("", "#[doc(hidden)]\npub mod item;\n"),
                NEW_CONSTANT,
            ),
            Row {
                name: "inline module replaced below a new one",
                root: (
                    "pub fn old() -> u64 {\n    7\n}\npub mod inner {\n    pub use super::old as read;\n}\n",
                    "pub fn old() -> u64 {\n    7\n}\nmod item;\npub use item::inner;\n",
                ),
                files: &[(ITEM_FILE, "", INNER_CONSTANT)],
                module: "inner",
                test: CONSTANT_TEST,
            },
            Row {
                name: "method shadowing the one a deref reached",
                root: ("pub mod wrap;\n", "pub mod wrap;\nmod item;\n"),
                files: &[
                    ("src/wrap.rs", WRAPPER, WRAPPER),
                    (ITEM_FILE, "", WRAPPER_CONSTANT),
                ],
                module: "wrap",
                test: "assert_eq!(Wrapper(Inner).read(), 7);",
            },
            Row {
                name: "method shadowing the one a raw deref reached",
                root: ("pub mod wrap;\n", "pub mod wrap;\nmod item;\n"),
                files: &[
                    ("src/wrap.rs", WRAPPER_RAW_DEREF, WRAPPER_RAW_DEREF),
                    (ITEM_FILE, "", WRAPPER_CONSTANT),
                ],
                module: "wrap",
                test: "assert_eq!(Wrapper(Inner).read(), 7);",
            },
            Row {
                name: "method replacing the one a removed deref reached",
                root: ("pub mod wrap;\n", "pub mod wrap;\nmod item;\n"),
                files: &[
                    ("src/wrap.rs", WRAPPER, WRAPPER_WITHOUT_DEREF),
                    (ITEM_FILE, "", WRAPPER_CONSTANT),
                ],
                module: "wrap",
                test: "assert_eq!(Wrapper(Inner).read(), 7);",
            },
            constant(
                "glob import replaced",
                ("mod old;\npub use old::*;\n", "mod old;\npub mod item;\n"),
                &[
                    ("src/old.rs", OLD_ITEM, OLD_ITEM),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "glob import shadowed",
                (
                    "mod old;\npub use old::*;\n",
                    "mod old;\npub use old::*;\npub mod item;\n",
                ),
                &[
                    ("src/old.rs", OLD_ITEM, OLD_ITEM),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            constant(
                "raw name of the older function",
                ("mod old;\npub use old::*;\n", "mod old;\npub mod item;\n"),
                &[
                    ("src/old.rs", OLD_RAW_ITEM, OLD_RAW_ITEM),
                    (ITEM_FILE, "", CONSTANT),
                ],
            ),
            Row {
                name: "getter replacing a glob import",
                root: ("mod old;\npub use old::*;\n", "mod old;\npub mod item;\n"),
                files: &[
                    ("src/old.rs", OLD_GETTER, OLD_GETTER),
                    (ITEM_FILE, "", GETTER),
                ],
                module: ITEM,
                test: GETTER_TEST,
            },
            Row {
                name: "under a new gated inline module",
                root: (
                    "",
                    "#[cfg(feature = \"extra\")]\npub mod shop {\n    pub mod item;\n}\n",
                ),
                files: &[("src/shop/item.rs", "", CONSTANT)],
                module: "shop::item",
                test: CONSTANT_TEST,
            },
            constant(
                "changed function under a new declaration",
                ("", "pub mod item;\n"),
                &[(ITEM_FILE, "pub fn read() -> u64 {\n    6\n}\n", CONSTANT)],
            ),
        ],
        ExposureClass::PropagationUnknown,
    )
}
