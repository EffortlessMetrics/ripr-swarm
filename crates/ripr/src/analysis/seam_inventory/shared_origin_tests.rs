//! #16996: a one-line compound condition and its first operand start at the
//! same byte with the same kind and owner. Both are seams; the shorter keeps
//! the origin-only ID it always had and the enclosing one is keyed by its
//! extent, so the diff probe for the whole condition resolves to a seam.

use super::*;
use crate::domain::ProbeFamily;

fn predicate_seams(seams: &[RepoSeam]) -> Vec<(&str, &str)> {
    seams
        .iter()
        .filter(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .map(|seam| (seam.expression(), seam.id().as_str()))
        .collect()
}

fn id_of<'a>(seams: &'a [RepoSeam], expression: &str) -> Result<&'a RepoSeam, String> {
    seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary && seam.expression() == expression)
        .ok_or_else(|| {
            format!(
                "no predicate seam `{expression}` in {:?}",
                predicate_seams(seams)
            )
        })
}

/// The probe ID `ripr check` mints for a changed line whose predicate is
/// `expression`, re-minted from a seam the way the repair join does.
fn reminted_predicate_id(seam: &RepoSeam) -> String {
    crate::analysis::fingerprint_probe_id(
        "probe",
        &crate::analysis::sanitize_path(seam.file()),
        ProbeFamily::Predicate.as_str(),
        seam.owner(),
        &crate::analysis::normalize_rust_expression(seam.expression()),
        1,
    )
    .0
}

const ONE_LINE: &str = "\
pub fn ok(x: i32, y: i32, f: bool) -> bool {
    if x > 0 && y <= 8 {
        return true;
    }
    if f && x > 1 && y < 3 {
        return f;
    }
    false
}
";

#[test]
fn one_line_compound_condition_keeps_a_seam_beside_its_first_comparison() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[(path.clone(), ONE_LINE)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);

    let first = id_of(&seams, "x > 0")?;
    let whole = id_of(&seams, "x > 0 && y <= 8")?;
    id_of(&seams, "y <= 8")?;
    // Left-nested: the inner `f && x > 1` and the whole condition share the
    // origin of `f`; `f` itself is no predicate shape.
    let inner = id_of(&seams, "f && x > 1")?;
    let nested = id_of(&seams, "f && x > 1 && y < 3")?;

    for (short, long) in [(first, whole), (inner, nested)] {
        if short.byte_offset() != long.byte_offset() {
            return Err(format!(
                "fixture must share an origin: `{}` at {} vs `{}` at {}",
                short.expression(),
                short.byte_offset(),
                long.expression(),
                long.byte_offset()
            ));
        }
        if short.id() == long.id() {
            return Err(format!(
                "same-origin seams need distinct ids: `{}` and `{}` both {}",
                short.expression(),
                long.expression(),
                short.id().as_str()
            ));
        }
        // The most specific seam keeps exactly the origin-only id a seam
        // without a same-origin sibling has, so no existing id moves.
        let origin_only = RepoSeam::new(
            short.file(),
            short.owner(),
            short.kind(),
            short.byte_offset(),
            short.display_line(),
            short.expression(),
            short.required_discriminator().clone(),
            short.expected_sink(),
        );
        if origin_only.id() != short.id() {
            return Err(format!(
                "the shortest same-origin seam `{}` must keep its origin-only id {}, got {}",
                short.expression(),
                origin_only.id().as_str(),
                short.id().as_str()
            ));
        }
    }

    // The diff producer names the whole one-line condition; its probe id
    // must re-mint from an inventory seam (the repair join), and only from
    // the whole condition's seam.
    // `diff_probe_id` over the changed line's parser-canonical expression.
    let probe = crate::analysis::fingerprint_probe_id(
        "probe",
        &crate::analysis::sanitize_path(&path),
        ProbeFamily::Predicate.as_str(),
        whole.owner(),
        &crate::analysis::normalize_rust_expression("x > 0 && y <= 8"),
        1,
    )
    .0;
    let naming = seams
        .iter()
        .filter(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .filter(|seam| reminted_predicate_id(seam) == probe)
        .map(RepoSeam::expression)
        .collect::<Vec<_>>();
    if naming != ["x > 0 && y <= 8"] {
        return Err(format!(
            "probe {probe} must name exactly the whole condition's seam, named {naming:?}"
        ));
    }
    Ok(())
}

