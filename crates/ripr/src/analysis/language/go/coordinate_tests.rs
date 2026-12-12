use super::super::workspace::owner_project;
use super::*;
use crate::analysis::diff::ChangedLine;
use SourceCurrentness::{BaseDeleted, CandidateCurrent, MovedOrRenamed, UnresolvedSubject};

const PATH: &str = "policy.go";
const SOURCE: &str =
    "package policy\n\nfunc Eligible(âge int) bool {\n\treturn âge >= 18 && âge <= 65\n}\n";

fn snapshot(source: &str) -> Result<Snapshot, String> {
    owner_project::inspect_snapshot(
        &BTreeMap::from([
            ("go.mod".into(), b"module example.org/p\n".to_vec()),
            (PATH.into(), source.as_bytes().to_vec()),
        ]),
        None,
    )
    .map_err(|e| format!("{e:?}"))
}

/// Simulate a family producer with real parser ranges. Expected source
/// slices and scalar columns below are independent of this traversal.
fn sites(source: &str, expressions: &[&str]) -> Result<Vec<Site>, String> {
    let tree = parser::bounded_tree(source, || false).map_err(|e| format!("{e:?}"))?;
    let mut cursor = tree.walk();
    let mut result = Vec::new();
    loop {
        let node = cursor.node();
        if matches!(
            node.kind(),
            "binary_expression" | "call_expression" | "identifier" | "int_literal"
        ) && expressions.contains(&&source[node.byte_range()])
        {
            result.push(Site {
                bytes: node.byte_range(),
                family: ProbeFamily::Predicate,
                role: "operand".into(),
            });
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                if result.len() < expressions.len() {
                    return Err(format!("missing expressions {expressions:?}"));
                }
                return Ok(result);
            }
        }
    }
}

fn capture<'s>(source: &'s str, expressions: &[&str]) -> Result<Index<'s>, String> {
    index(
        &snapshot(source)?,
        Path::new(PATH),
        source,
        CandidateCurrent,
        &sites(source, expressions)?,
    )
    .map_err(|e| format!("{e:?}"))
}

fn change(source: &str, line: usize) -> Result<ChangedFile, String> {
    Ok(ChangedFile {
        path: PATH.into(),
        added_lines: vec![ChangedLine {
            line,
            new_side_line: line,
            text: source
                .lines()
                .nth(line - 1)
                .ok_or("missing diff line")?
                .to_owned(),
        }],
        removed_lines: vec![],
    })
}

#[test]
fn one_changed_line_names_two_sites_but_a_judged_operator_has_only_one_owner() -> Result<(), String>
{
    let projected = capture(SOURCE, &["âge >= 18", "âge <= 65"])?;
    let [left, right] = projected.rows.as_slice() else {
        return Err("expected both same-line expressions".into());
    };
    assert_ne!(left.id, right.id);
    assert_eq!(left.owner.0, "go:example.org/p::policy::Eligible");
    assert_eq!(&SOURCE[left.site.bytes.clone()], "âge >= 18");
    assert_eq!(&SOURCE[right.site.bytes.clone()], "âge <= 65");
    assert_eq!(left.span.start_point(), (4, 9));
    assert_eq!(left.span.end_point(), (4, 18));
    assert_eq!(right.span.start_point(), (4, 22));
    assert_eq!(right.span.end_point(), (4, 31));
    assert_eq!(
        projected.changed(&change(SOURCE, 4)?),
        Ok(vec![left, right])
    );
    assert_eq!(projected.changed(&change(SOURCE, 3)?), Ok(vec![]));
    let start = SOURCE.find(">=").ok_or("operator")?;
    assert_eq!(
        projected.containing(&projected.key, start..start + 2),
        Ok(Some(left))
    );
    assert_eq!(
        projected.intersecting(&projected.key, start..start + 2),
        Ok(vec![left])
    );
    let second = SOURCE.find("<=").ok_or("second operator")?;
    assert_eq!(
        projected.containing(&projected.key, second..second + 2),
        Ok(Some(right))
    );
    let gap = left.site.bytes.end..right.site.bytes.start;
    assert_eq!(projected.containing(&projected.key, gap.clone()), Ok(None));
    assert_eq!(projected.intersecting(&projected.key, gap), Ok(vec![]));
    let both = left.site.bytes.start..right.site.bytes.end;
    assert_eq!(projected.containing(&projected.key, both.clone()), Ok(None));
    assert_eq!(
        projected.intersecting(&projected.key, both),
        Ok(vec![left, right])
    );
    Ok(())
}

