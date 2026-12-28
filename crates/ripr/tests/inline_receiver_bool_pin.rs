//! #21996: `assert!(V { name: "".to_string() }.is_blank())` pins the changed
//! `bool` method as `let v = V { .. }; assert!(v.is_blank());` does. A dot
//! inside the inline receiver used to be read as the method call's own dot.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const BEFORE: &str = "#[derive(Debug, Default)]
pub struct Item {
    pub size: f64,
    pub name: String,
}

#[derive(Debug)]
pub struct Tag(pub String);

impl Tag {
    pub fn is_blank(&self) -> bool {
        self.0.is_empty()
    }
}

impl Item {
    pub fn one(&self) -> u64 {
        1
    }
";

const ADDED: &str = "
    pub fn is_blank(&self) -> bool {
        self.name.is_empty()
    }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(test_attribute: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-inline-receiver-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let old = BEFORE.lines().count() + 1;
        let context: String = BEFORE.lines().map(|line| format!(" {line}\n")).collect();
        let added: String = ADDED.lines().map(|line| format!("+{line}\n")).collect();
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{old} +1,{} @@
{context}{added} }}
",
            old + ADDED.lines().count()
        );
        let test = format!(
            "use inline_receiver::*;\n\n#[test]\n{test_attribute}fn reads_the_answer() {{\n    {test}\n}}\n"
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
            "[package]\nname = \"inline_receiver\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write("src/lib.rs", &format!("{BEFORE}{ADDED}}}\n"))?;
        write("tests/answer.rs", &test)?;
        write("diff.patch", &patch)?;
        Ok(Self { root })
    }

    /// The class of the one finding, on the added body.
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
        match findings.as_slice() {
            [finding] if finding.probe.expression == "self.name.is_empty()" => {
                Ok(finding.class.clone())
            }
            _ => Err(format!("expected one finding on the body: {findings:?}")),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn class_of(attribute: &str, test: &str) -> Result<ExposureClass, String> {
    TempRepo::create(attribute, test)?.class()
}

#[test]
fn an_assert_on_an_inline_receiver_pins_a_bool_method() -> Result<(), String> {
    for test in [
        // The controls: a `let` receiver and a receiver with no dot in it.
        "let item = Item { size: 1.5, name: \"\".to_string() };\n    assert!(item.is_blank());",
        "assert!(Item { size: 1f64, name: String::new() }.is_blank());",
        // A method call, a float, a base expression and a multi-line literal.
        "assert!(Item { size: 1f64, name: \"\".to_string() }.is_blank());",
        "assert!(Item { size: 1.5, name: String::new() }.is_blank());",
        "assert!(!Item { size: 1f64, name: String::from(\"a.b\") }.is_blank());",
        "assert!(!Item { name: String::from(\"a\"), ..Default::default() }.is_blank());",
        // The owner's name in the receiver's string or comment is no call.
        "assert!(!Item { size: 1.5, /* is_blank() */ name: String::from(\"is_blank()\") }.is_blank());",
        "assert!(\n        !Item {\n            size: 1.5,\n            name: \"}.\".to_string(),\n        }\n        .is_blank(),\n        \"named\"\n    );",
    ] {
        assert_eq!(class_of("", test)?, ExposureClass::Exposed, "{test}");
    }
    Ok(())
}

#[test]
fn an_inline_receiver_that_does_not_pin_the_method_is_not_credited() -> Result<(), String> {
    for (attribute, test) in [
        // More than the call decides the condition.
        (
            "",
            "assert!(Item { size: 1.5, name: \"\".to_string() }.is_blank() || true);",
        ),
        // Something is chained after the call.
        (
            "",
            "assert!(Item { size: 1.5, name: \"\".to_string() }.is_blank().to_string().len() > 3);",
        ),
        // Another type's method of the same name.
        (
            "",
            "Item::default().is_blank();\n    assert!(Tag(\"\".to_string()).is_blank());",
        ),
        // The call is only in the failure message.
        (
            "",
            "assert!(Item::default().one() == 1, \"{}\", Item { size: 1.5, name: \"\".to_string() }.is_blank());",
        ),
        // The receiver itself calls the method: the outer call is not the one
        // an argument reader would find.
        (
            "",
            "assert!(Item { size: 1.5, name: Item::default().is_blank().to_string() }.is_blank());",
        ),
        // A test that expects a panic passes when the assertion fails.
        (
            "#[should_panic]\n",
            "assert!(Item { size: 1.5, name: \"a\".to_string() }.is_blank());",
        ),
    ] {
        assert_ne!(class_of(attribute, test)?, ExposureClass::Exposed, "{test}");
    }
    Ok(())
}
