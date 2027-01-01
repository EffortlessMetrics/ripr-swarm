//! #18940: a changed member of a module-level lookup collection that no
//! other indexed source spells is named as the input to add. The class is
//! never moved by the reading.

use super::*;

const NAMES_OLD: &str = "const reserved = new Set([\n  \"break\",\n  \"throw\",\n  \"yield\",\n]);\n\nexport function safeName(name: string): string {\n  return reserved.has(name) ? `_${name}` : name;\n}\n";

fn names_source(member_row: &str) -> String {
    NAMES_OLD.replace("  \"throw\",", member_row)
}

fn test_source(input: &str) -> String {
    format!(
        "import {{ expect, it }} from \"vitest\";\nimport {{ safeName }} from \"../src/names\";\n\nit(\"prefixes a reserved name\", () => {{\n  expect(safeName(\"{input}\")).toBe(\"_{input}\");\n}});\n"
    )
}

fn sources(production: &str, test: &str) -> std::collections::HashMap<PathBuf, String> {
    [
        (PathBuf::from("src/names.ts"), production.to_string()),
        (PathBuf::from("test/names.test.ts"), test.to_string()),
    ]
    .into_iter()
    .collect()
}

fn reserved_owner(source: &str) -> Result<TypeScriptOwner, String> {
    extract_owners(Path::new("src/names.ts"), source)
        .into_iter()
        .find(|owner| owner.name == "reserved")
        .ok_or_else(|| format!("no `reserved` owner in {source}"))
}

fn unmentioned(
    production: &str,
    test: &str,
    line: usize,
    new_row: &str,
    old_row: Option<&str>,
) -> Result<Vec<String>, String> {
    let owner = reserved_owner(production)?;
    Ok(ts_unmentioned_collection_members(
        &owner,
        line,
        new_row,
        old_row,
        &sources(production, test),
        &complete_scan(),
    ))
}

fn complete_scan() -> CollectionMemberScan {
    let mut scan = CollectionMemberScan::default();
    scan.workspace_read_complete = true;
    scan
}

#[test]
fn a_member_no_other_source_spells_is_named() -> Result<(), String> {
    // Renamed member: both the removed and the added input changed sides.
    let production = names_source("  \"throws\",");
    assert_eq!(
        unmentioned(
            &production,
            &test_source("break"),
            3,
            "  \"throws\",",
            Some("  \"throw\",")
        )?,
        vec!["throw".to_string(), "throws".to_string()]
    );
    // Emptied member (the Stryker StringLiteral edit): only the old one.
    let production = names_source("  \"\",");
    assert_eq!(
        unmentioned(
            &production,
            &test_source("break"),
            3,
            "  \"\",",
            Some("  \"throw\",")
        )?,
        vec!["throw".to_string()]
    );
    // A new row with no old text, single quotes, no trailing comma.
    let production = NAMES_OLD.replace("  \"yield\",", "  \"yield\",\n  'await'");
    assert_eq!(
        unmentioned(&production, &test_source("break"), 5, "  'await'", None)?,
        vec!["await".to_string()]
    );
    Ok(())
}

#[test]
fn a_member_a_test_spells_is_not_named() -> Result<(), String> {
    let production = names_source("  \"throws\",");
    // The test passes the removed member: only the added one is unmentioned.
    assert_eq!(
        unmentioned(
            &production,
            &test_source("throw"),
            3,
            "  \"throws\",",
            Some("  \"throw\",")
        )?,
        vec!["throws".to_string()]
    );
    // Any quote style in any other indexed source counts as a mention.
    for spelling in ["'throw'", "`throw`", "\"throw\""] {
        let test = format!("const rows = [{spelling}, 'throws'];\n");
        assert_eq!(
            unmentioned(&production, &test, 3, "  \"throws\",", Some("  \"throw\","))?,
            Vec::<String>::new(),
            "{spelling}"
        );
    }
    Ok(())
}

