//! #20535: a whole-tree check reads every line as inserted, so a guard such
//! as `if subtotal >= DISCOUNT_THRESHOLD` takes the inserted-guard reading
//! (#12414). A test input that enters the guard then names no missing input.
//! With the bound spelled as a literal the boundary still read weak; with the
//! bound a same-file constant it read `infection_unknown` and said ripr could
//! not see the constant, whose value it had just used to decide the entry.
//! `baseline create` then recorded nothing for a gap the diff route reports.
//!
//! Every test drives the real `ripr` binary in a temporary Git repository.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

const CONSTANT: &str = "pub const DISCOUNT_THRESHOLD: u32 = 10_000;\n\n";

/// The starter owner, guarded by `bound` (a literal or a constant name).
fn owner(bound: &str) -> String {
    format!(
        "pub fn discounted_total(subtotal: u32) -> u32 {{
    if subtotal >= {bound} {{
        subtotal - 500
    }} else {{
        subtotal
    }}
}}
"
    )
}

/// One exact assertion per input, in order.
fn tests_with(inputs: &[(&str, &str)]) -> String {
    let mut text = String::from("use fx::*;\n");
    for (index, (call, expected)) in inputs.iter().enumerate() {
        text.push_str(&format!(
            "\n#[test]\nfn case_{index}() {{\n    assert_eq!({call}, {expected});\n}}\n"
        ));
    }
    text
}

const EACH_SIDE: &[(&str, &str)] = &[
    ("discounted_total(9_999)", "9_999"),
    ("discounted_total(10_001)", "9_501"),
];

struct Repo {
    base: PathBuf,
    root: PathBuf,
}