#[test]
fn crlf_and_multiline_offsets_roundtrip_and_never_count_utf8_bytes_as_columns() -> Result<(), String>
{
    let source = "package policy\r\nfunc F(âge int) int {\r\n\treturn f(âge +\r\n\t\t1)\r\n}\r\n";
    let idx = capture(source, &["f(âge +\r\n\t\t1)", "âge +\r\n\t\t1"])?;
    let [outer, inner] = idx.rows.as_slice() else {
        return Err("nested expressions".into());
    };
    assert_eq!(inner.span.start_point(), (3, 11));
    assert_eq!(inner.span.end_point(), (4, 4));
    assert_eq!(&source[inner.site.bytes.clone()], "âge +\r\n\t\t1");
    assert_eq!(idx.changed(&change(source, 4)?), Ok(vec![outer, inner]));
    let op = source.find('+').ok_or("operator")?;
    assert_eq!(idx.containing(&idx.key, op..op + 1), Ok(Some(inner)));
    assert_eq!(
        idx.intersecting(&idx.key, inner.site.bytes.start + 1..op),
        Err(Limit::InvalidSpan)
    );
    assert_eq!(idx.containing(&idx.key, op..op), Err(Limit::InvalidSpan));
    assert_eq!(
        idx.containing(&idx.key, op..usize::MAX),
        Err(Limit::InvalidSpan)
    );
    Ok(())
}

#[test]
fn removal_uses_exact_base_bytes_and_rejects_a_candidate_key_or_stale_line() -> Result<(), String> {
    let old = SOURCE.replace(">= 18", "> 18");
    let sites = sites(&old, &["âge > 18"])?;
    let snapshot = snapshot(&old)?;
    let read = |side| index(&snapshot, Path::new(PATH), &old, side, &sites);
    let mut changed = change(SOURCE, 4)?;
    let mut removed = change(&old, 4)?.added_lines.remove(0);
    removed.new_side_line = 1;
    changed.removed_lines.push(removed);
    let candidate = read(CandidateCurrent).map_err(|e| format!("{e:?}"))?;
    for side in [BaseDeleted, MovedOrRenamed] {
        let base = read(side).map_err(|e| format!("{e:?}"))?;
        assert!(!base.key.side.permits_candidate_action());
        assert_ne!(base.rows[0].id, candidate.rows[0].id);
        assert_eq!(base.changed(&changed), Ok(vec![&base.rows[0]]));
        assert_eq!(base.rows[0].span.start_line, 4);
        assert_eq!(
            base.containing(&candidate.key, base.rows[0].site.bytes.clone()),
            Err(Limit::StaleSource)
        );
    }
    assert_eq!(candidate.changed(&changed), Err(Limit::StaleSource));
    assert_eq!(read(UnresolvedSubject), Err(Limit::StaleSource));
    assert_eq!(
        index(&snapshot, Path::new(PATH), SOURCE, CandidateCurrent, &sites),
        Err(Limit::StaleSource)
    );
    Ok(())
}