#[test]
fn an_unread_shape_names_nothing() -> Result<(), String> {
    let test = test_source("break");
    let new_row = "  \"throws\",";
    let old_row = Some("  \"throw\",");
    // No membership test on the collection in its file.
    let production =
        names_source(new_row).replace("reserved.has(name)", "reserved.size > name.length");
    assert_eq!(
        unmentioned(&production, &test, 3, new_row, old_row)?,
        Vec::<String>::new()
    );
    // `.has` on another binding whose name ends the same way.
    let production = names_source(new_row).replace("reserved.has(name)", "unreserved.has(name)");
    assert_eq!(
        unmentioned(&production, &test, 3, new_row, old_row)?,
        Vec::<String>::new()
    );
    // The opening and closing rows are not member rows.
    let production = names_source(new_row);
    for line in [1, 5] {
        assert_eq!(
            unmentioned(&production, &test, line, new_row, old_row)?,
            Vec::<String>::new(),
            "line {line}"
        );
    }
    // A row that is not one plain quoted member, on either side.
    for (new_row, old_row) in [
        ("  \"throws\", \"await\",", Some("  \"throw\",")),
        ("  \"throws\", // was throw", Some("  \"throw\",")),
        ("  \"thr\\\"ows\",", Some("  \"throw\",")),
        ("  `throws`,", Some("  \"throw\",")),
        ("  \"throws\",", Some("  ...others,")),
        ("  name,", None),
    ] {
        assert_eq!(
            unmentioned(&production, &test, 3, new_row, old_row)?,
            Vec::<String>::new(),
            "{new_row:?} / {old_row:?}"
        );
    }
    // An unchanged member (a whitespace or quote-style edit).
    assert_eq!(
        unmentioned(&production, &test, 3, "  'throw',", Some("  \"throw\","))?,
        Vec::<String>::new()
    );
    // The only membership test is in a comment or a string.
    for dead in [
        "true; // was reserved.has(name)",
        "\"reserved.includes(name)\".length > 0",
    ] {
        let production = names_source(new_row).replace("reserved.has(name)", dead);
        assert_eq!(
            unmentioned(&production, &test, 3, new_row, old_row)?,
            Vec::<String>::new(),
            "{dead}"
        );
    }
    // The members are transformed after the literal closes.
    let production = names_source(new_row).replace("]);", "].map((word) => word.toUpperCase()));");
    assert_eq!(
        unmentioned(&production, &test, 3, new_row, old_row)?,
        Vec::<String>::new()
    );
    // Another row of the collection is not one plain member (a nested
    // array, a spread, a computed member): the rows are not all inputs.
    for other_row in ["  [\"break\"],", "  ...others,", "  prefix + \"x\","] {
        let production = names_source(new_row).replace("  \"break\",", other_row);
        assert_eq!(
            unmentioned(&production, &test, 3, new_row, old_row)?,
            Vec::<String>::new(),
            "{other_row}"
        );
    }
    // A source the run could not read might spell the member.
    let production = names_source(new_row);
    let owner = reserved_owner(&production)?;
    assert_eq!(
        ts_unmentioned_collection_members(
            &owner,
            3,
            new_row,
            old_row,
            &sources(&production, &test),
            &CollectionMemberScan::default(),
        ),
        Vec::<String>::new()
    );
    // A collection that is not a literal opened on the first row.
    let production =
        names_source(new_row).replace("const reserved = new Set([", "const reserved = build([");
    assert_eq!(
        unmentioned(&production, &test, 3, new_row, old_row)?,
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn typed_sets_and_arrays_are_read() -> Result<(), String> {
    let test = test_source("break");
    for (opening, method) in [
        ("const reserved = new Set<string>([", "reserved.has(name)"),
        (
            "const reserved: Set<string> = new Set([",
            "reserved.has(name)",
        ),
        ("export const reserved = [", "reserved.includes(name)"),
        (
            "const reserved: readonly string[] = [",
            "reserved.includes(name)",
        ),
    ] {
        let production = names_source("  \"throws\",")
            .replace("const reserved = new Set([", opening)
            .replace(
                "]);",
                if opening.ends_with("= [") {
                    "];"
                } else {
                    "]);"
                },
            )
            .replace("reserved.has(name)", method);
        assert_eq!(
            unmentioned(&production, &test, 3, "  \"throws\",", Some("  \"throw\","))?,
            vec!["throw".to_string(), "throws".to_string()],
            "{opening}"
        );
    }
    Ok(())
}

/// A test in the collection's own file (in-source vitest) that passes the
/// member spells it outside the collection's rows.
#[test]
fn a_member_spelled_in_its_own_file_outside_the_collection_is_not_named() -> Result<(), String> {
    let new_row = "  \"throws\",";
    let production = format!(
        "{}\nif (import.meta.vitest) {{\n  expect(safeName(\"throw\")).toBe(\"_throw\");\n}}\n",
        names_source(new_row)
    );
    assert_eq!(
        unmentioned(
            &production,
            &test_source("break"),
            3,
            new_row,
            Some("  \"throw\",")
        )?,
        vec!["throws".to_string()]
    );
    Ok(())
}

/// One owner's rows share one read of the workspace, and removed members
/// (which that read cannot hold) stop being named past the per-owner bound
/// instead of costing one scan each.
#[test]
fn removed_members_are_bounded_per_owner() -> Result<(), String> {
    let production = names_source("  \"throws\",");
    let owner = reserved_owner(&production)?;
    let sources = sources(&production, &test_source("break"));
    let scan = complete_scan();
    let mut named_removed = 0;
    for index in 0..40 {
        let old_row = format!("  \"gone{index}\",");
        let members = ts_unmentioned_collection_members(
            &owner,
            3,
            "  \"throws\",",
            Some(&old_row),
            &sources,
            &scan,
        );
        assert!(members.contains(&"throws".to_string()), "{members:?}");
        named_removed += members.len() - 1;
    }
    assert_eq!(named_removed, 16);
    Ok(())
}

#[test]
fn the_sentence_names_the_members_and_the_callers() {
    assert_eq!(
        ts_unmentioned_member_sentence(&[], "reserved", "`safeName`"),
        None
    );
    assert_eq!(
        ts_unmentioned_member_sentence(&["throw".to_string()], "reserved", "`safeName`").as_deref(),
        Some(ONE_MEMBER_SENTENCE)
    );
    assert_eq!(
        ts_unmentioned_member_sentence(
            &["throw".to_string(), "throws".to_string()],
            "reserved",
            "`safeName`"
        )
        .as_deref(),
        Some(TWO_MEMBER_SENTENCE)
    );
}

const ONE_MEMBER_SENTENCE: &str = " No indexed source spells the changed member `throw` as a string literal outside this collection, so no test appears to pass it; unless one builds it another way, add a case that passes it to a caller of `reserved` (`safeName`).";
const TWO_MEMBER_SENTENCE: &str = " No indexed source spells the changed members `throw` and `throws` as string literals outside this collection, so no test appears to pass them; unless one builds them another way, add a case that passes each to a caller of `reserved` (`safeName`).";

/// The adapter's finding for the member row changed from `"throw"` to
/// `"throws"`, with the given test file and a second production file
/// holding `other_source`.
fn member_finding(label: &str, test: &str, other_source: &str) -> Result<Finding, String> {
    member_finding_in(label, test, other_source, |_| Ok(()))
}

/// [`member_finding`], with `arrange` adding to the workspace before the run.
fn member_finding_in(
    label: &str,
    test: &str,
    other_source: &str,
    arrange: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let new_row = "  \"throws\",";
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"pkg","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"^3.0.0"}}"#,
    )?;
    ts_write_file(&root.join("src/names.ts"), &names_source(new_row))?;
    ts_write_file(&root.join("test/names.test.ts"), test)?;
    ts_write_file(&root.join("src/words.ts"), other_source)?;
    arrange(&root)?;
    let diff = format!(
        "diff --git a/src/names.ts b/src/names.ts\n--- a/src/names.ts\n+++ b/src/names.ts\n@@ -2,3 +2,3 @@\n   \"break\",\n-  \"throw\",\n+{new_row}\n   \"yield\",\n"
    );
    let changed_files = crate::analysis::diff::parse_unified_diff(&diff);
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        scip_index_path: None,
        scip_manifest_path: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = TypeScriptAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let _ = std::fs::remove_dir_all(&root);
    let mut findings = result?.findings;
    if findings.len() != 1 {
        return Err(format!("expected one finding: {findings:?}"));
    }
    Ok(findings.remove(0))
}

const UNRELATED_WORDS: &str = "export const words = [\"if\"];\n";
const SPELLING_WORDS: &str = "export const words = [\"throw\", 'throws'];\n";

/// End to end, under an exact assertion on the caller (`static_unknown`)
/// and under a smoke assertion (`weakly_exposed`): the hint rides the
/// existing missing-evidence line, and the finding is otherwise the one the
/// same change has when another source spells the members.
#[test]
fn the_finding_names_the_member_and_keeps_its_class() -> Result<(), String> {
    let smoke = test_source("break").replace(".toBe(\"_break\")", ".toBeTruthy()");
    for (label, test, class) in [
        ("exact", test_source("break"), ExposureClass::StaticUnknown),
        ("smoke", smoke, ExposureClass::WeaklyExposed),
    ] {
        let named = member_finding(
            &format!("member-hint-named-{label}"),
            &test,
            UNRELATED_WORDS,
        )?;
        let spelled = member_finding(
            &format!("member-hint-spelled-{label}"),
            &test,
            SPELLING_WORDS,
        )?;
        assert_eq!(named.class, class, "{label}: {named:?}");
        assert_eq!(spelled.class, class, "{label}: {spelled:?}");
        assert!(
            named
                .missing
                .iter()
                .any(|line| line.ends_with(TWO_MEMBER_SENTENCE)),
            "{label}: {:?}",
            named.missing
        );
        let without_hint: Vec<String> = named
            .missing
            .iter()
            .map(|line| line.replace(TWO_MEMBER_SENTENCE, ""))
            .collect();
        assert_eq!(
            without_hint, spelled.missing,
            "{label}: the hint only extends the line"
        );
    }
    Ok(())
}

/// A caller past the plain-call bound (#17562) is disclosed in the reach
/// clause only; the hint still lists the callers without that note.
#[test]
fn a_caller_past_the_call_bound_is_named_without_the_bound_note() -> Result<(), String> {
    let test = test_source("break").replace("safeName", "render");
    let finding = member_finding_in("member-hint-deep", &test, UNRELATED_WORDS, |root| {
        let chain = "function first(name: string): string {\n  return safeName(name);\n}\nfunction second(name: string): string {\n  return first(name);\n}\nfunction third(name: string): string {\n  return second(name);\n}\nexport function render(name: string): string {\n  return third(name);\n}\n";
        ts_write_file(
            &root.join("src/names.ts"),
            &format!("{}{chain}", names_source("  \"throws\",")),
        )
    })?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding.missing.iter().any(|line| {
            line.contains("callers more than 3 calls away (`render`)")
                && line
                    .ends_with("add a case that passes each to a caller of `reserved` (`render`).")
        }),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_cut_short_or_link_skipping_walk_is_not_complete() {
    assert!(ts_workspace_walk_is_complete(false, 0, 0));
    assert!(!ts_workspace_walk_is_complete(true, 0, 0));
    assert!(!ts_workspace_walk_is_complete(false, 1, 0));
    assert!(!ts_workspace_walk_is_complete(false, 0, 1));
}

fn assert_no_member_hint(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .all(|line| !line.contains("No indexed source spells")),
        "{:?}",
        finding.missing
    );
}

/// A test file the run could not decode might spell the member, so the run
/// cannot say that no source does.
#[test]
fn an_unreadable_source_turns_the_hint_off() -> Result<(), String> {
    let finding = member_finding_in(
        "member-hint-undecodable",
        &test_source("break"),
        UNRELATED_WORDS,
        |root| {
            std::fs::write(
                root.join("test/more.test.ts"),
                b"const word = \"throw\"; // \xff\xfe\n",
            )
            .map_err(|err| err.to_string())
        },
    )?;
    assert_no_member_hint(&finding);
    Ok(())
}

/// A directory the walk cannot list might hold a test that spells the
/// member. The hint assertion is skipped when the process can list the
/// directory anyway (running as root).
#[cfg(unix)]
#[test]
fn an_unlistable_directory_turns_the_hint_off() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut unlistable = false;
    let mut private_dir = None;
    let finding = member_finding_in(
        "member-hint-unlistable",
        &test_source("break"),
        UNRELATED_WORDS,
        |root| {
            let private = root.join("private");
            ts_write_file(
                &private.join("more.test.ts"),
                "const word = \"throw\";\nconst next = \"throws\";\n",
            )?;
            std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o300))
                .map_err(|err| err.to_string())?;
            unlistable = std::fs::read_dir(&private).is_err();
            private_dir = Some(private);
            Ok(())
        },
    );
    if let Some(private) = private_dir {
        // The helper's cleanup cannot remove a directory it cannot list.
        let _ = std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700));
        if let Some(root) = private.parent() {
            let _ = std::fs::remove_dir_all(root);
        }
    }
    let finding = finding?;
    if unlistable {
        assert_no_member_hint(&finding);
    }
    Ok(())
}

/// A test behind a symlinked directory is not indexed, so the run cannot say
/// that no source spells the member.
#[cfg(unix)]
#[test]
fn a_skipped_link_turns_the_hint_off() -> Result<(), String> {
    let outside = ts_unique_tempdir("member-hint-link-target")?;
    ts_write_file(
        &outside.join("more.test.ts"),
        "const word = \"throw\";\nconst next = \"throws\";\n",
    )?;
    let finding = member_finding_in(
        "member-hint-linked",
        &test_source("break"),
        UNRELATED_WORDS,
        |root| {
            std::os::unix::fs::symlink(&outside, root.join("linked")).map_err(|err| err.to_string())
        },
    );
    let _ = std::fs::remove_dir_all(&outside);
    let finding = finding?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .all(|line| !line.contains("No indexed source spells")),
        "{:?}",
        finding.missing
    );
    Ok(())
}
