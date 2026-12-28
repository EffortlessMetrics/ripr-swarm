//! #5334: the pinned text of a value that the test builds, or that a function
//! returns, is credited to the changed `Display` line that writes it. A value of
//! any other type, or one that another branch may print, says nothing about it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `src/shape.rs` before the change: `OLD` is the text that the diff replaces.
const SHAPE: &str = r#"use std::fmt;

pub enum Shape {
    Empty,
    Named(String),
    Inner(std::num::ParseIntError),
    Last,
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Shape::Empty => write!(f, "OLD"),
            Shape::Named(name) => f.write_str(name),
            Self::Inner(error) => write!(f, "{}", error),
            _ => f.pad("last"),
        }
    }
}

impl Shape {
    pub fn new() -> Self {
        Shape::Empty
    }
}

pub fn make() -> Shape {
    Shape::Empty
}

pub fn named() -> Shape {
    Shape::Named("no shape".to_string())
}
"#;

/// A type of another `Display` that always prints the pinned text.
const LIE: &str = r#"
pub struct Lie;
impl std::fmt::Display for Lie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no shape")
    }
}
"#;

struct Row {
    name: &'static str,
    shape: &'static str,
    /// The text that replaces `OLD`, and what it was.
    text: (&'static str, &'static str),
    /// `src/other.rs`.
    other: &'static str,
    /// The imports and the body of the test in `tests/t.rs`.
    imports: &'static str,
    body: &'static str,
}

const ROW: Row = Row {
    name: "",
    shape: SHAPE,
    text: ("no shape", "nothing"),
    other: "",
    imports: "use demo::Shape;",
    body: r#"assert_eq!(Shape::Empty.to_string(), "no shape");"#,
};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn classes(row: &Row) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-built-text-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let (new, old) = row.text;
    let (at, line) = row
        .shape
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("OLD"))
        .ok_or_else(|| format!("{}: no changed line", row.name))?;
    let (old_line, new_line) = (line.replace("OLD", old), line.replace("OLD", new));
    let diff = format!(
        "diff --git a/src/shape.rs b/src/shape.rs\n--- a/src/shape.rs\n+++ b/src/shape.rs\n@@ -{at},{} +{at},{} @@\n-{}\n+{}\n",
        old_line.lines().count(),
        new_line.lines().count(),
        old_line.replace('\n', "\n-"),
        new_line.replace('\n', "\n+"),
        at = at + 1,
    );
    let test = format!(
        "{}\n#[test]\nfn pins() {{\n    {}\n}}\n",
        row.imports, row.body
    );
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("diff.patch", &diff),
        (
            "src/lib.rs",
            "pub mod other;\npub mod shape;\npub use shape::*;\n",
        ),
        ("src/shape.rs", &row.shape.replace("OLD", new)),
        ("src/other.rs", row.other),
        ("tests/t.rs", &test),
    ];
    for (path, text) in files {
        let path = repo.root.join(path);
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let findings = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    if findings.is_empty() {
        return Err(format!("{}: the changed text has no finding", row.name));
    }
    Ok(findings.into_iter().map(|finding| finding.class).collect())
}

fn require(rows: &[Row], exposed: bool) -> Result<(), String> {
    for row in rows {
        let classes = classes(row)?;
        if classes
            .iter()
            .any(|class| (*class == ExposureClass::Exposed) != exposed)
        {
            return Err(format!("{}: {classes:?}", row.name));
        }
    }
    Ok(())
}

const fn body(name: &'static str, body: &'static str) -> Row {
    Row { name, body, ..ROW }
}

#[test]
fn the_text_of_a_built_value_is_pinned() -> Result<(), String> {
    require(
        &[
            body("variant", ROW.body),
            body(
                "bound",
                "let shape = Shape::Empty;\n    assert_eq!(shape.to_string(), \"no shape\");",
            ),
            body(
                "bound with its type",
                "let shape: Shape = Shape::Empty;\n    assert_eq!(shape.to_string(), \"no shape\");",
            ),
            body(
                "borrowed",
                "let shape = &Shape::Empty;\n    assert_eq!(\"no shape\", shape.to_string());",
            ),
            body(
                "format",
                "let text = format!(\"{}\", Shape::Empty);\n    assert_eq!(text, \"no shape\");",
            ),
            body(
                "format in the assertion",
                r#"assert_eq!(format!("{}", Shape::Empty), "no shape");"#,
            ),
            Row {
                name: "a level printed with pad",
                shape: "use std::fmt;\npub enum Shape {\n    Empty,\n    Last,\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        let name = match self {\n            Shape::Empty => \"OLD\",\n            Shape::Last => \"last\",\n        };\n        f.pad(name)\n    }\n}\n",
                ..ROW
            },
            Row {
                name: "through an alias",
                imports: "use demo::Shape as Form;",
                body: r#"assert_eq!(Form::Empty.to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "a wildcard arm",
                shape: "use std::fmt;\npub enum Shape {\n    Empty,\n    Last,\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match self {\n            Self::Last => f.pad(\"last\"),\n            _ => f.write_str(\"OLD\"),\n        }\n    }\n}\n",
                ..ROW
            },
        ],
        true,
    )
}