/// A chain whose first operand is not itself a predicate shares no origin,
/// so its id stays origin-only, as before #16996.
#[test]
fn chain_without_a_same_origin_sibling_keeps_its_origin_only_id() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn ok(x: i32, f: bool) -> bool {\n    if !f && x > 1 {\n        return true;\n    }\n    false\n}\n";
    let index = index_from_files(&[(path.clone(), source)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
    let chain = id_of(&seams, "!f && x > 1")?;
    let origin_only = RepoSeam::new(
        chain.file(),
        chain.owner(),
        chain.kind(),
        chain.byte_offset(),
        chain.display_line(),
        chain.expression(),
        chain.required_discriminator().clone(),
        chain.expected_sink(),
    );
    if origin_only.id() != chain.id() {
        return Err(format!(
            "a seam sharing no origin must keep its origin-only id {}, got {}",
            origin_only.id().as_str(),
            chain.id().as_str()
        ));
    }
    Ok(())
}

/// The full and the bounded inventory decide same-origin ids from the same
/// per-file seams, so they agree seam for seam, and a CRLF checkout keys the
/// enclosing seam the same as LF (#7203).
#[test]
fn same_origin_ids_agree_across_bounded_path_and_line_endings() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let multi_line = "\
pub fn ok(x: i32, y: i32) -> bool {
    let _pad = 1;
    if x > 0
        && y <= 8
    {
        return true;
    }
    x > 0 && y <= 8
}
";
    let lf_index = index_from_files(&[(path.clone(), multi_line)])?;
    let full = inventory_seams_from_index(std::slice::from_ref(&path), &lf_index);
    let bounded =
        inventory_seams_from_index_bounded(std::slice::from_ref(&path), &lf_index, None)?.seams;
    let ids = |seams: &[RepoSeam]| {
        seams
            .iter()
            .map(|seam| {
                (
                    seam.id().as_str().to_string(),
                    seam.expression().to_string(),
                )
            })
            .collect::<Vec<_>>()
    };
    if ids(&full) != ids(&bounded) {
        return Err(format!(
            "bounded inventory must equal the full one: {:?} vs {:?}",
            ids(&full),
            ids(&bounded)
        ));
    }
    let shared = full
        .iter()
        .filter(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .filter(|seam| {
            full.iter().any(|other| {
                other.kind() == seam.kind()
                    && other.byte_offset() == seam.byte_offset()
                    && other.expression() != seam.expression()
            })
        })
        .count();
    // Two origins (the multi-line `if` and the tail), two seams each.
    if shared != 4 {
        return Err(format!(
            "fixture must hold two shared origins with two seams each, got {shared}: {:?}",
            predicate_seams(&full)
        ));
    }

    let crlf = multi_line.replace('\n', "\r\n");
    let crlf_index = index_from_files(&[(path.clone(), crlf.as_str())])?;
    let crlf_seams = inventory_seams_from_index(std::slice::from_ref(&path), &crlf_index);
    let lf_ids = full
        .iter()
        .map(|seam| seam.id().as_str())
        .collect::<Vec<_>>();
    let crlf_ids = crlf_seams
        .iter()
        .map(|seam| seam.id().as_str())
        .collect::<Vec<_>>();
    if lf_ids != crlf_ids {
        return Err(format!(
            "line-ending spelling must not move same-origin ids: lf {:?} crlf {:?}",
            predicate_seams(&full),
            predicate_seams(&crlf_seams)
        ));
    }
    Ok(())
}

/// A small limit keeps the bounded inventory a prefix of the full one,
/// re-keyed seams included, and its live-seam bound holds when one file
/// carries many shared origins: the key pass builds and drops one seam at a
/// time, so the collector still sees one seam at a time (#4997, #16996).
#[test]
fn small_limit_keeps_the_prefix_and_bound_on_a_file_of_shared_origins() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let mut source = String::new();
    for n in 0..40 {
        source.push_str(&format!(
            "pub fn f{n}(x: i32, y: i32) -> bool {{\n    if x > {n} && y <= {n} {{\n        return true;\n    }}\n    false\n}}\n"
        ));
    }
    let index = index_from_files(&[(path.clone(), source.as_str())])?;
    let full = inventory_seams_from_index(std::slice::from_ref(&path), &index);
    let shared = full
        .iter()
        .filter(|seam| seam.expression().contains("&&"))
        .count();
    if shared != 40 {
        return Err(format!(
            "fixture must hold 40 whole-condition seams, got {shared}"
        ));
    }
    for limit in [1usize, 2, 5] {
        let bounded =
            inventory_seams_from_index_bounded(std::slice::from_ref(&path), &index, Some(limit))?;
        if bounded.peak_retained > limit {
            return Err(format!(
                "limit {limit}: peak retained {} exceeds the limit",
                bounded.peak_retained
            ));
        }
        if bounded.total_unique != full.len() {
            return Err(format!(
                "limit {limit}: total {} differs from the full inventory's {}",
                bounded.total_unique,
                full.len()
            ));
        }
        let prefix = full
            .iter()
            .take(limit)
            .map(|seam| seam.id().as_str())
            .collect::<Vec<_>>();
        let kept = bounded
            .seams
            .iter()
            .map(|seam| seam.id().as_str())
            .collect::<Vec<_>>();
        if kept != prefix {
            return Err(format!(
                "limit {limit}: kept {kept:?}, full prefix {prefix:?}"
            ));
        }
    }
    Ok(())
}
