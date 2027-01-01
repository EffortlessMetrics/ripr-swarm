//! Integrity of the language-owned Go seed inputs. Independent judgments and
//! product observations are owned by the federated corpus, not this check.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn names(dir: &Path) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().map_err(|e| e.to_string())?.is_symlink() {
            return Err(format!("unexpected symlink {}", entry.path().display()));
        }
        names.insert(
            entry
                .file_name()
                .into_string()
                .map_err(|name| format!("non-UTF8 fixture name {}", name.to_string_lossy()))?,
        );
    }
    Ok(names)
}

fn field<'a>(row: &'a Value, key: &str) -> Result<&'a str, String> {
    row[key]
        .as_str()
        .ok_or_else(|| format!("missing string {key}"))
}

fn span<'a>(source: &'a str, s: &Value) -> Result<(usize, usize, &'a str), String> {
    let offset = |i: usize| {
        s["bytes"][i]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("invalid byte offset")
    };
    let (start, end) = (offset(0)?, offset(1)?);
    let slice = source.get(start..end).ok_or("span outside source")?;
    if slice.is_empty() || slice.contains('\n') || Some(slice) != s["text"].as_str() {
        return Err("span text mismatch".into());
    }
    let prefix = &source[..start];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = prefix.rsplit('\n').next().unwrap_or("").len();
    if s["line"] != line || s["columns"] != serde_json::json!([col, col + slice.len()]) {
        return Err("line/byte columns disagree with exact span".into());
    }
    let full_line = source.lines().nth(line - 1).ok_or("missing line")?;
    Ok((start, end, full_line))
}

fn check_case(root: &Path, id: &str, row: &Value) -> Result<(), String> {
    if !row["judgment"].is_null() || !row["runtime_evidence"].is_null() {
        return Err("the synthetic seed cannot supply a judgment or runtime receipt".into());
    }
    let dir = root.join("input").join(id);
    let files = names(&dir)?;
    let mut expected = BTreeSet::from([
        "go.mod".into(),
        "subject.go".into(),
        "subject_test.go".into(),
    ]);
    if id == "assembly-boundary" {
        expected.insert("native_amd64.s".into());
    }
    if files != expected {
        return Err("incomplete or unexpected source tree".into());
    }
    let source = text(&dir.join("subject.go"))?;
    let (start, end, removed) = span(&source, &row["base_span"])?;
    let replacement = field(&row["head_span"], "text")?;
    if &source[start..end] == replacement {
        return Err("unchanged source edit".into());
    }
    let mut candidate = source.clone();
    candidate.replace_range(start..end, replacement);
    let (new_start, _, added) = span(&candidate, &row["head_span"])?;
    if start != new_start {
        return Err("edit moved between sides".into());
    }
    let number = &row["base_span"]["line"];
    let patch = text(&root.join("diffs").join(format!("{id}.diff")))?;
    let expected_patch = format!(
        "--- a/subject.go\n+++ b/subject.go\n@@ -{number},1 +{number},1 @@\n-{removed}\n+{added}\n"
    );
    if patch != expected_patch || row["diff_sha256"] != digest(patch.as_bytes()) {
        return Err("patch differs from exact edit or selected digest".into());
    }

    let mut base = String::new();
    let mut head = String::new();
    for name in files {
        let data = text(&dir.join(&name))?;
        let old_hash = digest(data.as_bytes());
        let new_hash = if name == "subject.go" {
            digest(candidate.as_bytes())
        } else {
            old_hash.clone()
        };
        base.push_str(&format!("{name}\0{old_hash}\n"));
        head.push_str(&format!("{name}\0{new_hash}\n"));
    }
    if row["base_tree_sha256"] != digest(base.as_bytes())
        || row["head_tree_sha256"] != digest(head.as_bytes())
    {
        return Err("selected base/head tree differs from retained source, test or module".into());
    }
    if (row["expected_direction"] == "should_limit") != row["limitation"].is_string() {
        return Err("limited direction and limitation disagree".into());
    }
    Ok(())
}

pub(super) fn check(root: &Path) -> Result<usize, String> {
    names(root)?;
    crate::verification_contracts::validate_json_file_against_schema(
        root,
        "manifest.json",
        "manifest.schema.json",
    )?;
    let manifest = text(&root.join("manifest.json"))?;
    if text(&root.join("SHA256SUMS"))?
        != format!("{}  manifest.json\n", digest(manifest.as_bytes()))
    {
        return Err("selection digest differs from manifest".into());
    }
    let parsed: Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
    let rows = parsed["cases"].as_array().ok_or("missing cases")?;
    let mut ids = BTreeSet::new();
    let mut diffs = BTreeSet::new();
    let mut subjects = BTreeSet::new();
    let mut directions = BTreeSet::new();
    let mut previous = "";
    let inputs = names(&root.join("input"))?;
    let patches = names(&root.join("diffs"))?;
    for row in rows {
        let id = field(row, "id")?;
        if id <= previous
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !inputs.contains(id)
        {
            return Err(format!("missing, unsafe, duplicate or unordered case {id}"));
        }
        previous = id;
        let patch = format!("{id}.diff");
        if !patches.contains(&patch) {
            return Err(format!("{id}: missing patch"));
        }
        ids.insert(id.to_string());
        diffs.insert(patch);
        directions.insert(field(row, "expected_direction")?);
        let subject = (
            field(row, "base_tree_sha256")?,
            field(row, "changed_path")?,
            row["base_span"]["bytes"].to_string(),
        );
        if !subjects.insert(subject) {
            return Err(format!("{id}: duplicate selected span"));
        }
        check_case(root, id, row).map_err(|error| format!("{id}: {error}"))?;
    }
    if inputs != ids
        || patches != diffs
        || directions != BTreeSet::from(["should_gap", "should_limit", "should_stay_quiet"])
    {
        return Err("unselected source/diff or missing direction".into());
    }
    Ok(rows.len())
}

