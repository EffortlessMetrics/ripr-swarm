#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::output::gate::candidate_from_guidance_item;
use serde_json::{Value, json};

/// The id a card of `owner` carries for the boundary `threshold`.
fn minted(owner: &str) -> Result<String, String> {
    // `src/a.rs::clip` with `10 (equality boundary)`, as `ripr gate check`
    // wrote it on 2026-12-31. Any other owner's id follows from it.
    gap_id_under_owner(
        "gap:465d204a0dcf0924",
        "src/a.rs::clip",
        "10 (equality boundary)",
        owner,
    )
    .ok_or_else(|| "the recorded id no longer follows from its card".to_string())
}

fn candidate(owner: &str) -> Result<GateCandidate, String> {
    let (file, _) = owner.split_once("::").ok_or("an owner names its file")?;
    let card = json!({
        "id": format!("ripr-review-{owner}"),
        "seam_id": owner,
        "canonical_gap_id": minted(owner)?,
        "kind": "predicate_boundary",
        "owner": owner,
        "missing_discriminator": "10 (equality boundary)",
        "grip_class": "weakly_gripped",
        "seam": {"file": file, "line": 7, "expression": "distance > 10"},
        "placement": {"path": file, "line": 7},
    });
    Ok(candidate_from_guidance_item("comments", &card, false))
}

fn entry(owner: &str) -> Result<Value, String> {
    Ok(json!({
        "changed_owner": owner,
        "path": owner.split_once("::").map(|(file, _)| file),
        "identity": {"canonical_gap_id": minted(owner)?},
    }))
}

fn root_with(label: &str, files: &[(&str, &str)]) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!("ripr-moved-file-{label}-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    for (file, text) in files {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())?;
    }
    Ok(root)
}

fn followed(
    label: &str,
    files: &[(&str, &str)],
    entries: &[&str],
    owners: &[&str],
) -> Result<Vec<Option<String>>, String> {
    let root = root_with(label, files)?;
    let entries = entries
        .iter()
        .map(|owner| entry(owner))
        .collect::<Result<Vec<_>, _>>()?;
    let baseline = super::super::baseline_index_from_value(&json!({ "entries": entries }));
    let candidates = owners
        .iter()
        .map(|owner| candidate(owner))
        .collect::<Result<Vec<_>, _>>()?;
    let matches = vec![BaselineMatch::New(NewGap::Unlisted); candidates.len()];
    let matches = follow_moved_files(&candidates, &baseline, matches, &root);
    let _ = std::fs::remove_dir_all(&root);
    Ok(matches
        .iter()
        .map(|matched| matched.moved_from_gap_id().map(str::to_string))
        .collect())
}

const CLIP: &str = "pub fn clip(distance: usize) -> usize { distance }\n";

#[test]
fn a_gap_is_followed_only_when_its_old_file_lost_the_function() -> Result<(), String> {
    let old = Some(minted("src/a.rs::clip")?);
    for (label, left_behind, expected) in [
        ("re-export", "pub use crate::b::clip;\n", old),
        ("copy", CLIP, None),
    ] {
        let files = [("src/a.rs", left_behind), ("src/b.rs", CLIP)];
        let got = followed(label, &files, &["src/a.rs::clip"], &["src/b.rs::clip"])?;
        assert_eq!(got, vec![expected], "{label}");
    }
    let deleted = followed(
        "deleted",
        &[("src/b.rs", CLIP)],
        &["src/a.rs::clip"],
        &["src/b.rs::clip"],
    )?;
    assert_eq!(deleted, vec![Some(minted("src/a.rs::clip")?)]);
    Ok(())
}

#[test]
fn one_entry_follows_one_gap_and_only_its_own_function() -> Result<(), String> {
    let files = [("src/b.rs", CLIP), ("src/c.rs", CLIP)];
    let owners = ["src/b.rs::clip", "src/c.rs::clip"];
    assert_eq!(
        followed("two-files", &files, &["src/a.rs::clip"], &owners)?,
        vec![None, None]
    );
    assert_eq!(
        followed("renamed", &files, &["src/a.rs::cut"], &owners[..1])?,
        vec![None]
    );
    Ok(())
}

#[test]
fn an_id_the_card_does_not_reproduce_is_never_respelled() {
    let owner = "src/a.rs::clip";
    for (id, missing) in [
        ("gap:0000000000000000", "10 (equality boundary)"),
        ("gap:465d204a0dcf0924", "11 (equality boundary)"),
    ] {
        assert_eq!(
            gap_id_under_owner(id, owner, missing, "src/b.rs::clip"),
            None
        );
    }
}