impl Repo {
    /// A repository with one commit holding `lib` and `tests`.
    fn new(lib: &str, tests: &str) -> Result<Self, String> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ripr-whole-tree-constant-boundary-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("fx");
        fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        fs::write(root.join(".gitignore"), "/target/\n").map_err(|e| e.to_string())?;
        fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        fs::write(root.join("tests/pricing.rs"), tests).map_err(|e| e.to_string())?;
        let repo = Self { base, root };
        repo.git(&["init", "-q", "-b", "main"])?;
        repo.commit("base")?;
        Ok(repo)
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .output()
            .map_err(|e| format!("run git {args:?}: {e}"))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn commit(&self, message: &str) -> Result<(), String> {
        self.git(&["add", "-A"])?;
        self.git(&[
            "-c",
            "user.name=ripr-test",
            "-c",
            "user.email=ripr-test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ])
        .map(|_| ())
    }

    fn ripr(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .current_dir(&self.root)
            .env("RIPR_CACHE_DIR", self.base.join("cache"))
            .output()
            .map_err(|e| format!("run ripr {args:?}: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr {args:?} failed: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    }

    /// The whole-tree check of `HEAD`, written to `name` and parsed.
    fn whole_tree(&self, name: &str) -> Result<Value, String> {
        let tree = self.git(&["rev-parse", "HEAD^{tree}"])?;
        let text = self.ripr(&["check", "--candidate-tree", &tree, "--format", "json"])?;
        fs::write(self.base.join(name), &text).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// `Entries: N` from `baseline create --from-check <name>`.
    fn baseline_entries(&self, name: &str) -> Result<String, String> {
        let check = self.base.join(name);
        let out = self.base.join(format!("baseline-{name}"));
        let text = self.ripr(&[
            "baseline",
            "create",
            "--from-check",
            &check.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
        ])?;
        text.lines()
            .find(|line| line.starts_with("Entries:"))
            .map(str::to_string)
            .ok_or_else(|| format!("no Entries line in:\n{text}"))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// (classification, infection state, infection summary) of the one predicate
/// finding in `report`.
fn predicate(report: &Value) -> Result<(String, String, String), String> {
    let findings = report["findings"]
        .as_array()
        .ok_or("report has no findings array")?;
    let mut predicates = findings
        .iter()
        .filter(|finding| finding["probe"]["family"] == "predicate");
    let finding = predicates.next().ok_or("no predicate finding")?;
    if predicates.next().is_some() {
        return Err("more than one predicate finding".to_string());
    }
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    Ok((
        text(&finding["classification"]),
        text(&finding["ripr"]["infect"]["state"]),
        text(&finding["ripr"]["infect"]["summary"]),
    ))
}

#[test]
fn a_same_file_constant_boundary_reads_weak_and_is_baselined() -> Result<(), String> {
    let lib = format!("{CONSTANT}{}", owner("DISCOUNT_THRESHOLD"));
    let repo = Repo::new(&lib, &tests_with(EACH_SIDE))?;
    let (class, state, summary) = predicate(&repo.whole_tree("whole.json")?)?;
    assert_eq!(class, "weakly_exposed", "{summary}");
    assert_eq!(state, "weak", "{summary}");
    assert_eq!(
        summary,
        "Related tests pass `subtotal` the values [9_999, 10_001], and none is the changed boundary DISCOUNT_THRESHOLD [10000]"
    );
    assert_eq!(repo.baseline_entries("whole.json")?, "Entries: 1");
    Ok(())
}

#[test]
fn the_constant_reads_as_the_same_guard_with_the_literal_spelled() -> Result<(), String> {
    let literal = Repo::new(&owner("10_000"), &tests_with(EACH_SIDE))?;
    let (class, state, _) = predicate(&literal.whole_tree("whole.json")?)?;
    assert_eq!((class.as_str(), state.as_str()), ("weakly_exposed", "weak"));
    assert_eq!(literal.baseline_entries("whole.json")?, "Entries: 1");
    Ok(())
}

#[test]
fn an_input_on_the_constant_value_keeps_the_exposed_reading() -> Result<(), String> {
    let lib = format!("{CONSTANT}{}", owner("DISCOUNT_THRESHOLD"));
    let mut inputs = EACH_SIDE.to_vec();
    inputs.push(("discounted_total(10_000)", "9_500"));
    let repo = Repo::new(&lib, &tests_with(&inputs))?;
    let (class, state, summary) = predicate(&repo.whole_tree("whole.json")?)?;
    assert_eq!(class, "exposed", "{summary}");
    assert_eq!(state, "yes", "{summary}");
    assert_eq!(repo.baseline_entries("whole.json")?, "Entries: 0");
    Ok(())
}

/// The value ripr cannot read keeps the unknown reading: a constant declared
/// in another file, and one declared twice.
#[test]
fn a_constant_ripr_cannot_value_stays_unknown() -> Result<(), String> {
    let elsewhere = format!(
        "mod limits;\nuse limits::DISCOUNT_THRESHOLD;\n\n{}",
        owner("DISCOUNT_THRESHOLD")
    );
    let shadowed = format!(
        "{CONSTANT}{}\npub mod other {{\n    pub const DISCOUNT_THRESHOLD: u32 = 5;\n}}\n",
        owner("DISCOUNT_THRESHOLD")
    );
    for (name, lib, extra) in [
        ("elsewhere", elsewhere, Some(CONSTANT.trim_end())),
        ("shadowed", shadowed, None),
    ] {
        let repo = Repo::new(&lib, &tests_with(EACH_SIDE))?;
        if let Some(extra) = extra {
            fs::write(repo.root.join("src/limits.rs"), format!("{extra}\n"))
                .map_err(|e| e.to_string())?;
            repo.commit("limits")?;
        }
        let (class, state, summary) = predicate(&repo.whole_tree("whole.json")?)?;
        assert_eq!(class, "infection_unknown", "{name}: {summary}");
        assert_eq!(state, "unknown", "{name}: {summary}");
    }
    Ok(())
}

/// Only the guarded parameter's inputs are read: the constant's value passed
/// as another parameter is not an input on the boundary, and an input on the
/// boundary is not hidden by other arguments.
#[test]
fn only_the_guarded_parameter_is_compared_with_the_constant() -> Result<(), String> {
    let lib = format!(
        "{CONSTANT}pub fn discounted_total(subtotal: u32, shipping: u32) -> u32 {{
    if subtotal >= DISCOUNT_THRESHOLD {{
        subtotal - 500 + shipping
    }} else {{
        subtotal + shipping
    }}
}}
"
    );
    let off = tests_with(&[
        ("discounted_total(9_999, 0)", "9_999"),
        ("discounted_total(20_000, 10_000)", "29_500"),
    ]);
    let repo = Repo::new(&lib, &off)?;
    let (class, _, summary) = predicate(&repo.whole_tree("whole.json")?)?;
    assert_eq!(class, "weakly_exposed", "{summary}");
    assert_eq!(
        summary,
        "Related tests pass `subtotal` the values [9_999, 20_000], and none is the changed boundary DISCOUNT_THRESHOLD [10000]"
    );

    let on = tests_with(&[
        ("discounted_total(9_999, 0)", "9_999"),
        ("discounted_total(10_000, 7)", "9_507"),
    ]);
    let repo = Repo::new(&lib, &on)?;
    let (class, state, summary) = predicate(&repo.whole_tree("whole.json")?)?;
    assert_ne!(class, "weakly_exposed", "{summary}");
    assert_ne!(state, "weak", "{summary}");
    Ok(())
}

/// A related test that may put the boundary value into the owner in a form
/// ripr does not read as a direct literal argument is not evidence that no
/// input sits on the boundary: the finding must not read as an actionable
/// weak gap.
#[test]
fn a_boundary_input_ripr_does_not_read_is_never_a_weak_gap() -> Result<(), String> {
    let lib = format!("{CONSTANT}{}", owner("DISCOUNT_THRESHOLD"));
    let each_side = tests_with(EACH_SIDE);
    let extras = [
        (
            "local macro",
            "\nmacro_rules! check {\n    ($i:expr) => {\n        assert!(discounted_total($i) <= $i)\n    };\n}\n\n#[test]\nfn zz_at() {\n    check!(10_000);\n}\n",
        ),
        (
            "test constant",
            "\nconst AT: u32 = 10_000;\n\n#[test]\nfn zz_at() {\n    assert_eq!(discounted_total(AT), 9_500);\n}\n",
        ),
        (
            "helper",
            "\nfn check(input: u32, expected: u32) {\n    assert_eq!(discounted_total(input), expected);\n}\n\n#[test]\nfn zz_at() {\n    check(10_000, 9_500);\n}\n",
        ),
        (
            "computed argument",
            "\n#[test]\nfn zz_at() {\n    assert_eq!(discounted_total(9_999 + 1), 9_500);\n}\n",
        ),
        (
            "hex spelling",
            "\n#[test]\nfn zz_at() {\n    assert_eq!(discounted_total(0x2710), 9_500);\n}\n",
        ),
        (
            "let-bound value",
            "\n#[test]\nfn zz_at() {\n    let at = 10_000;\n    assert_eq!(discounted_total(at), 9_500);\n}\n",
        ),
        (
            "direct call beside a helper",
            "\nfn check(input: u32) {\n    assert!(discounted_total(input) <= input);\n}\n\n#[test]\nfn zz_at() {\n    assert_eq!(discounted_total(1), 1);\n    check(10_000);\n}\n",
        ),
        (
            "direct call beside a wrapper macro",
            "\nmacro_rules! total {\n    ($i:expr) => {\n        discounted_total($i)\n    };\n}\n\n#[test]\nfn zz_at() {\n    assert_eq!(discounted_total(1), 1);\n    assert_eq!(total!(10_000), 9_500);\n}\n",
        ),
        (
            "helper named like its test",
            "\nmod helpers {\n    pub fn zz_at(input: u32) -> u32 {\n        fx::discounted_total(input)\n    }\n}\n\n#[test]\nfn zz_at() {\n    assert_eq!(discounted_total(1), 1);\n    assert_eq!(helpers::zz_at(10_000), 9_500);\n}\n",
        ),
    ];
    for (name, extra) in extras {
        let repo = Repo::new(&lib, &format!("{each_side}{extra}"))?;
        let (class, state, summary) = predicate(&repo.whole_tree("whole.json")?)?;
        assert_ne!(class, "weakly_exposed", "{name}: {summary}");
        assert_ne!(state, "weak", "{name}: {summary}");
    }
    Ok(())
}

/// The diff route already named the boundary; it keeps doing so, and the
/// whole-tree gap carries the same identity, so the baseline matches it.
#[test]
fn the_diff_route_and_the_whole_tree_route_name_the_same_gap() -> Result<(), String> {
    let lib = format!("{CONSTANT}{}", owner("DISCOUNT_THRESHOLD"));
    let repo = Repo::new(&lib, &tests_with(EACH_SIDE))?;
    let whole = repo.whole_tree("whole.json")?;
    let (whole_class, _, summary) = predicate(&whole)?;
    assert_eq!(whole_class, "weakly_exposed", "{summary}");
    repo.git(&["checkout", "-q", "-b", "change"])?;
    fs::write(
        repo.root.join("src/lib.rs"),
        lib.replace("subtotal >= DISCOUNT", "subtotal > DISCOUNT"),
    )
    .map_err(|e| e.to_string())?;
    repo.commit("change")?;
    let diff: Value = serde_json::from_str(&repo.ripr(&[
        "check",
        "--base",
        "main",
        "--committed",
        "--format",
        "json",
    ])?)
    .map_err(|e| e.to_string())?;
    let (class, state, _) = predicate(&diff)?;
    assert_eq!((class.as_str(), state.as_str()), ("weakly_exposed", "weak"));
    let gap = |report: &Value| -> Option<String> {
        report["findings"]
            .as_array()?
            .iter()
            .find(|finding| finding["probe"]["family"] == "predicate")?["canonical_gap_id"]
            .as_str()
            .map(str::to_string)
    };
    assert!(gap(&whole).is_some());
    assert_eq!(gap(&whole), gap(&diff));
    Ok(())
}
