//! Public-path metamorphic controls for the content-addressed finding contract.
#![cfg(feature = "lang-rust")]
use ripr::{CheckInput, CheckOutput, Mode, OutputFormat};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

type Rows = BTreeMap<(String, String, String), String>;

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
        let root = parent.join(format!(
            "ripr-finding-identity-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        let fixture = Self { root };
        fixture.write("Cargo.toml", "[package]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\nedition=\"2024\"\n[workspace]\n")?;
        for (path, source) in files {
            fixture.write(path, source)?;
        }
        Ok(fixture)
    }
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| format!("write {}: {e}", path.display()))
    }
    fn check(&self, changes: &[(&str, &str, &str)]) -> Result<CheckOutput, String> {
        self.check_with_config(changes, &ripr::config::RiprConfig::default())
    }
    fn check_with_config(
        &self,
        changes: &[(&str, &str, &str)],
        config: &ripr::config::RiprConfig,
    ) -> Result<CheckOutput, String> {
        let mut diff = String::new();
        for (path, before, after) in changes {
            diff.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
                before.lines().count(),
                after.lines().count()
            ));
            let old: Vec<_> = before.lines().collect();
            let new: Vec<_> = after.lines().collect();
            let mut common = vec![vec![0; new.len() + 1]; old.len() + 1];
            for i in (0..old.len()).rev() {
                for j in (0..new.len()).rev() {
                    common[i][j] = if old[i] == new[j] {
                        1 + common[i + 1][j + 1]
                    } else {
                        common[i + 1][j].max(common[i][j + 1])
                    };
                }
            }
            let (mut i, mut j) = (0, 0);
            while i < old.len() || j < new.len() {
                if i < old.len() && j < new.len() && old[i] == new[j] {
                    diff.push_str(&format!(" {}\n", old[i]));
                    i += 1;
                    j += 1;
                } else if i < old.len() && (j == new.len() || common[i + 1][j] >= common[i][j + 1])
                {
                    diff.push_str(&format!("-{}\n", old[i]));
                    i += 1;
                } else {
                    diff.push_str(&format!("+{}\n", new[j]));
                    j += 1;
                }
            }
        }
        self.write("change.diff", &diff)?;
        ripr::app::check_workspace_with_config(
            CheckInput {
                root: self.root.clone(),
                diff_file: Some(self.root.join("change.diff")),
                mode: Mode::Draft,
                format: OutputFormat::Json,
                suppression_policy: self
                    .root
                    .join("suppressions.toml")
                    .is_file()
                    .then(|| self.root.join("suppressions.toml")),
                ..CheckInput::default()
            },
            config,
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn rows(output: CheckOutput) -> Rows {
    assert!(
        !output.findings.is_empty(),
        "fixture must exercise real findings"
    );
    let mut ids = BTreeSet::new();
    let mut rows = BTreeMap::new();
    for finding in output.findings {
        assert_eq!(finding.id, finding.probe.id.0);
        assert!(
            ids.insert(finding.id.clone()),
            "distinct findings share {}",
            finding.id
        );
        if !finding.source_currentness.permits_candidate_action() {
            continue;
        }
        let key = (
            finding.probe.family.as_str().to_string(),
            finding.probe.owner.map(|o| o.0).unwrap_or_default(),
            finding.probe.expression,
        );
        assert!(
            rows.insert(key, finding.id).is_none(),
            "fixture must not collapse distinct subjects"
        );
    }
    assert!(
        !rows.is_empty(),
        "fixture must contain candidate-current subjects"
    );
    rows
}
const ALPHA: &str = "pub fn alpha(x: i32) -> bool {\n    x >= 10\n}\n";
const ALPHA_BEFORE: &str = "pub fn alpha(x: i32) -> bool {\n    x > 10\n}\n";
const BETA: &str = "pub fn beta(x: i32) -> bool {\n    x <= 20\n}\n";
const BETA_BEFORE: &str = "pub fn beta(x: i32) -> bool {\n    x < 20\n}\n";

#[test]
fn finding_ids_ignore_diff_order_checkout_root_and_unrelated_files() -> Result<(), String> {
    let alpha = format!("mod other;\n{ALPHA}");
    let alpha_before = format!("mod other;\n{ALPHA_BEFORE}");
    let fixture = Fixture::new(&[("src/lib.rs", &alpha), ("src/other.rs", BETA)])?;
    let changes = [
        ("src/lib.rs", alpha_before.as_str(), alpha.as_str()),
        ("src/other.rs", BETA_BEFORE, BETA),
    ];
    let baseline = rows(fixture.check(&changes)?);
    assert!(
        baseline
            .keys()
            .any(|(_, owner, expression)| owner.ends_with("::alpha") && expression == "x >= 10")
    );
    assert!(
        baseline
            .keys()
            .any(|(_, owner, expression)| owner.ends_with("::beta") && expression == "x <= 20")
    );
    assert_eq!(baseline, rows(fixture.check(&[changes[1], changes[0]])?));
    fixture.write("src/a_unrelated.rs", "pub fn unrelated() -> usize { 42 }\n")?;
    fixture.write("src/lib.rs", &format!("{alpha}\nmod a_unrelated;\n"))?;
    assert_eq!(baseline, rows(fixture.check(&changes)?));
    let relocated = Fixture::new(&[("src/other.rs", BETA), ("src/lib.rs", &alpha)])?;
    assert_eq!(baseline, rows(relocated.check(&changes)?));
    Ok(())
}

#[test]
fn finding_ids_ignore_line_movement_and_owner_declaration_order() -> Result<(), String> {
    let original = format!("{ALPHA}{BETA}");
    let before = format!("{ALPHA_BEFORE}{BETA_BEFORE}");
    let fixture = Fixture::new(&[("src/lib.rs", &original)])?;
    let baseline = rows(fixture.check(&[("src/lib.rs", &before, &original)])?);
    let reordered = format!("\n\n{BETA}{ALPHA}");
    let reordered_before = format!("\n\n{BETA_BEFORE}{ALPHA_BEFORE}");
    fixture.write("src/lib.rs", &reordered)?;
    assert_eq!(
        baseline,
        rows(fixture.check(&[("src/lib.rs", &reordered_before, &reordered)])?)
    );
    Ok(())
}

#[test]
fn finding_ids_change_with_path_owner_and_expression() -> Result<(), String> {
    let fixture = Fixture::new(&[("src/lib.rs", ALPHA)])?;
    let baseline = rows(fixture.check(&[("src/lib.rs", ALPHA_BEFORE, ALPHA)])?);
    let original = baseline.values().collect::<BTreeSet<_>>();
    for (path, before, after) in [
        (
            "src/lib.rs",
            ALPHA_BEFORE.replace("alpha", "gamma"),
            ALPHA.replace("alpha", "gamma"),
        ),
        (
            "src/lib.rs",
            ALPHA_BEFORE.replace("10", "11"),
            ALPHA.replace("10", "11"),
        ),
        ("src/other.rs", ALPHA_BEFORE.to_string(), ALPHA.to_string()),
    ] {
        let changed = Fixture::new(&[(path, &after)])?;
        if path != "src/lib.rs" {
            changed.write("src/lib.rs", "mod other;\n")?;
        }
        let altered = rows(changed.check(&[(path, &before, &after)])?);
        assert!(
            altered.values().all(|id| !original.contains(id)),
            "material identity change must invalidate candidate finding IDs: {path}; baseline={baseline:?}; altered={altered:?}"
        );
    }
    Ok(())
}

fn literal_id(expression: &str) -> Result<String, String> {
    literal_id_with_type(expression, "&'static str", "\"previous\"")
}
fn literal_id_with_type(expression: &str, ty: &str, previous: &str) -> Result<String, String> {
    let source = format!("pub fn label() -> {ty} {{\n    {expression}\n}}\n");
    let before = format!("pub fn label() -> {ty} {{\n    {previous}\n}}\n");
    let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
    let output = fixture.check(&[("src/lib.rs", &before, &source)])?;
    let selected = output
        .findings
        .iter()
        .filter(|f| {
            f.probe.expression == expression && f.probe.after.as_deref() == Some(expression)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        selected.len(),
        1,
        "expected exactly the changed literal, got {output:?}"
    );
    Ok(selected[0].id.clone())
}
#[test]
fn finding_ids_preserve_semantic_string_whitespace() -> Result<(), String> {
    assert_eq!(
        literal_id("\"a b\"")?,
        "probe:src_lib.rs:return_value:6222ee80"
    );
    assert_eq!(
        literal_id("\"a  b\"")?,
        "probe:src_lib.rs:return_value:1c4ff0e4"
    );
    assert_ne!(
        literal_id("\"a b\"")?,
        literal_id("\"a  b\"")?,
        "different returned values must never share a suppression ID"
    );
    assert_ne!(literal_id("r#\"a b\"#")?, literal_id("r#\"a  b\"#")?);
    Ok(())
}

#[test]
fn byte_c_and_character_literals_keep_their_whitespace() -> Result<(), String> {
    for (left, right, ty, previous) in [
        (r#"b"a b""#, r#"b"a  b""#, "&'static [u8]", r#"b"previous""#),
        (
            r##"br#"a b"#"##,
            r##"br#"a  b"#"##,
            "&'static [u8]",
            r#"b"previous""#,
        ),
        (
            r#"c"a b""#,
            r#"c"a  b""#,
            "&'static core::ffi::CStr",
            r#"c"previous""#,
        ),
        ("' '", "'\t'", "char", "'x'"),
    ] {
        assert_ne!(
            literal_id_with_type(left, ty, previous)?,
            literal_id_with_type(right, ty, previous)?,
            "literal data changed: {left:?} -> {right:?}"
        );
    }
    Ok(())
}

#[test]
fn formatting_whitespace_outside_literal_data_keeps_the_id() -> Result<(), String> {
    let mut ids = Vec::new();
    for expression in [r#"x == "a  b""#, r#"x  ==   "a  b""#] {
        let source = format!("pub fn equal(x: &str) -> bool {{\n    {expression}\n}}\n");
        let before = "pub fn equal(x: &str) -> bool {\n    x == \"previous\"\n}\n";
        let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
        let output = fixture.check(&[("src/lib.rs", before, &source)])?;
        let selected: Vec<_> = output
            .findings
            .iter()
            .filter(|f| f.probe.family.as_str() == "predicate" && f.probe.expression == expression)
            .collect();
        assert_eq!(selected.len(), 1, "missing exact predicate: {output:?}");
        ids.push(selected[0].id.clone());
    }
    assert_eq!(ids[0], ids[1]);
    Ok(())
}

fn line_comment_literal_cases() -> [(&'static str, &'static str); 6] {
    [
        ("x == // note\n        \"a b\"", "140cd247"),
        ("x == // note\n        \"a  b\"", "3b5f49f5"),
        ("x  == //  note\n          \"a  b\"", "3b5f49f5"),
        ("x == // \" fake\n        \"a b\"", "a2f249d8"),
        ("x == // \" fake\n        \"a  b\"", "8f080155"),
        ("x  == // \"  fake\n          \"a  b\"", "8f080155"),
    ]
}

fn comparison_source(expression: &str) -> String {
    format!("pub fn equal(x: &str) -> bool {{\n    {expression}\n}}\n")
}

fn current_predicate_id(output: &CheckOutput, expression: &str) -> String {
    let selected: Vec<_> = output
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family.as_str() == "predicate"
                && finding.probe.expression == expression
                && finding.source_currentness.permits_candidate_action()
        })
        .collect();
    assert_eq!(selected.len(), 1, "missing current predicate: {output:?}");
    selected[0].id.clone()
}

const COMMENTED_CONCAT: &str = "x == concat!(\"a\", // \"b\",\n        \"c\")";
const ACTIVE_CONCAT: &str = "x == concat!(\"a\", //\n        \"b\", \"c\")";

fn concat_policy(id: &str) -> String {
    format!(
        "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{id}\"\nreason = \"reviewed concat value\"\nowner = \"identity-test\"\n"
    )
}

fn raw_macro_comparison_source(expression: &str, ty: &str) -> String {
    format!(
        "macro_rules! keep {{ ($value:literal #) => {{ $value }}; }}\n\
         pub fn equal(x: {ty}) -> bool {{\n    {expression}\n}}\n"
    )
}

#[test]
fn raw_string_termination_keeps_material_values_distinct() -> Result<(), String> {
    for (prefix, ty, previous) in [
        ("r", "&str", "\"previous\""),
        ("br", "&[u8]", "b\"previous\""),
        ("cr", "&core::ffi::CStr", "c\"previous\""),
    ] {
        for count in [0, 1, 3] {
            let hashes = "#".repeat(count);
            let one = format!("x == keep!({prefix}{hashes}\"a b\"{hashes}#)");
            let two = format!("x == keep!({prefix}{hashes}\"a  b\"{hashes}#)");
            let formatted = format!("x  ==\tkeep!({prefix}{hashes}\"a  b\"{hashes}#)");
            let before = raw_macro_comparison_source(&format!("x == {previous}"), ty);
            let first = raw_macro_comparison_source(&one, ty);
            let fixture = Fixture::new(&[("src/lib.rs", &first)])?;
            let mut ids = Vec::new();
            for expression in [&one, &two, &formatted] {
                let source = raw_macro_comparison_source(expression, ty);
                fixture.write("src/lib.rs", &source)?;
                let output = fixture.check(&[("src/lib.rs", &before, &source)])?;
                let id = current_predicate_id(&output, expression);
                let repo = ripr::app::check_workspace_repo(CheckInput {
                    root: fixture.root.clone(),
                    mode: Mode::Draft,
                    format: OutputFormat::Json,
                    ..CheckInput::default()
                })?;
                assert_eq!(
                    current_predicate_id(&repo, expression),
                    format!("repo-{id}")
                );
                ids.push(id);
            }
            assert_ne!(ids[0], ids[1], "literal value changed: {one} -> {two}");
            assert_eq!(ids[1], ids[2], "only exterior formatting changed");
        }
    }
    Ok(())
}

#[test]
fn raw_string_termination_rejects_the_other_literal_selector() -> Result<(), String> {
    for (prefix, ty, previous) in [
        ("r", "&str", "\"previous\""),
        ("br", "&[u8]", "b\"previous\""),
        ("cr", "&core::ffi::CStr", "c\"previous\""),
    ] {
        for count in [0, 1, 3] {
            let hashes = "#".repeat(count);
            let one = format!("x == keep!({prefix}{hashes}\"a b\"{hashes}#)");
            let two = format!("x == keep!({prefix}{hashes}\"a  b\"{hashes}#)");
            let before = raw_macro_comparison_source(&format!("x == {previous}"), ty);
            let first = raw_macro_comparison_source(&one, ty);
            let fixture = Fixture::new(&[("src/lib.rs", &first)])?;
            let original = fixture.check(&[("src/lib.rs", &before, &first)])?;
            let old_id = current_predicate_id(&original, &one);
            fixture.write("suppressions.toml", &concat_policy(&old_id))?;
            let reviewed = fixture.check(&[("src/lib.rs", &before, &first)])?;
            let outcome = reviewed
                .suppression
                .ok_or("reviewed policy outcome missing")?;
            assert_eq!(outcome.suppressed.len(), 1);
            assert!(outcome.warnings.is_empty());

            let second = raw_macro_comparison_source(&two, ty);
            fixture.write("src/lib.rs", &second)?;
            let changed = fixture.check(&[("src/lib.rs", &before, &second)])?;
            let new_id = current_predicate_id(&changed, &two);
            let outcome = changed.suppression.ok_or("policy outcome missing")?;
            assert!(
                outcome.suppressed.is_empty(),
                "the reviewed one-space selector must not suppress {two}"
            );
            assert!(!outcome.warnings.is_empty());

            fixture.write("suppressions.toml", &concat_policy(&new_id))?;
            let current = fixture.check(&[("src/lib.rs", &before, &second)])?;
            let outcome = current
                .suppression
                .ok_or("current policy outcome missing")?;
            assert_eq!(outcome.suppressed.len(), 1);
            assert_eq!(outcome.suppressed[0].finding_id, new_id);
            assert!(outcome.warnings.is_empty());
        }
    }
    Ok(())
}

#[test]
fn line_comment_terminators_distinguish_active_macro_tokens() -> Result<(), String> {
    let before = comparison_source("x == \"previous\"");
    let mut ids = Vec::new();
    // Expected fingerprints independently hash the documented payload with
    // a single LF at the lexical comment boundary, without indentation.
    for (expression, fingerprint) in [(COMMENTED_CONCAT, "31fab427"), (ACTIVE_CONCAT, "bad61db1")] {
        let source = comparison_source(expression);
        let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
        let diff = fixture.check(&[("src/lib.rs", &before, &source)])?;
        let diff_id = current_predicate_id(&diff, expression);
        assert_eq!(diff_id, format!("probe:src_lib.rs:predicate:{fingerprint}"));
        let repo = ripr::app::check_workspace_repo(CheckInput {
            root: fixture.root.clone(),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        })?;
        assert_eq!(
            current_predicate_id(&repo, expression),
            format!("repo-probe:src_lib.rs:predicate:{fingerprint}")
        );
        ids.push(diff_id);
    }
    assert_ne!(
        ids[0], ids[1],
        "commented and active tokens have different values"
    );
    Ok(())
}

#[test]
fn line_comment_terminators_reject_ambiguous_old_suppressions() -> Result<(), String> {
    let before = comparison_source("x == \"previous\"");
    for expression in [COMMENTED_CONCAT, ACTIVE_CONCAT] {
        let source = comparison_source(expression);
        let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
        // The old normalized payload assigned this exact ID to both values.
        fixture.write(
            "suppressions.toml",
            &concat_policy("probe:src_lib.rs:predicate:48fcc202"),
        )?;
        let output = fixture.check(&[("src/lib.rs", &before, &source)])?;
        let suppression = output.suppression.ok_or("policy outcome missing")?;
        assert!(
            suppression.suppressed.is_empty(),
            "an ambiguous old ID must fail closed"
        );
        assert!(
            suppression
                .warnings
                .iter()
                .any(|warning| warning.contains("did not match"))
        );
    }
    Ok(())
}

#[test]
fn line_comment_terminators_keep_format_and_comment_only_edits_stable() -> Result<(), String> {
    let before = comparison_source("x == \"previous\"");
    let source = comparison_source(ACTIVE_CONCAT);
    let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
    let original = fixture.check(&[("src/lib.rs", &before, &source)])?;
    let id = current_predicate_id(&original, ACTIVE_CONCAT);
    fixture.write("suppressions.toml", &concat_policy(&id))?;
    for expression in [
        "x  ==\tconcat!(\"a\", //  \n          \"b\", \"c\")",
        "x  ==\tconcat!(\"a\", //  \r\n          \"b\", \"c\")",
    ] {
        let source = format!(
            "// unrelated comment-only edit\n{}",
            comparison_source(expression)
        );
        fixture.write("src/lib.rs", &source)?;
        let output = fixture.check(&[("src/lib.rs", &before, &source)])?;
        // The index reads a CRLF line ending as LF (#14230), so the probe
        // expression carries `\n` for both spellings and the id is shared.
        let read = expression.replace("\r\n", "\n");
        assert_eq!(current_predicate_id(&output, &read), id);
        let suppression = output.suppression.ok_or("policy outcome missing")?;
        assert_eq!(suppression.suppressed.len(), 1);
        assert!(suppression.warnings.is_empty());
    }
    Ok(())
}

#[test]
fn line_comment_diff_ids_preserve_literal_values() -> Result<(), String> {
    let before = comparison_source("x == \"previous\"");
    for (expression, fingerprint) in line_comment_literal_cases() {
        let source = comparison_source(expression);
        let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
        let output = fixture.check(&[("src/lib.rs", &before, &source)])?;
        assert_eq!(
            current_predicate_id(&output, expression),
            format!("probe:src_lib.rs:predicate:{fingerprint}"),
            "literal bytes after a line comment must survive diff identity normalization"
        );
    }
    Ok(())
}

#[test]
fn line_comment_repo_ids_preserve_literal_values() -> Result<(), String> {
    for (expression, fingerprint) in line_comment_literal_cases() {
        let source = comparison_source(expression);
        let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
        let output = ripr::app::check_workspace_repo(CheckInput {
            root: fixture.root.clone(),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        })?;
        assert_eq!(
            current_predicate_id(&output, expression),
            format!("repo-probe:src_lib.rs:predicate:{fingerprint}"),
            "literal bytes after a line comment must survive repo identity normalization"
        );
    }
    Ok(())
}

#[test]
fn line_comment_literal_change_rejects_stale_suppression() -> Result<(), String> {
    let before = comparison_source("x == \"previous\"");
    let source = comparison_source("x == // \" fake\n        \"a  b\"");
    let fixture = Fixture::new(&[("src/lib.rs", &source)])?;
    let policy = |fingerprint: &str| {
        format!(
            "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"probe:src_lib.rs:predicate:{fingerprint}\"\nreason = \"reviewed literal\"\nowner = \"identity-test\"\n"
        )
    };
    fixture.write("suppressions.toml", &policy("a2f249d8"))?;
    let stale = fixture.check(&[("src/lib.rs", &before, &source)])?;
    let suppression = stale.suppression.ok_or("explicit policy outcome missing")?;
    assert!(
        suppression.suppressed.is_empty(),
        "the one-space literal's ID must not suppress the two-space value"
    );
    fixture.write("suppressions.toml", &policy("8f080155"))?;
    let current = fixture.check(&[("src/lib.rs", &before, &source)])?;
    let suppression = current
        .suppression
        .ok_or("current policy outcome missing")?;
    assert_eq!(suppression.suppressed.len(), 1);
    assert_eq!(
        suppression.suppressed[0].finding_id,
        "probe:src_lib.rs:predicate:8f080155"
    );
    Ok(())
}

#[test]
fn stale_literal_suppression_refuses_and_names_the_legacy_replacement() -> Result<(), String> {
    let before = "pub fn label() -> &'static str {\n    \"previous\"\n}\n";
    let source = "pub fn label() -> &'static str {\n    \"a  b\"\n}\n";
    let fixture = Fixture::new(&[("src/lib.rs", source)])?;
    let policy = |id: &str| {
        format!(
            "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{id}\"\nreason = \"reviewed literal\"\nowner = \"identity-test\"\n"
        )
    };
    fixture.write(
        "suppressions.toml",
        &policy("probe:src_lib.rs:return_value:6222ee80"),
    )?;
    let stale = fixture.check(&[("src/lib.rs", before, source)])?;
    let suppression = stale.suppression.ok_or("explicit policy outcome missing")?;
    assert!(
        suppression.suppressed.is_empty(),
        "old literal ID must not suppress a different value"
    );
    assert!(
        suppression
            .warnings
            .iter()
            .any(|w| w.contains("0.10 id") && w.contains("probe:src_lib.rs:return_value:1c4ff0e4")),
        "legacy normalization must still reconstruct the actual old ID: {:?}",
        suppression.warnings
    );
    fixture.write(
        "suppressions.toml",
        &policy("probe:src_lib.rs:return_value:1c4ff0e4"),
    )?;
    let current = fixture.check(&[("src/lib.rs", before, source)])?;
    let suppression = current
        .suppression
        .ok_or("current policy outcome missing")?;
    assert_eq!(suppression.suppressed.len(), 1);
    assert_eq!(
        suppression.suppressed[0].finding_id,
        "probe:src_lib.rs:return_value:1c4ff0e4"
    );
    Ok(())
}

#[test]
fn duplicate_expression_occurrences_keep_distinct_ids() -> Result<(), String> {
    let source = "pub fn twice(x: i32) -> bool {\n    if x >= 10 { return true; }\n    if x >= 10 { return false; }\n    false\n}\n";
    let before = source.replace(">=", ">");
    let fixture = Fixture::new(&[("src/lib.rs", source)])?;
    let selected = |output: CheckOutput| {
        let mut matches: Vec<_> = output
            .findings
            .into_iter()
            .filter(|f| f.probe.family.as_str() == "predicate" && f.probe.expression == "x >= 10")
            .map(|f| (f.probe.location.line, f.id))
            .collect();
        matches.sort();
        assert_eq!(matches.len(), 2, "both duplicate occurrences must be found");
        assert_ne!(matches[0].1, matches[1].1);
        assert_eq!(matches[1].1, format!("{}.2", matches[0].1));
        matches
    };
    let baseline = selected(fixture.check(&[("src/lib.rs", &before, source)])?);
    fixture.write("src/unrelated.rs", "pub fn unrelated() {}\n")?;
    assert_eq!(
        baseline,
        selected(fixture.check(&[("src/lib.rs", &before, source)])?)
    );
    Ok(())
}

#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn foreign_formatting_does_not_inherit_rust_literal_boundaries() -> Result<(), String> {
    for (path, sources, previous, expected) in [
        (
            "src/subject.py",
            [
                "def label(x):\n    return 'x\"y' + x + 'z\"w'\n",
                "def label(x):\n    return 'x\"y' +  x + 'z\"w'\n",
            ],
            "def label(x):\n    return x\n",
            "probe:src_subject.py:python_preview:c53015c3",
        ),
        (
            "src/subject.ts",
            [
                "export function label(x: string): string {\n  return 'x\"y' + x + 'z\"w';\n}\n",
                "export function label(x: string): string {\n  return 'x\"y' +  x + 'z\"w';\n}\n",
            ],
            "export function label(x: string): string {\n  return x;\n}\n",
            "probe:src_subject.ts:typescript_preview:70e065a7",
        ),
        (
            "src/subject.ts",
            [
                "export function label(x: string, y: string): boolean {\n  if (/\"/.test(x) && x !== \"a\" && /\"/.test(y)) {\n    return true;\n  }\n  return false;\n}\n",
                "export function label(x: string, y: string): boolean {\n  if (/\"/.test(x) && x  !== \"a\" && /\"/.test(y)) {\n    return true;\n  }\n  return false;\n}\n",
            ],
            "export function label(x: string, y: string): boolean {\n  if (/\"/.test(x) && x !== \"b\" && /\"/.test(y)) {\n    return true;\n  }\n  return false;\n}\n",
            "probe:src_subject.ts:typescript_preview:516ba317",
        ),
    ] {
        for source in sources {
            let fixture = Fixture::new(&[(path, source)])?;
            fixture.write(
                "ripr.toml",
                "[languages]\nenabled = [\"rust\", \"python\", \"typescript\"]\n",
            )?;
            fixture.write(
                "pyproject.toml",
                "[project]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\n",
            )?;
            fixture.write(
                "package.json",
                "{\"name\":\"identity-fixture\",\"version\":\"0.0.0\"}",
            )?;
            let mut config = ripr::config::RiprConfig::default();
            config.languages.enabled = vec![
                ripr::domain::LanguageId::Rust,
                ripr::domain::LanguageId::Python,
                ripr::domain::LanguageId::TypeScript,
            ];
            let output = fixture.check_with_config(&[(path, previous, source)], &config)?;
            assert!(
                output.findings.iter().any(|f| f.id == expected),
                "formatting must retain the baseline ID for {path}: {output:?}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_literal_whitespace_changes_id_and_invalidates_suppression() -> Result<(), String> {
    let fixture = Fixture::new(&[])?;
    fixture.write(
        "pyproject.toml",
        "[project]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\n",
    )?;
    let mut config = ripr::config::RiprConfig::default();
    config.languages.enabled = vec![
        ripr::domain::LanguageId::Rust,
        ripr::domain::LanguageId::Python,
    ];
    let before = "def label(x):\n    return x\n";
    let original = "def label(x):\n    return 'a b' + x\n";
    let formatted = "def label(x):\n    return 'a b'  +   x\n";
    let changed = "def label(x):\n    return 'a  b' + x\n";
    let check = |source: &str| -> Result<CheckOutput, String> {
        fixture.write("src/subject.py", source)?;
        fixture.check_with_config(&[("src/subject.py", before, source)], &config)
    };
    let selected_id = |output: CheckOutput| -> String {
        assert_eq!(output.findings.len(), 1, "fixture must select one finding");
        output.findings[0].id.clone()
    };
    let id = selected_id(check(original)?);
    assert!(id.contains(":python_preview:v1-"));
    let colliding = "def label(x):\n    return 'current001612  x'\n";
    let colliding_id = selected_id(check(colliding)?);
    assert_ne!(colliding_id, "probe:src_subject.py:python_preview:7bb65c5e");
    assert!(colliding_id.contains(":python_preview:v1-"));
    let legacy_id = "probe:src_subject.py:python_preview:78348af1";
    assert_ne!(
        id, legacy_id,
        "ambiguous historical ID must not match either value"
    );
    assert_eq!(id, selected_id(check(formatted)?));
    assert_ne!(id, selected_id(check(changed)?));
    fixture.write("suppressions.toml", &format!(
        "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{legacy_id}\"\nreason = \"ambiguous old value\"\nowner = \"identity-test\"\n"
    ))?;
    for source in [original, changed] {
        let outcome = check(source)?
            .suppression
            .ok_or("missing suppression outcome")?;
        assert!(
            outcome.suppressed.is_empty(),
            "legacy ID must not suppress either value"
        );
        assert!(!outcome.warnings.is_empty());
    }
    fixture.write("suppressions.toml", &format!(
        "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{id}\"\nreason = \"reviewed original value\"\nowner = \"identity-test\"\n"
    ))?;
    let current = check(original)?
        .suppression
        .ok_or("missing suppression outcome")?;
    assert_eq!(current.suppressed.len(), 1);
    let outcome = check(changed)?
        .suppression
        .ok_or("missing suppression outcome")?;
    assert!(
        outcome.suppressed.is_empty(),
        "old value must not suppress the new one"
    );
    assert!(
        !outcome.warnings.is_empty(),
        "stale selector must be visible"
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_multiline_identity_on_diff_repo_and_deleted_paths() -> Result<(), String> {
    let fixture = Fixture::new(&[])?;
    fixture.write(
        "pyproject.toml",
        "[project]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\n",
    )?;
    let mut config = ripr::config::RiprConfig::default();
    config.languages.enabled = vec![
        ripr::domain::LanguageId::Rust,
        ripr::domain::LanguageId::Python,
    ];
    let before = "def label():\n    return 'old'\n";
    let a = "def label():\n    return  \"\"\"foo \nbar\"\"\"\n";
    let formatted = "def label():\n    return    \"\"\"foo \nbar\"\"\"\n";
    let changed = "def label():\n    return  \"\"\"foo  \nbar\"\"\"\n";
    let mut diff_ids = Vec::new();
    let mut repo_ids = Vec::new();
    for source in [a, formatted, changed] {
        fixture.write("src/subject.py", source)?;
        let line = source.lines().nth(1).ok_or("missing opening line")?;
        let select = |out: CheckOutput| -> Result<String, String> {
            let rows: Vec<_> = out
                .findings
                .iter()
                .filter(|f| {
                    f.probe
                        .expression
                        .lines()
                        .next()
                        .is_some_and(|first| first.trim_start() == line.trim_start())
                })
                .collect();
            if rows.len() != 1 {
                return Err(format!("expected one opening-line finding, got {rows:?}"));
            }
            Ok(rows[0].id.clone())
        };
        diff_ids.push(select(
            fixture.check_with_config(&[("src/subject.py", before, source)], &config)?,
        )?);
        repo_ids.push(select(ripr::app::check_workspace_repo_with_config(
            CheckInput {
                root: fixture.root.clone(),
                mode: Mode::Draft,
                format: OutputFormat::Json,
                ..CheckInput::default()
            },
            &config,
        )?)?);
    }
    assert_eq!(diff_ids[0], diff_ids[1]);
    assert_ne!(diff_ids[0], diff_ids[2]);
    assert_eq!(repo_ids[0], repo_ids[1]);
    assert_ne!(repo_ids[0], repo_ids[2]);

    // The deleted line is found by its original coordinate, not the new-side
    // projected location. Keep the following return unchanged to isolate it.
    let live = "def label():\n    return 'done'\n";
    let mut deleted_ids = Vec::new();
    for (spaces, indent) in [(" ", "  "), (" ", "    "), ("  ", "  ")] {
        let old = format!(
            "def label():\n    value{indent}= \"\"\"foo{spaces}\nbar\"\"\"\n    return 'done'\n"
        );
        fixture.write("src/subject.py", live)?;
        let line = old.lines().nth(1).ok_or("missing removed line")?;
        let out = fixture.check_with_config(&[("src/subject.py", &old, live)], &config)?;
        let rows: Vec<_> = out
            .findings
            .iter()
            .filter(|f| f.probe.expression == line && f.probe.after.is_none())
            .collect();
        if rows.len() != 1 {
            return Err(format!("expected one deleted-line finding, got {rows:?}"));
        }
        deleted_ids.push(rows[0].id.clone());
    }
    assert_eq!(deleted_ids[0], deleted_ids[1]);
    assert_ne!(deleted_ids[0], deleted_ids[2]);
    Ok(())
}

#[cfg(all(feature = "lang-python", unix))]
#[test]
fn python_colon_path_keeps_identity_and_rejects_legacy_selector() -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let path = "src/a:b.py";
    let before = "def label(x):\n    return x\n";
    let one = "def label(x):\n    return 'a b' + x\n";
    let formatted = "def label(x):\n    return 'a b'  +   x\n";
    let two = "def label(x):\n    return 'a  b' + x\n";
    let fixture = Fixture::new(&[(path, one)])?;
    fixture.write(
        "pyproject.toml",
        "[project]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\n",
    )?;
    let mut config = ripr::config::RiprConfig::default();
    config.languages.enabled = vec![
        ripr::domain::LanguageId::Rust,
        ripr::domain::LanguageId::Python,
    ];
    let check = |source: &str| -> Result<CheckOutput, String> {
        fixture.write(path, source)?;
        fixture.check_with_config(&[(path, before, source)], &config)
    };
    let baseline = check(one)?;
    assert_eq!(
        baseline.findings.len(),
        1,
        "fixture must select one finding"
    );
    let finding = &baseline.findings[0];
    let id = finding.id.clone();
    assert!(
        id.starts_with("probe:src_a:b.py:python_preview:v1-"),
        "{id}"
    );
    let owner = finding
        .probe
        .owner
        .as_ref()
        .ok_or("missing owner")?
        .0
        .as_str();
    let payload = format!("src_a:b.py\0python_preview\0{owner}\0return 'a b' + x\0");
    let digest = Sha256::digest(payload.as_bytes());
    let legacy = format!(
        "probe:src_a:b.py:python_preview:{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let get_id = |out: CheckOutput| -> Result<String, String> {
        if out.findings.len() != 1 {
            return Err(format!("expected one finding: {out:?}"));
        }
        Ok(out.findings[0].id.clone())
    };
    assert_eq!(id, get_id(check(formatted)?)?);
    assert_ne!(id, get_id(check(two)?)?);
    fixture.write("suppressions.toml", &format!("schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{legacy}\"\nreason = \"ambiguous legacy value\"\nowner = \"identity-test\"\n"))?;
    for source in [one, two] {
        let outcome = check(source)?
            .suppression
            .ok_or("missing suppression outcome")?;
        assert!(outcome.suppressed.is_empty());
        assert!(!outcome.warnings.is_empty());
    }
    fixture.write("suppressions.toml", &format!("schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{id}\"\nreason = \"reviewed value\"\nowner = \"identity-test\"\n"))?;
    assert_eq!(
        check(one)?
            .suppression
            .ok_or("missing suppression outcome")?
            .suppressed
            .len(),
        1
    );
    assert!(
        check(two)?
            .suppression
            .ok_or("missing suppression outcome")?
            .suppressed
            .is_empty()
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_repo_comment_termination_changes_identity_and_suppression() -> Result<(), String> {
    let fixture = Fixture::new(&[])?;
    fixture.write(
        "pyproject.toml",
        "[project]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\n",
    )?;
    let mut config = ripr::config::RiprConfig::default();
    config.languages.enabled = vec![
        ripr::domain::LanguageId::Rust,
        ripr::domain::LanguageId::Python,
    ];
    let active = "def label(x):\n    return (\"a b\" # note\n        + x\n    )\n";
    let formatted = "def label(x):\n    return  (\"a b\" # note\n          + x\n    )\n";
    let commented = "def label(x):\n    return (\"a b\" # note + x\n    )\n";
    let literal_hash = "def label(x):\n    return (\"a # b\"\n        + x\n    )\n";
    let literal_formatted = "def label(x):\n    return  (\"a # b\"\n          + x\n    )\n";
    let check = |source: &str| -> Result<CheckOutput, String> {
        fixture.write("src/subject.py", source)?;
        ripr::app::check_workspace_repo_with_config(
            CheckInput {
                root: fixture.root.clone(),
                mode: Mode::Draft,
                format: OutputFormat::Json,
                suppression_policy: fixture
                    .root
                    .join("suppressions.toml")
                    .is_file()
                    .then(|| fixture.root.join("suppressions.toml")),
                ..CheckInput::default()
            },
            &config,
        )
    };
    let selected = |out: &CheckOutput| -> Result<String, String> {
        let rows: Vec<_> = out
            .findings
            .iter()
            .filter(|f| {
                f.probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.ends_with("::label"))
                    && f.probe.expression.starts_with("return")
            })
            .collect();
        if rows.len() != 1 {
            return Err(format!("expected one label return: {rows:?}"));
        }
        Ok(rows[0].id.clone())
    };
    let active_id = selected(&check(active)?)?;
    assert_eq!(active_id, selected(&check(formatted)?)?);
    assert_ne!(active_id, selected(&check(commented)?)?);
    let hash_id = selected(&check(literal_hash)?)?;
    assert_eq!(hash_id, selected(&check(literal_formatted)?)?);
    fixture.write("suppressions.toml", &format!(
        "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"{active_id}\"\nreason = \"reviewed active addition\"\nowner = \"identity-test\"\n"
    ))?;
    assert_eq!(
        check(active)?
            .suppression
            .ok_or("missing suppression outcome")?
            .suppressed
            .len(),
        1
    );
    let changed = check(commented)?
        .suppression
        .ok_or("missing suppression outcome")?;
    assert!(
        changed.suppressed.is_empty(),
        "suppression must not cross comment boundary"
    );
    assert!(!changed.warnings.is_empty());
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_findings_are_withheld_when_the_checkout_is_not_the_diff_post_image() -> Result<(), String>
{
    let fixture = Fixture::new(&[])?;
    fixture.write(
        "pyproject.toml",
        "[project]\nname=\"identity_fixture\"\nversion=\"0.0.0\"\n",
    )?;
    let mut config = ripr::config::RiprConfig::default();
    config.languages.enabled = vec![
        ripr::domain::LanguageId::Rust,
        ripr::domain::LanguageId::Python,
    ];
    let before =
        "def limit(quantity):\n    if quantity >= 100:\n        return 0.1\n    return 0.0\n";
    let after =
        "def limit(quantity):\n    if quantity > 100:\n        return 0.1\n    return 0.0\n";
    let python_findings = |output: &CheckOutput| {
        output
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .ends_with("subject.py")
            })
            .count()
    };
    // Positive control: the checkout is the diff's post-image, so the finding
    // is minted from verifiable source context.
    fixture.write("src/subject.py", after)?;
    let matching = fixture.check_with_config(&[("src/subject.py", before, after)], &config)?;
    assert_eq!(
        python_findings(&matching),
        1,
        "a verifiable post-image must keep its finding"
    );
    // Negative control: the same diff over the pre-image checkout cannot be
    // tied to source context, so the file's findings are withheld (fail
    // closed) rather than minted with an unverifiable identity.
    fixture.write("src/subject.py", before)?;
    let mismatched = fixture.check_with_config(&[("src/subject.py", before, after)], &config)?;
    assert_eq!(
        python_findings(&mismatched),
        0,
        "a checkout that is not the diff post-image must not yield findings"
    );
    Ok(())
}