fn check_upstream_provenance(id: &str, row: &Value) -> Result<(), String> {
    for key in ["parent", "head", "parent_tree", "head_tree"] {
        let oid = field(row, key)?;
        if oid.len() != 40
            || !oid
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!("{id}: invalid upstream Git object id for {key}"));
        }
    }
    if row["parent"] == row["head"] || row["parent_tree"] == row["head_tree"] {
        return Err(format!("{id}: selected revisions have no source change"));
    }
    for key in [
        "repository",
        "module",
        "license",
        "changed_owner",
        "test",
        "control",
        "coverage_role",
    ] {
        if field(row, key)?.trim().is_empty() {
            return Err(format!("{id}: empty upstream {key}"));
        }
    }
    let repository = field(row, "repository")?;
    if !repository
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(host, path)| !host.is_empty() && !path.is_empty())
        || repository.contains(char::is_whitespace)
    {
        return Err(format!("{id}: expected an HTTPS repository URL"));
    }
    let license = field(row, "license")?;
    if !license
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return Err(format!("{id}: expected a license identifier"));
    }
    Ok(())
}

/// Public inputs keep their upstream revisions and native paths. They are a
/// separate selection from the authored, single-edit synthetic controls.
pub(super) fn check_upstream(root: &Path) -> Result<usize, String> {
    use super::retained_files::verify_file;

    let mut unselected = names(root)?;
    unselected.remove("SHA256SUMS");
    unselected.remove("selection.json");
    let manifest = text(&root.join("selection.json"))?;
    if text(&root.join("SHA256SUMS"))?
        != format!("{}  selection.json\n", digest(manifest.as_bytes()))
    {
        return Err("upstream selection digest mismatch".into());
    }
    let parsed: Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
    let rows = parsed["cases"].as_array().ok_or("missing upstream cases")?;
    if rows.is_empty() {
        return Err("empty upstream selection".into());
    }
    let mut revisions = BTreeSet::new();
    for row in rows {
        let id = field(row, "id")?;
        if !unselected.remove(id) {
            return Err(format!("missing or duplicate upstream subject: {id}"));
        }
        check_upstream_provenance(id, row)?;
        if !revisions.insert((
            field(row, "repository")?,
            field(row, "parent")?,
            field(row, "head")?,
        )) {
            return Err(format!("{id}: duplicate selected upstream change"));
        }
        let dir = root.join(id);
        if names(&dir)? != BTreeSet::from(["change.patch".into(), "input".into()]) {
            return Err(format!(
                "{id}: expected the base snapshot and upstream change"
            ));
        }
        let input = names(&dir.join("input"))?;
        if !input.contains(field(row, "license_file")?)
            || !input.contains("go.mod")
            || !input.iter().any(|name| name.ends_with("_test.go"))
            || !input
                .iter()
                .any(|name| name.ends_with(".go") && !name.ends_with("_test.go"))
        {
            return Err(format!("{id}: missing module, license, source or test"));
        }
        let module = field(row, "module")?;
        if !text(&dir.join("input/go.mod"))?
            .lines()
            .any(|line| line.split_whitespace().eq(["module", module]))
        {
            return Err(format!(
                "{id}: retained go.mod disagrees with selected module"
            ));
        }
        let mut remaining: BTreeSet<_> = input.into_iter().map(|n| format!("input/{n}")).collect();
        remaining.insert("change.patch".into());
        for entry in row["files"]
            .as_array()
            .ok_or("missing upstream file pins")?
        {
            let path = field(entry, "path")?;
            if !remaining.remove(path) {
                return Err(format!("{id}: duplicate or unexpected file pin {path}"));
            }
            verify_file(&dir, entry)?;
        }
        if !remaining.is_empty() {
            return Err(format!("{id}: unpinned upstream files: {remaining:?}"));
        }
    }
    if !unselected.is_empty() {
        return Err(format!("unselected upstream subjects: {unselected:?}"));
    }
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_replay_requires_the_selected_patch_bytes() -> Result<(), String> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/go-judged-corpus/upstream");
        let guard = TempCopy(crate::tests::temp_dir("go-upstream-patch-pin"));
        let copy = guard.0.as_path();
        crate::tests::copy_dir_recursive(&root, copy)?;
        assert!(check_upstream(copy)? > 0);
        fs::write(copy.join("masterminds-semver-less-equal/change.patch"), b"")
            .map_err(|e| e.to_string())?;
        assert!(check_upstream(copy).is_err_and(|e| e.contains("digest mismatch: change.patch")));
        Ok(())
    }

    #[test]
    fn upstream_selection_rejects_repinned_broken_provenance() -> Result<(), String> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/go-judged-corpus/upstream");
        let guard = TempCopy(crate::tests::temp_dir("go-upstream-provenance"));
        let copy = guard.0.as_path();
        crate::tests::copy_dir_recursive(&root, copy)?;
        let source = super::super::retained_files::read_json(&root.join("selection.json"))?;
        for (field, value, error) in [
            ("head", Value::Null, "missing string head"),
            (
                "parent_tree",
                serde_json::json!("latest"),
                "invalid upstream Git object id",
            ),
            (
                "module",
                serde_json::json!("example.com/wrong"),
                "go.mod disagrees",
            ),
            (
                "license_file",
                serde_json::json!("absent.txt"),
                "missing module, license, source or test",
            ),
        ] {
            let mut manifest = source.clone();
            manifest["cases"][0][field] = value;
            let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
            fs::write(copy.join("selection.json"), &bytes).map_err(|e| e.to_string())?;
            fs::write(
                copy.join("SHA256SUMS"),
                format!("{}  selection.json\n", digest(&bytes)),
            )
            .map_err(|e| e.to_string())?;
            assert!(
                check_upstream(copy).is_err_and(|e| e.contains(error)),
                "{field}"
            );
        }
        Ok(())
    }

    struct TempCopy(std::path::PathBuf);

    impl Drop for TempCopy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn removing_a_hard_row_still_fails_after_repinning() -> Result<(), String> {
        let retained = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/go-judged-corpus");
        let guard = TempCopy(crate::tests::temp_dir("go-seed-row-removal"));
        let copy = guard.0.as_path();
        crate::tests::copy_dir_recursive(&retained, copy)?;
        check(copy)?;
        let mut manifest = super::super::retained_files::read_json(&copy.join("manifest.json"))?;
        manifest["cases"]
            .as_array_mut()
            .ok_or("missing cases")?
            .retain(|r| r["id"] != "partial-source");
        let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
        fs::write(copy.join("manifest.json"), &bytes).map_err(|e| e.to_string())?;
        fs::write(
            copy.join("SHA256SUMS"),
            format!("{}  manifest.json\n", digest(&bytes)),
        )
        .map_err(|e| e.to_string())?;
        let result = check(copy);
        assert!(result.is_err_and(|e| e.contains("unselected source/diff")));
        Ok(())
    }

    #[test]
    fn boundary_pair_preserves_the_two_different_equality_outcomes() -> Result<(), String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/go-judged-corpus");
        let manifest = super::super::retained_files::read_json(&root.join("manifest.json"))?;
        let rows = manifest["cases"].as_array().ok_or("missing cases")?;
        for (id, old, new, direction) in [
            (
                "equivalent-clamp",
                "x > max",
                "x >= max",
                "should_stay_quiet",
            ),
            (
                "policy-threshold",
                "total >= 100",
                "total > 100",
                "should_gap",
            ),
        ] {
            let row = rows
                .iter()
                .find(|r| r["id"] == id)
                .ok_or("missing boundary control")?;
            check_case(&root, id, row)?;
            assert_eq!(row["base_span"]["text"], old);
            assert_eq!(row["head_span"]["text"], new);
            assert_eq!(row["expected_direction"], direction);
        }
        Ok(())
    }

    #[test]
    fn exact_edit_and_limitation_controls() -> Result<(), String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/go-judged-corpus");
        let rows = super::super::retained_files::read_json(&root.join("manifest.json"))?;
        let row = rows["cases"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == "interface-dispatch"))
            .ok_or("missing control")?;
        let id = field(row, "id")?;
        check_case(&root, id, row)?;
        for (path, replacement) in [
            (
                "/judgment",
                serde_json::json!({"independent_judgment_ref":"self", "terminal_label":"accurate"}),
            ),
            ("/head_span/columns/1", serde_json::json!(0)),
            ("/base_span/bytes/0", serde_json::json!(1)),
            ("/expected_direction", serde_json::json!("should_gap")),
            ("/head_tree_sha256", serde_json::json!("stale")),
            ("/diff_sha256", serde_json::json!("stale")),
        ] {
            let mut changed = row.clone();
            *changed.pointer_mut(path).ok_or("missing mutation target")? = replacement;
            assert!(check_case(&root, id, &changed).is_err(), "{path}");
        }
        assert_eq!(
            check(&root)?,
            rows["cases"].as_array().ok_or("missing cases")?.len()
        );
        Ok(())
    }
}