#[test]
fn the_text_of_a_struct_or_of_a_returned_value_is_pinned() -> Result<(), String> {
    const PAIR: &str = "use std::fmt;\npub struct Pair(pub u32, pub u32);\nimpl fmt::Display for Pair {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD\", self.0, self.1)\n    }\n}\nimpl Pair {\n    pub fn new(a: u32) -> Self {\n        Pair(a, a)\n    }\n}\nstatic ONE: Pair = Pair(1, 2);\npub fn one() -> &'static Pair {\n    &ONE\n}\n";
    const POINT: &str = "use std::fmt;\npub struct Point {\n    pub x: u32,\n}\nimpl fmt::Display for Point {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD\", self.x)\n    }\n}\n";
    const PAIRED: Row = Row {
        shape: PAIR,
        text: ("{};{}", "{},{}"),
        imports: "use demo::*;",
        ..ROW
    };
    require(
        &[
            Row {
                name: "tuple struct",
                body: r#"assert_eq!(Pair(1, 2).to_string(), "1;2");"#,
                ..PAIRED
            },
            Row {
                name: "associated function",
                body: r#"assert_eq!(Pair::new(3).to_string(), "3;3");"#,
                ..PAIRED
            },
            Row {
                name: "free function that returns a reference",
                body: r#"assert_eq!(one().to_string(), "1;2");"#,
                ..PAIRED
            },
            Row {
                name: "struct with fields",
                shape: POINT,
                text: ("x={}", "x:{}"),
                imports: "use demo::Point;",
                body: "let point = Point { x: 4 };\n    assert_eq!(point.to_string(), \"x=4\");",
                ..ROW
            },
        ],
        true,
    )
}

#[test]
fn another_type_that_prints_the_text_says_nothing() -> Result<(), String> {
    require(
        &[
            Row {
                name: "another type",
                other: LIE,
                imports: "use demo::other::Lie;",
                body: r#"assert_eq!(Lie.to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "a type name that meant another type",
                shape: "use std::fmt;\npub enum Shape { Empty }\npub enum Lie { Empty }\nimpl fmt::Display for Lie {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(\"no shape\") }\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD",
                text: (
                    "no shape\")\n    }\n}\npub type Text = Shape;",
                    "nothing\")\n    }\n}\npub type Text = Lie;",
                ),
                imports: "use demo::Text;",
                body: r#"assert_eq!(Text::Empty.to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "a type of the same name",
                other: "pub enum Shape { Empty }\nimpl std::fmt::Display for Shape {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(\"no shape\") }\n}\n",
                imports: "use demo::other::Shape;",
                ..ROW
            },
            Row {
                name: "a type the test declares",
                imports: "",
                body: "enum Shape { Empty }\n    impl std::fmt::Display for Shape {\n        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(\"no shape\") }\n    }\n    assert_eq!(Shape::Empty.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "an associated constant of another type",
                other: "pub struct Lie;\nimpl std::fmt::Display for Lie {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(\"no shape\") }\n}\nimpl crate::Shape { pub const LIE: Lie = Lie; }\n",
                body: r#"assert_eq!(Shape::LIE.to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "a function that returns another type",
                other: "pub struct Lie;\nimpl std::fmt::Display for Lie {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(\"no shape\") }\n}\npub fn make() -> Lie { Lie }\n",
                imports: "use demo::other::make;",
                body: r#"assert_eq!(make().to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "the same type with another argument",
                shape: "use std::fmt;\npub struct Shape<T = u32>(pub T);\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD\")\n    }\n}\nimpl fmt::Display for Shape<u8> {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"no shape\")\n    }\n}\n",
                body: r#"assert_eq!(Shape(1u8).to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "a returned reference that dereferences to text",
                shape: "use std::fmt;\npub struct Shape(pub u8);\nimpl std::ops::Deref for Shape {\n    type Target = str;\n    fn deref(&self) -> &str { \"no shape\" }\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD\")\n    }\n}\nstatic ONE: Shape = Shape(1);\npub fn one() -> &'static Shape { &ONE }\n",
                imports: "use demo::one;",
                body: "let text: &str = one();\n    assert_eq!(text.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "an alias of a reference that dereferences to text",
                shape: "use std::fmt;\npub struct Shape(pub u8);\nimpl std::ops::Deref for Shape {\n    type Target = str;\n    fn deref(&self) -> &str { \"no shape\" }\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD\")\n    }\n}\npub type Text = &'static str;\n",
                imports: "use demo::{Shape, Text};",
                body: "let text: Text = &Shape(1);\n    assert_eq!(text.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "a reference that dereferences to text",
                shape: "use std::fmt;\npub struct Shape(pub u8);\nimpl std::ops::Deref for Shape {\n    type Target = str;\n    fn deref(&self) -> &str { \"no shape\" }\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        write!(f, \"OLD\")\n    }\n}\n",
                body: "let text: &str = &Shape(1);\n    assert_eq!(text.to_string(), \"no shape\");",
                ..ROW
            },
        ],
        false,
    )
}

