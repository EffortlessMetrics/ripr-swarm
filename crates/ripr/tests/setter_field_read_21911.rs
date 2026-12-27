//! A setter whose parameter has the name of the field it sets (#21911).
//! `self.name = name.trim().to_string()` read `exposed` from any exact
//! assertion that spells `name`: a read before the call, a read of another
//! value, a local of the test. Only a read of what the call wrote counts.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.0);
    }
}

const BORROWED: &str = "pub fn named(&mut self, name: &str) {";
const BY_VALUE: &str = "pub fn named(mut self, name: &str) -> Self {";

/// What the tests put an `Opts` into.
const APP: &str = "static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());\npub fn last() -> String {\n    LAST.lock().unwrap().clone()\n}\nimpl Opts {\n    pub fn publish(&self) {\n        *LAST.lock().unwrap() = self.name.clone();\n    }\n    pub fn save(&self, out: &mut Vec<String>) {\n        out.push(self.name.clone());\n    }\n}\npub struct Editor<'a>(pub &'a mut Opts);\nimpl Editor<'_> {\n    pub fn rename(&mut self, name: &str) {\n        self.0.named(name);\n    }\n}\npub struct Wrap {\n    pub size: Opts,\n}\n#[derive(Default)]\npub struct App {\n    pub opts: Opts,\n    pub n: u32,\n}\n";

