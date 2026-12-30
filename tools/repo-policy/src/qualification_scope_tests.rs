use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

type TestResult = Result<(), String>;
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A path no whitespace split may treat as two: a control character where the
/// file system has one, and a non-ASCII space on Windows, which refuses a tab
/// in a file name (`os error 123`) (#17055).
#[cfg(not(windows))]
const AWKWARD: &str = "docs/specs/new\tname.md";
#[cfg(windows)]
const AWKWARD: &str = "docs/specs/new\u{a0}name.md";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-docs-cohort-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        let fixture = Self { root };
        fixture.git(&["init", "-q", "--initial-branch=main"])?;
        fixture.git(&["config", "user.name", "Docs scope fixture"])?;
        fixture.git(&["config", "user.email", "scope@example.invalid"])?;
        fixture.write(".gitignore", "/target/\n")?;
        fixture.write("source.rs", "fn original() {}\n")?;
        fixture.commit("accepted baseline")?;
        Ok(fixture)
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let output = std::process::Command::new("git")
            .current_dir(&self.root)
            .args([
                "-c",
                "core.hooksPath=.git/disabled-fixture-hooks",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "fixture Git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout)
            .map(|text| text.trim().to_owned())
            .map_err(|error| error.to_string())
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        let path = self.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    }

    fn commit(&self, message: &str) -> Result<String, String> {
        self.git(&["add", "."])?;
        self.git(&["commit", "--allow-empty", "-qm", message])?;
        self.head()
    }

    fn head(&self) -> Result<String, String> {
        self.git(&["rev-parse", "HEAD"])
    }

    fn save(&self, scope: &Scope) -> Result<PathBuf, String> {
        let path = self.root.join("target/docs-scope.nul");
        std::fs::create_dir_all(self.root.join("target")).map_err(|error| error.to_string())?;
        std::fs::write(&path, scope.bytes()).map_err(|error| error.to_string())?;
        Ok(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn provisional_prefix_keeps_rust_and_doc_obligations() -> TestResult {
    let fixture = Fixture::new()?;
    let accepted = fixture.head()?;
    fixture.write("source.rs", "fn prefix_change() {}\n")?;
    fixture.write("docs/specs/prefix.md", "Prefix specification\n")?;
    let base = fixture.commit("provisional prefix")?;
    fixture.write("changelog.d/tip.md", "Documentation tip\n")?;
    let head = fixture.commit("docs tip")?;
    let scope = capture(&fixture.root, &accepted, &base, &head)?;
    assert_eq!(scope.accepted_base, accepted);
    assert_eq!(scope.entries.len(), 2);
    assert_eq!(
        scope.paths(),
        ["changelog.d/tip.md", "docs/specs/prefix.md", "source.rs"]
    );
    // This is the incumbent's known false credit: event P..G omits the
    // still-provisional Rust and capability-doc obligations.
    assert_eq!(
        fixture.git(&["diff", "--name-only", &base, &head])?,
        "changelog.d/tip.md"
    );
    let path = fixture.save(&scope)?;
    assert_eq!(load(&fixture.root, &path, &accepted, &base, &head)?, scope);
    Ok(())
}

#[test]
fn accepted_prefix_is_excluded_without_rebinding_origin_main() -> TestResult {
    let fixture = Fixture::new()?;
    let old = fixture.head()?;
    fixture.git(&["update-ref", "refs/remotes/origin/main", &old])?;
    fixture.write("source.rs", "fn accepted_change() {}\n")?;
    let base = fixture.commit("accepted product change")?;
    fixture.write("changelog.d/tip.md", "Documentation tip\n")?;
    let head = fixture.commit("docs tip")?;
    let scope = capture(&fixture.root, &base, &base, &head)?;
    assert_eq!(scope.accepted_base, base);
    assert_eq!(scope.entries.len(), 1);
    assert_eq!(scope.paths(), ["changelog.d/tip.md"]);
    assert_eq!(fixture.git(&["rev-parse", "origin/main"])?, old);
    assert_eq!(fixture.head()?, head);
    Ok(())
}

#[test]
fn each_entry_survives_edit_revert_rename_and_delete() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.write("docs/specs/old name.md", "Old contract\n")?;
    let accepted = fixture.commit("accepted specification")?;
    fixture.write("source.rs", "fn temporary_change() {}\n")?;
    fixture.write(AWKWARD, "Temporary contract\n")?;
    std::fs::remove_file(fixture.root.join("docs/specs/old name.md"))
        .map_err(|error| error.to_string())?;
    let first = fixture.commit("first provisional entry")?;
    fixture.write("source.rs", "fn original() {}\n")?;
    fixture.write("docs/specs/old name.md", "Old contract\n")?;
    std::fs::remove_file(fixture.root.join(AWKWARD)).map_err(|error| error.to_string())?;
    let base = fixture.commit("second entry reverts the prefix")?;
    fixture.write("tip.md", "Tip\n")?;
    let head = fixture.commit("docs tip")?;
    let scope = capture(&fixture.root, &accepted, &base, &head)?;
    assert_eq!(scope.entries.len(), 3);
    assert_eq!(scope.entries[0].head, first);
    assert_eq!(scope.entries[1].base, first);
    assert_eq!(
        fixture.git(&["diff", "--name-only", &accepted, &head])?,
        "tip.md"
    );
    assert_eq!(
        scope.paths(),
        [AWKWARD, "docs/specs/old name.md", "source.rs", "tip.md"]
    );
    assert!(
        scope.entries[0]
            .changes
            .iter()
            .any(|change| { change.status == "D" && change.path == "docs/specs/old name.md" })
    );
    assert!(
        scope.entries[1]
            .changes
            .iter()
            .any(|change| { change.status == "D" && change.path == AWKWARD })
    );
    Ok(())
}

#[test]
fn real_rust_tip_remains_selected_and_empty_tip_is_explicit() -> TestResult {
    let fixture = Fixture::new()?;
    let accepted = fixture.head()?;
    fixture.write("source.rs", "fn tip_change() {}\n")?;
    let head = fixture.commit("real Rust tip")?;
    let scope = capture(&fixture.root, &accepted, &accepted, &head)?;
    assert_eq!(scope.paths(), ["source.rs"]);
    let empty = fixture.commit("empty next entry")?;
    let scope = capture(&fixture.root, &head, &head, &empty)?;
    assert!(scope.paths().is_empty());
    assert_eq!(scope.entries.len(), 1);
    assert_eq!(scope.entries[0].head, empty);
    Ok(())
}

#[test]
fn changed_identity_inventory_or_checkout_refuses() -> TestResult {
    let fixture = Fixture::new()?;
    let accepted = fixture.head()?;
    fixture.write("source.rs", "fn prefix() {}\n")?;
    let base = fixture.commit("prefix")?;
    fixture.write("tip.md", "Tip\n")?;
    let head = fixture.commit("tip")?;
    let scope = capture(&fixture.root, &accepted, &base, &head)?;
    let path = fixture.save(&scope)?;
    for (protected, event_base, event_head) in [
        ("main", base.as_str(), head.as_str()),
        (accepted.as_str(), accepted.as_str(), head.as_str()),
        (accepted.as_str(), base.as_str(), base.as_str()),
        (base.as_str(), base.as_str(), head.as_str()),
    ] {
        if load(&fixture.root, &path, protected, event_base, event_head).is_ok() {
            return Err(format!(
                "changed scope identities were accepted: {protected}/{event_base}/{event_head}"
            ));
        }
    }
    let unrelated = fixture.git(&["commit-tree", "HEAD^{tree}", "-m", "unrelated root"])?;
    if capture(&fixture.root, &unrelated, &base, &head).is_ok() {
        return Err("unrelated protected history was accepted".into());
    }
    std::fs::write(&path, b"incomplete\0").map_err(|error| error.to_string())?;
    if load(&fixture.root, &path, &accepted, &base, &head).is_ok() {
        return Err("incomplete scope inventory was accepted".into());
    }
    fixture.save(&scope)?;
    fixture.write("source.rs", "fn uncommitted() {}\n")?;
    if load(&fixture.root, &path, &accepted, &base, &head).is_ok() {
        return Err("dirty tracked source was accepted".into());
    }
    fixture.git(&["restore", "source.rs"])?;
    fixture.write("untracked.rs", "fn untracked() {}\n")?;
    if load(&fixture.root, &path, &accepted, &base, &head).is_ok() {
        return Err("untracked source was accepted".into());
    }
    Ok(())
}

#[test]
fn protected_main_advancement_keeps_the_event_tip() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.head()?;
    fixture.write("tip.md", "Tip\n")?;
    let head = fixture.commit("tip")?;
    fixture.write("later.md", "Later accepted work\n")?;
    let protected = fixture.commit("protected main advanced")?;
    fixture.git(&["checkout", "--detach", &head])?;
    let scope = capture(&fixture.root, &protected, &base, &head)?;
    assert_eq!(scope.accepted_base, base);
    assert_eq!(scope.protected_main, protected);
    assert_eq!(scope.paths(), ["tip.md"]);
    Ok(())
}