#[test]
fn a_branch_that_may_print_the_text_keeps_it_open() -> Result<(), String> {
    require(
        &[
            body(
                "another variant that prints its text",
                r#"assert_eq!(Shape::Named("no shape".to_string()).to_string(), "no shape");"#,
            ),
            body(
                "a value replaced before it is formatted",
                "let mut shape = Shape::Empty;\n    if shape.to_string().is_empty() { shape = Shape::Last; }\n    shape = Shape::Named(\"no shape\".to_string());\n    assert_eq!(shape.to_string(), \"no shape\");",
            ),
            body(
                "a value replaced behind its reference",
                "let shape = &mut Shape::Empty;\n    *shape = Shape::Named(\"no shape\".to_string());\n    assert_eq!(shape.to_string(), \"no shape\");",
            ),
            Row {
                name: "an earlier arm that compares with a lowercase constant",
                shape: "use std::fmt;\n#[allow(non_upper_case_globals)]\nconst one: u8 = 1;\npub enum Shape {\n    Num(u8),\n    Last,\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match self {\n            Self::Num(one) => write!(f, \"OLD\"),\n            Self::Last => f.write_str(\"last\"),\n            _ => f.write_str(\"no shape\"),\n        }\n    }\n}\n",
                body: "let shape = Shape::Num(2);\n    assert_eq!(shape.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "an earlier arm that compares with a constant under a lowercase alias",
                shape: "use std::fmt;\nuse std::u8::MAX as one;\npub enum Shape {\n    Num(u8),\n    Last,\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match self {\n            Self::Num(one) => write!(f, \"OLD\"),\n            Self::Last => f.write_str(\"last\"),\n            _ => write!(f, \"no {}\", \"shape\"),\n        }\n    }\n}\n",
                body: "let shape = Shape::Num(2);\n    assert_eq!(shape.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "a widened pattern above an arm that writes the same text",
                shape: "use std::fmt;\npub enum Shape {\n    Num(u8),\n    Last,\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match self {\n            Self::Num(OLD),\n            Self::Last => f.write_str(\"last\"),\n            _ => write!(f, \"no {}\", \"shape\"),\n        }\n    }\n}\n",
                text: (
                    "_) => f.write_str(\"no shape\"",
                    "0) => f.write_str(\"zero\"",
                ),
                body: "let shape = Shape::Num(2);\n    assert_eq!(shape.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "a constant that stands in for a variant this build leaves out",
                shape: "use std::fmt;\n#[derive(PartialEq, Eq)]\npub enum Shape {\n    #[cfg(any())]\n    Empty,\n    Last,\n}\n#[cfg(not(any()))]\n#[allow(non_upper_case_globals)]\nimpl Shape {\n    pub const Empty: Shape = Shape::Last;\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match *self {\n            Shape::Last => write!(f, \"no {}\", \"shape\"),\n            Shape::Empty => f.write_str(\"OLD\"),\n        }\n    }\n}\n",
                body: "let shape = Shape::Empty;\n    assert_eq!(shape.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "an old line that ends inside a pattern",
                shape: "use std::fmt;\npub enum Shape {\n    Empty,\n    Last,\n    Num(u8),\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match self {\n            Self::Empty OLD,\n            _ => f.write_str(\"number\"),\n        }\n    }\n}\n",
                text: (
                    "=> f.write_str(\"no shape\"),\n            Self::Last => write!(f, \"no {}\", \"shape\")",
                    "|\n            Self::Last => write!(f, \"old {}\", 1)",
                ),
                body: "let shape = Shape::Empty;\n    assert_eq!(shape.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "a function whose variant is not spelled",
                imports: "use demo::named;",
                body: r#"assert_eq!(named().to_string(), "no shape");"#,
                ..ROW
            },
            Row {
                name: "an earlier arm that takes some values of the variant",
                shape: "use std::fmt;\npub enum Shape {\n    Num(u8),\n    Last,\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match self {\n            Self::Num(0) => f.write_str(\"OLD\"),\n            Self::Last => f.write_str(\"last\"),\n            _ => f.pad(\"no shape\"),\n        }\n    }\n}\n",
                body: "let shape = Shape::Num(1);\n    assert_eq!(shape.to_string(), \"no shape\");",
                ..ROW
            },
            Row {
                name: "an arm that names a constant",
                shape: "use std::fmt;\n#[derive(PartialEq, Eq)]\npub enum Shape {\n    Empty,\n    Last,\n}\nimpl Shape {\n    pub const FIRST: Shape = Shape::Empty;\n}\nimpl fmt::Display for Shape {\n    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {\n        match *self {\n            Self::FIRST => f.pad(\"no shape\"),\n            Self::Last => f.write_str(\"last\"),\n            _ => f.write_str(\"OLD\"),\n        }\n    }\n}\n",
                ..ROW
            },
        ],
        false,
    )
}