/// Whether some finding of the changed line reads `exposed`.
fn exposed(signature: &str, more: &str, test: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!("ripr-setter-field-read-{}-{sequence}", std::process::id());
    let repo = TempRepo(std::env::temp_dir().join(name));
    let write = |path: &str, text: &str| {
        let path = repo.0.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(path, text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let (old, new) = (
        "self.name = name.to_string();",
        "self.name = name.trim().to_string();",
    );
    let head = format!(
        "#[derive(Default, Clone, Debug, PartialEq)]\npub struct Opts {{\n    pub name: String,\n    pub size: u32,\n}}\nimpl Opts {{\n    {signature}\n"
    );
    let tail = if signature == BY_VALUE {
        "        self\n    }\n"
    } else {
        "    }\n"
    };
    write(
        "src/lib.rs",
        &format!("{head}        {new}\n{tail}{more}}}\n{APP}"),
    )?;
    write(
        "tests/it.rs",
        &format!(
            "use app::{{App, Editor, Opts, Wrap}};\n#[test]\nfn checks() {{\n    {test}\n}}\n"
        ),
    )?;
    let context: String = head.lines().map(|line| format!(" {line}\n")).collect();
    let count = head.lines().count() + 1;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{context}-        {old}\n+        {new}\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    if output.findings.is_empty() {
        return Err("no finding".to_string());
    }
    Ok(output
        .findings
        .iter()
        .any(|finding| finding.class.as_str() == "exposed"))
}

#[test]
fn an_assertion_that_reads_nothing_the_setter_wrote_reads_weak() -> Result<(), String> {
    for test in [
        "let mut x = Opts::default();\n    assert_eq!(x.name, \"\");\n    x.named(\" a \");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let y = Opts::default();\n    assert_eq!(y.name, \"\");",
        "let mut x = Opts::default();\n    let y = x.clone();\n    x.named(\" a \");\n    assert_eq!(y.name, \"\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    x.name = \"z\".to_string();\n    assert_eq!(x.name, \"z\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    x = Opts::default();\n    assert_eq!(x.name, \"\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let x = Opts::default();\n    assert_eq!(x.name, \"\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let name = \"q\";\n    assert_eq!(name, \"q\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    assert_eq!(x.size, 0, \"name\");",
        "let mut x = Opts::default();\n    let name = \" a \";\n    x.named(name);\n    assert_eq!(name, \" a \");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    {\n        let x = Opts::default();\n        assert_eq!(x.name, \"\");\n    }",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    assert_eq!(x.size.to_string(), \"0\");",
        "let mut x = Opts::default();\n    if x.size == 0 {\n        assert_eq!(x.name, \"\");\n    }\n    x.named(\" a \");",
    ] {
        assert!(!exposed(BORROWED, "", test)?, "{test}");
    }
    for test in [
        "let x = Opts::default().named(\" a \");\n    assert_eq!(x.name, x.clone().name);",
        "let x = Opts::default();\n    assert_eq!(x.name, \"\");\n    let _y = x.named(\" a \");",
        "let x = Opts::default().named(\" a \");\n    let y = Opts::default();\n    assert_eq!(y.name, \"\");\n    assert_eq!(x.size, 0);",
    ] {
        assert!(!exposed(BY_VALUE, "", test)?, "{test}");
    }
    Ok(())
}

#[test]
fn an_assertion_that_may_read_what_the_setter_wrote_keeps_its_reading() -> Result<(), String> {
    for test in [
        "let mut x = Opts::default();\n    x.named(\" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    assert_eq!(x.name, \"\");\n    x.named(\" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    Opts::named(&mut x, \" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let y = x;\n    assert_eq!(y.name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let Opts { name, .. } = x;\n    assert_eq!(name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    x.size = 3;\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    for text in [\" a \", \"a \"] {\n        x.named(text);\n        assert_eq!(x.name, \"a\");\n    }",
        "let mut x = Opts::default();\n    let mut set = |text: &str| x.named(text);\n    set(\" a \");\n    assert_eq!(x.name, \"a\");",
    ] {
        assert!(exposed(BORROWED, "", test)?, "{test}");
    }
    for test in [
        "assert_eq!(Opts::default().named(\" a \").name, \"a\");",
        "let x = Opts::default().named(\" a \");\n    assert_eq!(x.name, \"a\");",
        "let x = Opts::default().named(\" a \");\n    assert_eq!(x.name, x.name.trim());",
    ] {
        assert!(exposed(BY_VALUE, "", test)?, "{test}");
    }
    // Another function of the crate that calls the setter counts as it does.
    let made = "    pub fn made(text: &str) -> Self {\n        let mut made = Self::default();\n        made.named(text);\n        made\n    }\n";
    let test =
        "let mut x = Opts::made(\" a \");\n    assert_eq!(x.name, \"a\");\n    x.named(\"b\");";
    assert!(exposed(BORROWED, made, test)?, "{test}");
    Ok(())
}

/// The value sits in another one, the call goes through a borrow, or the text
/// is written by `write!`.
#[test]
fn a_test_that_reaches_the_field_by_another_way_keeps_its_reading() -> Result<(), String> {
    for test in [
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let a = App { opts: x, n: 1 };\n    assert_eq!(a.opts.name, \"a\");",
        "let mut a = App::default();\n    a.opts.named(\" a \");\n    assert_eq!(a.opts.name, \"a\");",
        "let mut t = (Opts::default(), 1);\n    t.0.named(\" a \");\n    assert_eq!(t.0.name, \"a\");",
        "let mut v = vec![Opts::default()];\n    let o = v.last_mut().unwrap();\n    o.named(\" a \");\n    assert_eq!(v[0].name, \"a\");",
        "let mut v = vec![Opts::default()];\n    for o in &mut v {\n        o.named(\" a \");\n    }\n    assert_eq!(v[0].name, \"a\");",
        "let mut x = Some(Opts::default());\n    if let Some(o) = x.as_mut() {\n        o.named(\" a \");\n    }\n    assert_eq!(x.unwrap().name, \"a\");",
        "let mut x = Some(Opts::default());\n    if let Some(o) = &mut x {\n        o.named(\" a \");\n    }\n    assert_eq!(x.unwrap().name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\"b\");\n    <Opts>::named(&mut x, \" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\"b\");\n    let set: fn(&mut Opts, &str) = Opts::named;\n    set(&mut x, \" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    let mut e = Editor(&mut x);\n    e.rename(\" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    Editor(&mut x).rename(\" a \");\n    assert_eq!(x.name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let mut name = Vec::new();\n    x.save(&mut name);\n    assert_eq!(name[0], \"a\");",
        "let mut x = Opts::default();\n    let (sender, receiver) = std::sync::mpsc::channel();\n    x.named(\" a \");\n    sender.send(x).unwrap();\n    let got = receiver.recv().unwrap();\n    assert_eq!(got.name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    x.publish();\n    let name = app::last();\n    assert_eq!(name, \"a\");",
        "let mut v = vec![Opts::default()];\n    let mut each = v.iter_mut();\n    let o = each.next().unwrap();\n    o.named(\" a \");\n    assert_eq!(v[0].name, \"a\");",
        "let mut x = Opts::default();\n    x.named(\" a \");\n    let w = Wrap { size: x };\n    assert_eq!(w.size.name, \"a\");",
        "use std::fmt::Write;\n    let mut x = Opts::default();\n    x.named(\" a \");\n    let mut name = String::new();\n    write!(name, \"{}\", x.name).unwrap();\n    assert_eq!(name, \"a\");",
    ] {
        // A plain call beside it relates the test to the setter.
        let test = format!("let mut q = Opts::default();\n    q.named(\"b\");\n    {test}");
        assert!(exposed(BORROWED, "", &test)?, "{test}");
    }
    Ok(())
}