#[test]
fn movement_only_changes_exact_coordinates_but_content_roles_and_owners_change_ids()
-> Result<(), String> {
    let before = capture(SOURCE, &["âge >= 18"])?;
    let moved = SOURCE.replace("\treturn ", "\n    return  ");
    let after = capture(&moved, &["âge >= 18"])?;
    assert_eq!(before.rows[0].id, after.rows[0].id);
    assert_ne!(before.rows[0].span, after.rows[0].span);
    assert_ne!(before.key, after.key);
    let changed = SOURCE.replace(">= 18", ">= 19");
    let replacement = capture(&changed, &["âge >= 19"])?;
    assert_eq!(before.rows[0].span, replacement.rows[0].span);
    assert_ne!(before.rows[0].id, replacement.rows[0].id);
    let renamed = SOURCE.replace("Eligible", "Other");
    assert_ne!(
        before.rows[0].id,
        capture(&renamed, &["âge >= 18"])?.rows[0].id
    );
    let mut roles = sites(SOURCE, &["âge >= 18"])?;
    let mut second = roles[0].clone();
    second.role = "guard".into();
    roles.push(second);
    let mut third = roles[0].clone();
    third.family = ProbeFamily::ReturnValue;
    roles.push(third);
    let distinct = index(
        &snapshot(SOURCE)?,
        Path::new(PATH),
        SOURCE,
        CandidateCurrent,
        &roles,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        distinct
            .rows
            .iter()
            .map(|row| &row.id)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    assert_eq!(
        distinct.containing(&distinct.key, roles[0].bytes.clone()),
        Err(Limit::Ambiguous)
    );
    Ok(())
}

#[test]
fn identical_expressions_take_ordinals_in_source_order_before_diff_filtering() -> Result<(), String>
{
    let source = SOURCE.replace("âge <= 65", "âge >= 18");
    let mut input = sites(&source, &["âge >= 18"])?;
    assert_eq!(input.len(), 2);
    let snapshot = snapshot(&source)?;
    let read = |s: &[Site]| {
        index(&snapshot, Path::new(PATH), &source, CandidateCurrent, s)
            .map_err(|e| format!("{e:?}"))
    };
    let forward = read(&input)?;
    input.reverse();
    let reversed = read(&input)?;
    assert_eq!(forward, reversed);
    assert_eq!(forward.rows[1].id.0, format!("{}.2", forward.rows[0].id.0));
    assert_eq!(
        forward.containing(&forward.key, input[0].bytes.clone()),
        Ok(Some(&forward.rows[1]))
    );
    Ok(())
}

#[test]
fn untrusted_spans_must_name_exact_owned_expressions() -> Result<(), String> {
    let source = "package policy\nvar pkg = 123\nfunc F(){var local int; use(local)}\n";
    let facts = snapshot(source)?;
    let read =
        |requested: &[Site]| index(&facts, Path::new(PATH), source, CandidateCurrent, requested);
    let locals = sites(source, &["local"])?;
    assert_eq!(locals.len(), 2);
    assert_eq!(read(&locals[..1]), Err(Limit::InvalidSpan));
    assert!(read(&locals[1..]).is_ok());
    assert_eq!(
        read(&sites(source, &["123"])?),
        Err(Limit::UnavailableOwner)
    );
    let mut invalid_role = locals[1].clone();
    invalid_role.role = "Bad Role".into();
    assert_eq!(read(&[invalid_role]), Err(Limit::InvalidRole));
    let mut partial = locals[1].clone();
    partial.bytes.start += 1;
    assert_eq!(read(&[partial]), Err(Limit::InvalidSpan));
    assert_eq!(
        read(&[locals[1].clone(), locals[1].clone()]),
        Err(Limit::Ambiguous)
    );
    assert_eq!(
        read(&vec![locals[1].clone(); parser::MAX_REGIONS + 1]),
        Err(Limit::Parser(parser::Limit::Regions))
    );
    let broken = "package policy\nfunc F(){x:=}\n";
    assert_eq!(
        index(
            &snapshot(broken)?,
            Path::new(PATH),
            broken,
            CandidateCurrent,
            &[]
        ),
        Err(Limit::UnavailableOwner)
    );
    Ok(())
}

#[test]
fn build_selection_and_excluded_siblings_are_part_of_exact_identity() -> Result<(), String> {
    let mut files = BTreeMap::from([
        ("go.mod".to_owned(), b"module example.org/p\n".to_vec()),
        ("policy_linux.go".to_owned(), SOURCE.as_bytes().to_vec()),
        ("policy_windows.go".to_owned(), SOURCE.as_bytes().to_vec()),
    ]);
    let selected = sites(SOURCE, &["âge >= 18"])?;
    let read = |files: &BTreeMap<String, Vec<u8>>, os: &str| -> Result<Index<'static>, String> {
        let context = crate::config::GoBuildContext {
            goos: os.into(),
            goarch: "amd64".into(),
            tags: Default::default(),
        };
        let snap =
            owner_project::inspect_snapshot(files, Some(&context)).map_err(|e| format!("{e:?}"))?;
        index(
            &snap,
            Path::new("policy_linux.go"),
            SOURCE,
            CandidateCurrent,
            &selected,
        )
        .map_err(|e| format!("{e:?}"))
    };
    let linux = read(&files, "linux")?;
    assert_eq!(
        linux.rows[0].owner.0,
        "go:example.org/p::policy::Eligible@policy_linux.go"
    );
    let android = read(&files, "android")?;
    assert_ne!(linux.key, android.key);
    assert_eq!(linux.rows, android.rows);
    files.insert(
        "policy_windows.go".into(),
        SOURCE.replace("18", "20").into_bytes(),
    );
    let variant = read(&files, "linux")?;
    assert_ne!(linux.key, variant.key);
    assert_eq!(linux.rows, variant.rows);
    Ok(())
}

#[test]
fn unrelated_source_changes_invalidate_the_snapshot_but_preserve_content_ids() -> Result<(), String>
{
    let selected = sites(SOURCE, &["âge >= 18"])?;
    let read = |peer: &str| -> Result<Index<'static>, String> {
        let facts = owner_project::inspect_snapshot(
            &BTreeMap::from([
                ("go.mod".to_owned(), b"module example.org/p\n".to_vec()),
                (PATH.to_owned(), SOURCE.as_bytes().to_vec()),
                ("peer.go".to_owned(), peer.as_bytes().to_vec()),
            ]),
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
        index(&facts, Path::new(PATH), SOURCE, CandidateCurrent, &selected)
            .map_err(|e| format!("{e:?}"))
    };
    let before = read("package policy\nfunc Other(){}\n")?;
    let after = read("package policy\nfunc Different(){}\n")?;
    assert_eq!(before.rows, after.rows);
    assert_ne!(before.key, after.key);
    assert_eq!(
        before.intersecting(&after.key, selected[0].bytes.clone()),
        Err(Limit::StaleSource)
    );
    let mut wrong = change(SOURCE, 4)?;
    wrong.path = "peer.go".into();
    assert_eq!(before.changed(&wrong), Err(Limit::StaleSource));
    Ok(())
}
