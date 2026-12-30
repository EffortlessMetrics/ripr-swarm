#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::super::{
    CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES, CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES,
    CacheEnvelope, CacheLoad, SHARDED_ENVELOPE_DIGEST_DOMAIN, WorkspaceState,
    classified_seam_cache_encoded_shard_ceiling_from_env, ignore_remove_dir_all,
    integrity_vec_high_water, reset_integrity_vec_high_water, resolve_sharded_cache_file,
    semantic_body_digest,
};
use super::*;
use crate::analysis::seam_classification::{
    ClassifiedSeam, classified_seam_clone_count, reset_classified_seam_clone_count,
};
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::TestGripEvidence;
use crate::domain::{Confidence, StageEvidence, StageState};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn empty_key() -> RepoSeamCacheKey {
    WorkspaceState {
        workspace_root: Path::new("/repo"),
        files: &[],
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key()
}

fn isolated_dir(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ripr-store-{label}-{}-{nanos}", std::process::id()))
}

fn listed_generation_dirs(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
) -> Result<Vec<String>, String> {
    let dir = cache.sharded_entry_dir(key);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        if !entry.file_type().map_err(|err| err.to_string())?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('g') {
            names.push(name.into_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn classified_with_pad(pad: &str) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        PathBuf::from("src/foo.rs"),
        "src/foo.rs::foo",
        SeamKind::PredicateBoundary,
        42,
        10,
        "x > 5".to_string(),
        RequiredDiscriminator::BoundaryValue {
            description: "x > 5".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: StageEvidence::new(StageState::Yes, Confidence::High, pad),
        unresolved_reach_limit: None,
        activate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "activate"),
        propagate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "propagate"),
        observe: StageEvidence::new(StageState::Weak, Confidence::Low, "observe"),
        discriminate: StageEvidence::new(StageState::No, Confidence::Low, "discriminate"),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::Ungripped,
    }
}

fn round_trip(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
) -> Result<(), String> {
    match cache.load_classified_seams(key)? {
        CacheLoad::Hit((loaded, _)) => {
            if loaded.len() != seams.len() {
                return Err(format!(
                    "round-trip count {} != {}",
                    loaded.len(),
                    seams.len()
                ));
            }
            for (actual, expected) in loaded.iter().zip(seams) {
                let actual_bytes = serde_json::to_vec(actual).map_err(|err| err.to_string())?;
                let expected_bytes = serde_json::to_vec(expected).map_err(|err| err.to_string())?;
                if actual_bytes != expected_bytes {
                    return Err("round-trip changed a classified seam".to_string());
                }
            }
            Ok(())
        }
        other => Err(format!("expected classified cache hit, got {other:?}")),
    }
}

#[test]
fn encoded_byte_ceiling_defaults_and_rejects_invalid_env() -> Result<(), String> {
    let default =
        classified_seam_cache_encoded_shard_ceiling_from_env(Err(std::env::VarError::NotPresent))?;
    assert_eq!(default, CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES);
    for value in ["", "0", "not-a-number"] {
        let err = match classified_seam_cache_encoded_shard_ceiling_from_env(Ok(value.to_string()))
        {
            Ok(limit) => {
                return Err(format!(
                    "invalid encoded ceiling {value:?} should fail, got {limit}"
                ));
            }
            Err(err) => err,
        };
        assert!(
            err.contains("RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES"),
            "diagnostic should name env var for {value:?}: {err}"
        );
    }
    Ok(())
}

#[test]
fn borrowed_single_entry_matches_owned_codec_bytes() -> Result<(), String> {
    let key = empty_key();
    let seams = vec![classified_with_pad("tiny")];
    let owned = CacheEnvelope::new_with_fallback(key.clone(), seams.clone(), None, Vec::new());
    let owned_bytes = codec::encode(&owned)?;
    let borrowed = borrowed_cache_envelope(&key, &seams, None, &[]);
    let digest = semantic_body_digest(CACHE_ENVELOPE_DIGEST_DOMAIN, &borrowed)?;
    let mut streamed = Vec::new();
    encode_checksummed_pretty_to_writer(&borrowed, digest, &mut streamed)?;
    assert_eq!(
        streamed, owned_bytes,
        "borrowed streaming encode must stay byte-identical to the owned codec"
    );
    Ok(())
}

#[test]
fn borrowed_shard_matches_owned_codec_bytes() -> Result<(), String> {
    let key = empty_key();
    let seams = vec![classified_with_pad("shard-ident")];
    let owned = super::super::ShardedCacheEnvelope::new(key.clone(), 0, 2, seams.clone());
    let owned_bytes = codec::encode_shard(&owned)?;
    let borrowed = borrowed_shard_envelope(&key, 0, 2, &seams);
    let digest = semantic_body_digest(SHARDED_ENVELOPE_DIGEST_DOMAIN, &borrowed)?;
    let mut streamed = Vec::new();
    encode_checksummed_pretty_to_writer(&borrowed, digest, &mut streamed)?;
    assert_eq!(
        streamed, owned_bytes,
        "borrowed shard streaming encode must stay byte-identical to the owned codec"
    );
    Ok(())
}

/// The owned envelopes write `classified_seams` through the related-test
/// table (#5291). The borrowed writers must use the same serializer, or a
/// stored entry would not decode. Shared related tests make the table
/// representation differ from plain serialization.
#[test]
fn borrowed_writers_match_owned_bytes_with_shared_related_tests() -> Result<(), String> {
    use super::super::related_test_table::tests::{related, seam};
    use crate::domain::RelationReason;
    let a = related("a", RelationReason::SameModule);
    let b = related("b", RelationReason::SameModule);
    let seams = vec![
        seam(1, vec![a.clone(), b.clone()]),
        seam(2, vec![b, a.clone()]),
        seam(3, vec![a]),
    ];
    let key = empty_key();

    let owned = CacheEnvelope::new_with_fallback(key.clone(), seams.clone(), None, Vec::new());
    let owned_bytes = codec::encode(&owned)?;
    let borrowed = borrowed_cache_envelope(&key, &seams, None, &[]);
    let digest = semantic_body_digest(CACHE_ENVELOPE_DIGEST_DOMAIN, &borrowed)?;
    let mut streamed = Vec::new();
    encode_checksummed_pretty_to_writer(&borrowed, digest, &mut streamed)?;
    assert_eq!(
        streamed, owned_bytes,
        "single-entry writer diverged from owned codec"
    );
    assert_eq!(
        checksummed_pretty_len(&borrowed)?,
        owned_bytes.len(),
        "byte planner must count the encoded table representation"
    );

    let owned_shard = super::super::ShardedCacheEnvelope::new(key.clone(), 0, 2, seams.clone());
    let owned_shard_bytes = codec::encode_shard(&owned_shard)?;
    let borrowed_shard = borrowed_shard_envelope(&key, 0, 2, &seams);
    let digest = semantic_body_digest(SHARDED_ENVELOPE_DIGEST_DOMAIN, &borrowed_shard)?;
    let mut streamed = Vec::new();
    encode_checksummed_pretty_to_writer(&borrowed_shard, digest, &mut streamed)?;
    assert_eq!(
        streamed, owned_shard_bytes,
        "shard writer diverged from owned codec"
    );
    assert_eq!(
        checksummed_pretty_len(&borrowed_shard)?,
        owned_shard_bytes.len()
    );
    Ok(())
}

/// #8948 through the production codec: a seam written to the cache and
/// read back carries the same observed values, test file included, as the
/// fresh seam, so output cannot depend on cache temperature.
#[test]
fn codec_round_trip_keeps_observed_value_test_files() -> Result<(), String> {
    use super::super::related_test_table::tests::seam;
    use crate::domain::ValueContext;
    use crate::value_origins::LocatedValueFact as ValueFact;
    let mut fresh = seam(1, Vec::new());
    fresh.evidence.observed_values = ["tests/a.rs", "tests/b.rs"]
        .into_iter()
        .map(|file| ValueFact {
            file: Some(std::path::PathBuf::from(file)),
            line: 12,
            text: "assert_eq!(f(5), 6)".to_owned(),
            value: "5".to_owned(),
            context: ValueContext::FunctionArgument,
        })
        .collect();
    let key = empty_key();
    let envelope = CacheEnvelope::new_with_fallback(key, vec![fresh.clone()], None, Vec::new());
    let bytes = codec::encode(&envelope)?;
    let warm = codec::decode(&bytes)?;
    assert_eq!(
        warm.classified_seams[0].evidence.observed_values,
        fresh.evidence.observed_values
    );
    Ok(())
}

/// The probing search alone, as the planner ran before #5364: the oracle
/// for the modeled plan.
fn probed_shard_ranges(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    record_limit: usize,
    byte_ceiling: usize,
) -> Result<Option<Vec<Range<usize>>>, String> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < seams.len() {
        let max_end = start.saturating_add(record_limit).min(seams.len());
        let Some(end) = largest_fitting_end(
            key,
            seams,
            start,
            max_end,
            ranges.len(),
            seams.len(),
            byte_ceiling,
        )?
        else {
            return Ok(None);
        };
        ranges.push(start..end);
        start = end;
    }
    Ok(Some(ranges))
}

/// Seams whose related tests repeat across seams, sometimes within one
/// seam, and whose tables pass 10 and 100 entries, so later indices are
/// wider than earlier ones. Some seams have no related tests.
fn mixed_seams(count: usize, distinct_tests: usize, seed: u64) -> Vec<ClassifiedSeam> {
    use super::super::related_test_table::tests::{related, seam};
    use crate::domain::RelationReason;
    let mut state = seed;
    let mut next = move |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).unwrap_or(0) % bound.max(1)
    };
    (0..count)
        .map(|line| {
            let tests = (0..next(6))
                .map(|_| {
                    let name = format!("t{}", next(distinct_tests));
                    let reason = if next(4) == 0 {
                        RelationReason::DirectOwnerCall
                    } else {
                        RelationReason::SameModule
                    };
                    related(&name, reason)
                })
                .collect();
            let mut classified = seam(line.saturating_add(1), tests);
            classified.evidence.reach =
                StageEvidence::new(StageState::Yes, Confidence::High, "r".repeat(next(400)));
            classified
        })
        .collect()
}

#[test]
fn modeled_shard_plan_matches_the_probing_search() -> Result<(), String> {
    let key = empty_key();
    PLAN_MODEL_MISMATCHES.with(|count| count.set(0));
    let mut sharded_plans = 0;
    for (count, distinct, seed) in [(40, 3, 1), (180, 150, 2), (300, 40, 3), (64, 1, 4)] {
        let seams = mixed_seams(count, distinct, seed);
        let whole = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, count, &seams))?;
        for divisor in [2, 3, 7, 20] {
            let ceiling = whole / divisor;
            for record_limit in [5, 64, count] {
                let modeled = match plan_shard_ranges(&key, &seams, record_limit, ceiling)? {
                    ShardPlan::Ranges(ranges) => Some(ranges),
                    ShardPlan::Oversized { .. } | ShardPlan::Superseded => None,
                };
                let probed = probed_shard_ranges(&key, &seams, record_limit, ceiling)?;
                assert_eq!(
                    modeled, probed,
                    "{count} seams, {distinct} tests, ceiling {ceiling}, limit {record_limit}"
                );
                if modeled.as_ref().is_some_and(|ranges| ranges.len() > 1) {
                    sharded_plans += 1;
                }
            }
        }
    }
    assert!(sharded_plans > 20, "only {sharded_plans} plans sharded");
    assert_eq!(
        PLAN_MODEL_MISMATCHES.with(std::cell::Cell::get),
        0,
        "the size model disagreed with a real encode"
    );
    Ok(())
}

fn planned_ranges(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    record_limit: usize,
    ceiling: usize,
) -> Result<Option<Vec<Range<usize>>>, String> {
    Ok(
        match plan_shard_ranges(key, seams, record_limit, ceiling)? {
            ShardPlan::Ranges(ranges) => Some(ranges),
            ShardPlan::Oversized { .. } | ShardPlan::Superseded => None,
        },
    )
}

#[test]
fn overlapped_shard_plan_matches_the_serial_plan() -> Result<(), String> {
    let key = empty_key();
    PLAN_MODEL_MISMATCHES.with(|count| count.set(0));
    let mut sharded_plans = 0;
    for (count, distinct, seed) in [(40, 3, 1), (180, 150, 2), (300, 40, 3), (64, 1, 4)] {
        let seams = mixed_seams(count, distinct, seed);
        let whole = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, count, &seams))?;
        for divisor in [1, 2, 3, 7, 20] {
            let ceiling = whole / divisor;
            for record_limit in [5, 64, count] {
                let serial = planned_ranges(&key, &seams, record_limit, ceiling)?;
                let overlapped = with_shard_publish_workers(4, || {
                    planned_ranges(&key, &seams, record_limit, ceiling)
                })?;
                assert_eq!(
                    overlapped, serial,
                    "{count} seams, {distinct} tests, ceiling {ceiling}, limit {record_limit}"
                );
                if serial.as_ref().is_some_and(|ranges| ranges.len() > 1) {
                    sharded_plans += 1;
                }
            }
        }
    }
    assert!(sharded_plans > 20, "only {sharded_plans} plans sharded");
    assert_eq!(PLAN_MODEL_MISMATCHES.with(std::cell::Cell::get), 0);
    Ok(())
}

#[test]
fn overlapped_shard_plan_replans_a_shard_the_encode_rejects() -> Result<(), String> {
    let key = empty_key();
    let seams = mixed_seams(60, 20, 5);
    let whole = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 60, &seams))?;
    let ceiling = whole / 4;
    let expected = planned_ranges(&key, &seams, 60, ceiling)?;
    assert!(expected.as_ref().is_some_and(|ranges| ranges.len() > 2));
    PLAN_MODEL_MISMATCHES.with(|count| count.set(0));
    MODEL_SKEW.with(|skew| skew.set(1));
    let skewed = with_shard_publish_workers(4, || planned_ranges(&key, &seams, 60, ceiling));
    MODEL_SKEW.with(|skew| skew.set(0));
    assert_eq!(skewed?, expected);
    assert_eq!(
        PLAN_MODEL_MISMATCHES.with(std::cell::Cell::get),
        expected.map_or(0, |ranges| ranges.len()),
        "every shard's modeled length must be checked and rejected"
    );
    Ok(())
}

#[test]
fn concurrent_single_entry_probe_agrees_with_the_serial_decision() -> Result<(), String> {
    let key = empty_key();
    let seams = mixed_seams(120, 30, 7);
    let single_len = checksummed_pretty_len(&borrowed_cache_envelope(&key, &seams, None, &[]))?;
    let plan_kind = |plan: PublicationPlan| match plan {
        PublicationPlan::Single => "single".to_string(),
        PublicationPlan::Sharded(ranges) => format!("sharded {ranges:?}"),
        PublicationPlan::SkipOversized { index, .. } => format!("oversized {index:?}"),
    };
    // One record far above the ceiling, mid-store: both planners must
    // name the same oversized record.
    let mut with_oversized_record = mixed_seams(120, 30, 7);
    if let Some(record) = with_oversized_record.get_mut(70) {
        record.evidence.reach =
            StageEvidence::new(StageState::Yes, Confidence::High, "r".repeat(single_len));
    }
    for (seams, ceiling) in [
        (&seams, single_len),
        (&seams, single_len.saturating_sub(1)),
        (&seams, single_len / 3),
        (&seams, single_len.saturating_mul(4)),
        (&seams, 1),
        (&with_oversized_record, single_len / 2),
    ] {
        let serial = plan_publication(&key, seams, None, &[], 120, ceiling)?;
        let concurrent = with_shard_publish_workers(4, || {
            plan_publication(&key, seams, None, &[], 120, ceiling)
        })?;
        assert_eq!(
            plan_kind(concurrent),
            plan_kind(serial),
            "ceiling {ceiling}"
        );
        let blocked = with_shard_publish_workers(4, || {
            with_blocked_shard_spawns(|| plan_publication(&key, seams, None, &[], 120, ceiling))
        })?;
        let again = plan_publication(&key, seams, None, &[], 120, ceiling)?;
        assert_eq!(
            plan_kind(blocked),
            plan_kind(again),
            "blocked, ceiling {ceiling}"
        );
    }
    Ok(())
}

#[test]
fn a_shard_that_lands_exactly_on_the_ceiling_keeps_its_last_seam() -> Result<(), String> {
    let key = empty_key();
    let seams = mixed_seams(30, 10, 6);
    for k in [2, 5, 11] {
        let prefix = seams
            .get(..k)
            .ok_or("the corpus is shorter than the prefix")?;
        let exact = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 30, prefix))?;
        for (ceiling, first_end) in [(exact, k), (exact.saturating_sub(1), k - 1)] {
            PLAN_MODEL_MISMATCHES.with(|count| count.set(0));
            let ShardPlan::Ranges(ranges) = plan_shard_ranges(&key, &seams, 30, ceiling)? else {
                return Err(format!("ceiling {ceiling} should shard"));
            };
            assert_eq!(
                ranges.first(),
                Some(&(0..first_end)),
                "prefix {k}, ceiling {ceiling}"
            );
            assert_eq!(
                Some(ranges),
                probed_shard_ranges(&key, &seams, 30, ceiling)?
            );
            assert_eq!(
                PLAN_MODEL_MISMATCHES.with(std::cell::Cell::get),
                0,
                "prefix {k}, ceiling {ceiling}: the size model disagreed with a real encode"
            );
        }
    }
    Ok(())
}

#[test]
fn a_wrong_size_model_falls_back_to_the_probing_search() -> Result<(), String> {
    let key = empty_key();
    let seams = mixed_seams(60, 20, 5);
    let whole = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 60, &seams))?;
    let ceiling = whole / 4;
    let ShardPlan::Ranges(expected) = plan_shard_ranges(&key, &seams, 60, ceiling)? else {
        return Err("the inventory should shard".to_string());
    };
    PLAN_MODEL_MISMATCHES.with(|count| count.set(0));
    MODEL_SKEW.with(|skew| skew.set(1));
    let skewed = plan_shard_ranges(&key, &seams, 60, ceiling);
    MODEL_SKEW.with(|skew| skew.set(0));
    let ShardPlan::Ranges(skewed) = skewed? else {
        return Err("the skewed plan should still shard".to_string());
    };
    assert_eq!(skewed, expected);
    assert_eq!(
        PLAN_MODEL_MISMATCHES.with(std::cell::Cell::get),
        expected.len(),
        "every shard's modeled length must be checked and rejected"
    );
    Ok(())
}

#[test]
fn below_exactly_and_one_byte_over_the_encoded_ceiling() -> Result<(), String> {
    let dir = isolated_dir("exact-ceiling");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let seams = vec![classified_with_pad("exact")];
    let envelope = borrowed_cache_envelope(&key, &seams, None, &[]);
    let encoded_len = checksummed_pretty_len(&envelope)?;

    let below = cache.store_classified_seams_with_record_and_byte_limits(
        &key,
        &seams,
        None,
        8,
        encoded_len.saturating_add(8),
    )?;
    assert_eq!(below.label, "ok");
    round_trip(&cache, &key, &seams)?;
    let file_len = std::fs::metadata(cache.entry_path(&key))
        .map_err(|err| err.to_string())?
        .len() as usize;
    assert_eq!(file_len, encoded_len);

    let exact = cache.store_classified_seams_with_record_and_byte_limits(
        &key,
        &seams,
        None,
        8,
        encoded_len,
    )?;
    assert_eq!(exact.label, "ok");
    round_trip(&cache, &key, &seams)?;

    let over = cache.store_classified_seams_with_record_and_byte_limits(
        &key,
        &seams,
        None,
        8,
        encoded_len.saturating_sub(1),
    )?;
    assert!(
        over.label
            .starts_with("skipped_oversized_record_index_0_ceiling_"),
        "one-byte-over single record must skip, got {}",
        over.label
    );
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn variable_size_records_force_byte_shards_when_record_count_would_not() -> Result<(), String> {
    let dir = isolated_dir("variable-size");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let seams = vec![
        classified_with_pad("a"),
        classified_with_pad("b"),
        classified_with_pad(&"M".repeat(4000)),
    ];
    let all_len = checksummed_pretty_len(&borrowed_cache_envelope(&key, &seams, None, &[]))?;
    let small_shard = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 3, &seams[..1]))?;
    let medium_shard = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 3, &seams[2..3]))?;
    let ceiling = medium_shard.max(small_shard);
    assert!(
        all_len > ceiling,
        "all-in-one encoding {all_len} must exceed the per-record shard ceiling {ceiling}"
    );
    reset_classified_seam_clone_count();
    reset_integrity_vec_high_water();
    let status =
        cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 8, ceiling)?;
    assert!(
        status.label.starts_with("sharded_ok_seams_3_shards_"),
        "record-count-only packing would keep one entry; got {}",
        status.label
    );
    assert!(
        classified_seam_clone_count() == 0,
        "ordinary publication must not clone classified seams, cloned {}",
        classified_seam_clone_count()
    );
    assert_eq!(
        integrity_vec_high_water(),
        0,
        "ordinary publication must not retain a complete encoded Vec"
    );
    assert!(
        !cache.entry_path(&key).exists(),
        "byte-bounded shards must not leave a competing single entry"
    );
    let mut saw_over_count_pack = false;
    for index in 0..8 {
        let Ok(path) = cache.sharded_shard_path(&key, index) else {
            break;
        };
        let len = std::fs::metadata(&path)
            .map_err(|err| err.to_string())?
            .len() as usize;
        assert!(
            len <= ceiling,
            "shard {index} encoded {} bytes above ceiling {ceiling}",
            len
        );
        saw_over_count_pack = true;
    }
    assert!(saw_over_count_pack, "expected at least one shard file");
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn many_small_records_empty_and_multi_shard_round_trip() -> Result<(), String> {
    let dir = isolated_dir("many-small");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();

    let empty_status =
        cache.store_classified_seams_with_record_and_byte_limits(&key, &[], None, 8, 4096)?;
    assert_eq!(empty_status.label, "ok");
    round_trip(&cache, &key, &[])?;

    let seams: Vec<_> = (0..12)
        .map(|i| classified_with_pad(&format!("r{i}")))
        .collect();
    let one = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 12, &seams[..1]))?;
    let status = cache.store_classified_seams_with_record_and_byte_limits(
        &key,
        &seams,
        None,
        3,
        one.saturating_add(one / 2).max(one.saturating_add(64)),
    )?;
    assert!(
        status.label.contains("shards_"),
        "many small records should shard under a tight ceiling: {}",
        status.label
    );
    round_trip(&cache, &key, &seams)?;
    assert!(
        !cache.entry_path(&key).exists(),
        "replacing a single entry with shards must not leave the preferred single path"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Every `shard-*.json` under the key's sharded dir as (name, bytes), sorted.
fn shard_files(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = Vec::new();
    for generation in listed_generation_dirs(cache, key)? {
        let generation = cache.sharded_entry_dir(key).join(generation);
        for entry in std::fs::read_dir(&generation).map_err(|err| err.to_string())? {
            let path = entry.map_err(|err| err.to_string())?.path();
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with("shard-") {
                files.push((name, std::fs::read(&path).map_err(|err| err.to_string())?));
            }
        }
    }
    files.sort();
    Ok(files)
}

#[test]
fn parallel_shard_publication_writes_the_serial_bytes() -> Result<(), String> {
    let seams: Vec<_> = (0..24)
        .map(|i| classified_with_pad(&format!("p{i}")))
        .collect();
    let key = empty_key();
    let one = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 24, &seams[..1]))?;
    let ceiling = one.saturating_add(one / 2).max(one.saturating_add(64));

    let serial_dir = isolated_dir("shards-serial");
    let parallel_dir = isolated_dir("shards-parallel");
    ignore_remove_dir_all(&serial_dir);
    ignore_remove_dir_all(&parallel_dir);
    let serial = RepoSeamFactCache::at_dir(serial_dir.clone());
    let parallel = RepoSeamFactCache::at_dir(parallel_dir.clone());
    let serial_status = with_shard_publish_workers(1, || {
        serial.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 3, ceiling)
    })?;
    let parallel_status = with_shard_publish_workers(4, || {
        parallel.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 3, ceiling)
    })?;
    let serial_files = shard_files(&serial, &key)?;
    let parallel_files = shard_files(&parallel, &key)?;
    round_trip(&parallel, &key, &seams)?;
    ignore_remove_dir_all(&serial_dir);
    ignore_remove_dir_all(&parallel_dir);

    assert_eq!(serial_status.label, parallel_status.label);
    assert!(
        serial_files.len() > 4,
        "the fixture must exceed the worker count: {}",
        serial_files.len()
    );
    assert_eq!(serial_files, parallel_files);
    Ok(())
}

#[test]
fn parallel_shard_publication_falls_back_to_the_caller_when_no_worker_spawns() -> Result<(), String>
{
    let seams: Vec<_> = (0..24)
        .map(|i| classified_with_pad(&format!("s{i}")))
        .collect();
    let key = empty_key();
    let one = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 24, &seams[..1]))?;
    let ceiling = one.saturating_add(one / 2).max(one.saturating_add(64));
    let dir = isolated_dir("shards-no-spawn");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());

    let status = with_blocked_shard_spawns(|| {
        with_shard_publish_workers(4, || {
            cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 3, ceiling)
        })
    })?;
    let shards = shard_files(&cache, &key)?.len();
    let round_trip_result = round_trip(&cache, &key, &seams);
    ignore_remove_dir_all(&dir);

    assert!(
        status.label.contains("shards_"),
        "the fixture must publish shards: {}",
        status.label
    );
    assert!(shards > 4, "every shard must be written: {shards}");
    round_trip_result
}

#[test]
fn parallel_shard_publication_stops_on_cancellation_without_a_manifest() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisCancellationToken, AnalysisClock, with_token};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    let seams: Vec<_> = (0..24)
        .map(|i| classified_with_pad(&format!("c{i}")))
        .collect();
    let key = empty_key();
    let one = checksummed_pretty_len(&borrowed_shard_envelope(&key, 0, 24, &seams[..1]))?;
    let ceiling = one.saturating_add(one / 2).max(one.saturating_add(64));
    let dir = isolated_dir("shards-cancelled");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    with_shard_publish_workers(4, || {
        cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 3, ceiling)
    })?;
    let prior = listed_generation_dirs(&cache, &key)?;
    round_trip(&cache, &key, &seams)?;

    // The budget expires only once three shard files exist, so the earlier
    // checkpoints pass and only a worker's per-shard checkpoint can notice.
    let started = Instant::now();
    let sharded_dir = cache.sharded_entry_dir(&key);
    let prior_names = prior.clone();
    let tripped = Arc::new(AtomicBool::new(false));
    let clock_tripped = Arc::clone(&tripped);
    let most_written = Arc::new(AtomicUsize::new(0));
    let clock_most = Arc::clone(&most_written);
    let clock: AnalysisClock = Arc::new(move || {
        let written = std::fs::read_dir(&sharded_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|generation| {
                !prior_names.contains(&generation.file_name().to_string_lossy().into_owned())
            })
            .filter_map(|generation| std::fs::read_dir(generation.path()).ok())
            .flat_map(|files| files.flatten())
            .filter(|file| file.file_name().to_string_lossy().starts_with("shard-"))
            .count();
        clock_most.fetch_max(written, Ordering::SeqCst);
        if written >= 3 {
            clock_tripped.store(true, Ordering::SeqCst);
            started + Duration::from_secs(1)
        } else {
            started
        }
    });
    let token = AnalysisCancellationToken::with_budget(started, Duration::from_secs(1), clock);
    let result = with_token(&token, || {
        with_shard_publish_workers(4, || {
            cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 3, ceiling)
        })
    });
    let kept = round_trip(&cache, &key, &seams);
    let leftover = listed_generation_dirs(&cache, &key)?;
    ignore_remove_dir_all(&dir);

    assert!(
        tripped.load(Ordering::SeqCst),
        "the budget must expire mid-publication"
    );
    assert!(
        most_written.load(Ordering::SeqCst) < seams.len() / 2,
        "workers must stop claiming shards once the budget expires: {} written",
        most_written.load(Ordering::SeqCst)
    );
    assert!(
        result
            .as_ref()
            .err()
            .is_some_and(|error| error.starts_with("analysis cancelled:")),
        "a cancelled publication must fail as cancelled: {result:?}"
    );
    assert_eq!(
        leftover, prior,
        "the unpublished generation must be removed and the prior one kept"
    );
    kept?;
    Ok(())
}

#[test]
fn store_high_water_is_independent_of_total_shard_payload() -> Result<(), String> {
    let dir = isolated_dir("high-water");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let pad = "P".repeat(CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES.saturating_add(2048));
    let seams = vec![classified_with_pad(&pad), classified_with_pad("tail")];
    reset_classified_seam_clone_count();
    reset_integrity_vec_high_water();
    let status = cache.store_classified_seams_with_record_and_byte_limits(
        &key,
        &seams,
        None,
        8,
        CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES.saturating_mul(4),
    )?;
    assert_eq!(status.label, "ok");
    let file_len = std::fs::metadata(cache.entry_path(&key))
        .map_err(|err| err.to_string())?
        .len() as usize;
    assert!(
        file_len > CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES,
        "fixture must exceed the IO buffer, got {file_len}"
    );
    assert_eq!(
        classified_seam_clone_count(),
        0,
        "single-entry publication must not clone classified seams, cloned {}",
        classified_seam_clone_count()
    );
    assert_eq!(integrity_vec_high_water(), 0);
    assert!(store_io_high_water() > 0);
    assert!(store_io_high_water() <= CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES);
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn oversized_record_skips_without_claiming_a_populated_cache() -> Result<(), String> {
    let dir = isolated_dir("oversized");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let seams = vec![classified_with_pad(&"Z".repeat(2048))];
    let status =
        cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 8, 64)?;
    assert!(
        status
            .label
            .starts_with("skipped_oversized_record_index_0_ceiling_64"),
        "got {}",
        status.label
    );
    assert!(
        !cache.entry_path(&key).exists(),
        "skipped oversized store must not publish a single entry"
    );
    assert!(
        !cache.sharded_manifest_path(&key).exists(),
        "skipped oversized store must not publish a shard generation"
    );
    match cache.load_classified_seams(&key)? {
        CacheLoad::Miss => {}
        other => return Err(format!("skipped store must remain a miss, got {other:?}")),
    }
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn failed_replacement_keeps_the_previous_valid_generation() -> Result<(), String> {
    let dir = isolated_dir("replace-fail");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let first = vec![
        classified_with_pad("first-a"),
        classified_with_pad("first-b"),
    ];
    cache.store_classified_seams_with_record_and_byte_limits(&key, &first, None, 1, 1_000_000)?;
    round_trip(&cache, &key, &first)?;
    let generations_before = listed_generation_dirs(&cache, &key)?;
    assert_eq!(
        generations_before.len(),
        1,
        "first publication should leave one generation dir: {generations_before:?}"
    );
    fail_after_writing_shards(1);
    let second = vec![
        classified_with_pad("second-a"),
        classified_with_pad("second-b"),
        classified_with_pad("second-c"),
    ];
    let err = match cache
        .store_classified_seams_with_record_and_byte_limits(&key, &second, None, 1, 1_000_000)
    {
        Ok(status) => {
            return Err(format!(
                "injected replacement failure should not succeed: {}",
                status.label
            ));
        }
        Err(err) => err,
    };
    assert!(
        err.contains("injected"),
        "replacement failure should keep the injected diagnostic: {err}"
    );
    assert_eq!(
        listed_generation_dirs(&cache, &key)?,
        generations_before,
        "failed publication must not leave an extra generation directory"
    );
    round_trip(&cache, &key, &first)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn injected_fill_failure_does_not_admit_a_partial_generation() -> Result<(), String> {
    let dir = isolated_dir("fill-fail");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let first = vec![classified_with_pad("keep")];
    cache.store_classified_seams_with_record_and_byte_limits(&key, &first, None, 8, 1_000_000)?;
    fail_next_streamed_fill();
    let err = match cache.store_classified_seams_with_record_and_byte_limits(
        &key,
        &[classified_with_pad("new")],
        None,
        8,
        1_000_000,
    ) {
        Ok(status) => {
            return Err(format!(
                "injected fill failure succeeded as {}",
                status.label
            ));
        }
        Err(err) => err,
    };
    assert!(
        err.contains("injected classified cache fill failure"),
        "fill failure should name the injected error: {err}"
    );
    round_trip(&cache, &key, &first)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn failed_sharded_replace_restores_the_previous_single_entry() -> Result<(), String> {
    let dir = isolated_dir("park-restore");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let first = vec![classified_with_pad("keep-single")];
    cache.store_classified_seams_with_record_and_byte_limits(&key, &first, None, 8, 1_000_000)?;
    assert!(
        cache.entry_path(&key).exists(),
        "fixture must start as a preferred single entry"
    );
    fail_after_parking_single_entry();
    let second: Vec<_> = (0..6)
        .map(|i| classified_with_pad(&format!("next-{i}")))
        .collect();
    let err = match cache
        .store_classified_seams_with_record_and_byte_limits(&key, &second, None, 2, 1_000_000)
    {
        Ok(status) => {
            return Err(format!(
                "injected park failure should not succeed: {}",
                status.label
            ));
        }
        Err(err) => err,
    };
    assert!(
        err.contains("after parking the single entry"),
        "park failure should keep the injected diagnostic: {err}"
    );
    assert!(
        cache.entry_path(&key).exists(),
        "failed sharded replace must restore the previous single entry"
    );
    assert!(
        listed_generation_dirs(&cache, &key)?.is_empty(),
        "failed sharded replace must not leave an unpublished generation"
    );
    round_trip(&cache, &key, &first)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn parked_restore_does_not_replace_a_newer_single_entry() -> Result<(), String> {
    let dir = isolated_dir("park-noreplace-single");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let original = dir.join("entry.json");
    let manifest = dir.join("manifest.json");
    std::fs::write(&original, b"old-single").map_err(|err| err.to_string())?;
    let parked = ParkedSingleEntry::park(original.clone(), manifest, "1")?
        .ok_or_else(|| "expected a parked single entry".to_string())?;
    std::fs::write(&original, b"concurrent-single").map_err(|err| err.to_string())?;
    drop(parked);
    let body = std::fs::read(&original).map_err(|err| err.to_string())?;
    assert_eq!(
        body, b"concurrent-single",
        "rollback must not replace a single entry published after parking"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn parked_restore_does_not_hide_a_newer_sharded_manifest() -> Result<(), String> {
    let dir = isolated_dir("park-noreplace-manifest");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let original = dir.join("entry.json");
    let manifest = dir.join("manifest.json");
    std::fs::write(&original, b"old-single").map_err(|err| err.to_string())?;
    let parked = ParkedSingleEntry::park(original.clone(), manifest.clone(), "1")?
        .ok_or_else(|| "expected a parked single entry".to_string())?;
    std::fs::write(&manifest, b"newer-manifest").map_err(|err| err.to_string())?;
    drop(parked);
    assert!(
        !original.exists(),
        "rollback must not restore a single entry over a newer sharded manifest"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn parked_restore_keeps_a_stale_leftover_manifest_from_blocking_restore() -> Result<(), String> {
    let dir = isolated_dir("park-leftover-manifest");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let original = dir.join("entry.json");
    let manifest = dir.join("manifest.json");
    std::fs::write(&original, b"newer-single").map_err(|err| err.to_string())?;
    std::fs::write(&manifest, b"stale-leftover-manifest").map_err(|err| err.to_string())?;
    let parked = ParkedSingleEntry::park(original.clone(), manifest.clone(), "1")?
        .ok_or_else(|| "expected a parked single entry".to_string())?;
    drop(parked);
    let body = std::fs::read(&original).map_err(|err| err.to_string())?;
    assert_eq!(
        body, b"newer-single",
        "an unchanged leftover sharded manifest must not block restoring the parked single entry"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

fn sharded_fixture(
    label: &str,
    count: usize,
) -> Result<
    (
        PathBuf,
        RepoSeamFactCache,
        RepoSeamCacheKey,
        Vec<ClassifiedSeam>,
    ),
    String,
> {
    let dir = isolated_dir(label);
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let seams: Vec<_> = (0..count)
        .map(|i| classified_with_pad(&format!("{label}-{i}")))
        .collect();
    Ok((dir, cache, key, seams))
}

#[test]
fn oversized_record_skip_names_the_record_its_size_and_the_remedy() -> Result<(), String> {
    let (dir, cache, key, _) = sharded_fixture("oversized-advisory", 0)?;
    let seams = vec![classified_with_pad(&"x".repeat(4096))];
    let status =
        cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 8, 1_024)?;
    assert_eq!(
        status.label,
        "skipped_oversized_record_index_0_ceiling_1024"
    );
    let advisory = status
        .advisory
        .ok_or_else(|| "an oversized skip must carry an advisory".to_string())?;
    assert!(advisory.contains("seam record 0"), "{advisory}");
    assert!(
        advisory.contains("above the 1024-byte ceiling"),
        "{advisory}"
    );
    assert!(
        advisory.contains("RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES"),
        "{advisory}"
    );
    let size: usize = advisory
        .split("encodes to ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| format!("advisory must state the encoded size: {advisory}"))?;
    assert!(
        size > 4096,
        "size must be the real encoded record size: {size}"
    );
    // The advised value must actually restore warm runs.
    let retried =
        cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 8, size)?;
    assert!(retried.advisory.is_none(), "{retried:?}");
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn oversized_metadata_skip_names_metadata_not_a_record() -> Result<(), String> {
    let (dir, cache, key, _) = sharded_fixture("oversized-metadata", 0)?;
    let status = cache.store_classified_seams_with_record_and_byte_limits(&key, &[], None, 8, 8)?;
    assert_eq!(status.label, "skipped_oversized_metadata_ceiling_8");
    let advisory = status
        .advisory
        .ok_or_else(|| "an oversized skip must carry an advisory".to_string())?;
    assert!(advisory.contains("the cache metadata"), "{advisory}");
    assert!(!advisory.contains("seam record"), "{advisory}");
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn older_single_entry_restored_after_a_sharded_commit_never_hides_it() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("late-restore", 6)?;
    let older = vec![classified_with_pad("older-single")];
    cache.store_classified_seams_with_record_and_byte_limits(&key, &older, None, 8, 1_000_000)?;
    let stale_single = std::fs::read(cache.entry_path(&key)).map_err(|err| err.to_string())?;
    let entry = cache.entry_path(&key);
    // A competing writer rolls back after this commit and restores its parked entry.
    after_next_manifest_commit(Box::new(move || {
        if let Ok(file) = std::fs::File::create(&entry) {
            use std::io::Write;
            let mut file = file;
            let _ = file.write_all(&stale_single);
            let _ = file
                .set_modified(std::time::SystemTime::now() - std::time::Duration::from_hours(1));
        }
    }));
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    assert!(
        !cache.entry_path(&key).exists(),
        "a restored older single entry must not survive a newer sharded commit"
    );
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn publication_skips_while_another_writer_holds_the_key_lock() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("publication-lock", 6)?;
    LOCK_WAIT_OVERRIDE.with(|wait| wait.set(Some(std::time::Duration::from_millis(50))));
    std::fs::create_dir_all(&cache.sharded_dir).map_err(|err| err.to_string())?;
    let stem = key.filename();
    let stem = stem.strip_suffix(".json").unwrap_or(stem.as_str());
    let lock_path = cache.sharded_dir.join(format!("{stem}.lock"));
    let holder = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|err| err.to_string())?;
    holder
        .try_lock()
        .map_err(|err| format!("fixture must take the key lock: {err:?}"))?;
    let busy = cache
        .store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    assert_eq!(busy.label, PUBLICATION_BUSY_LABEL);
    assert!(
        busy.advisory.is_none(),
        "another writer is publishing this key, so no next step is owed"
    );
    assert!(
        !cache.sharded_manifest_path(&key).exists() && !cache.entry_path(&key).exists(),
        "a skipped publication must not mutate the cache"
    );
    holder.unlock().map_err(|err| err.to_string())?;
    // The lock file stays behind; an unlocked leftover must not block a writer.
    assert!(lock_path.exists());
    let stored = cache
        .store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    assert_ne!(stored.label, PUBLICATION_BUSY_LABEL);
    round_trip(&cache, &key, &seams)?;
    LOCK_WAIT_OVERRIDE.with(|wait| wait.set(None));
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn publication_skips_a_competing_publisher_inside_the_commit_window() -> Result<(), String> {
    // Writer B publishes the same key from inside writer A's sharded
    // commit window (via the after-commit hook, while A still holds
    // the key lock): B must see Busy and mutate nothing, and A must
    // complete with its own seams intact.
    let (dir, cache, key, seams) = sharded_fixture("publication-race", 6)?;
    LOCK_WAIT_OVERRIDE.with(|wait| wait.set(Some(std::time::Duration::from_millis(50))));
    let cache = std::rc::Rc::new(cache);
    let cache_b = std::rc::Rc::clone(&cache);
    let key_b = key.clone();
    let rival = vec![classified_with_pad("rival-publisher")];
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen_b = std::rc::Rc::clone(&seen);
    after_next_manifest_commit(Box::new(move || {
        let status = cache_b
            .store_classified_seams_with_record_and_byte_limits(&key_b, &rival, None, 2, 1_000_000);
        *seen_b.borrow_mut() = Some(status.map(|status| status.label));
    }));
    let stored = cache
        .store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    assert_ne!(stored.label, PUBLICATION_BUSY_LABEL);
    let seen_label = seen.borrow().clone().transpose()?;
    assert_eq!(
        seen_label.as_deref(),
        Some(PUBLICATION_BUSY_LABEL),
        "the competing publish must have run inside the commit window and seen Busy"
    );
    round_trip(&cache, &key, &seams)?;
    LOCK_WAIT_OVERRIDE.with(|wait| wait.set(None));
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn single_entry_published_after_a_sharded_commit_is_kept() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("newer-single", 6)?;
    let newer = vec![classified_with_pad("newer-single")];
    let entry = cache.entry_path(&key);
    let bytes = {
        let scratch = RepoSeamFactCache::at_dir(isolated_dir("newer-single-scratch"));
        scratch
            .store_classified_seams_with_record_and_byte_limits(&key, &newer, None, 8, 1_000_000)?;
        std::fs::read(scratch.entry_path(&key)).map_err(|err| err.to_string())?
    };
    // A competing single publication lands after this writer's manifest commit.
    after_next_manifest_commit(Box::new(move || {
        if let Some(parent) = entry.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&entry, bytes);
        // The kernel's coarse file clock can land just behind `started_at`; pin it.
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&entry) {
            let _ =
                file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5));
        }
    }));
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    assert!(
        cache.entry_path(&key).exists(),
        "a single entry published after the commit is newer and must stay"
    );
    round_trip(&cache, &key, &newer)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn orphan_generations_are_swept_only_when_old_and_unreferenced() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("orphan-sweep", 6)?;
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    let sharded = cache.sharded_entry_dir(&key);
    let live = listed_generation_dirs(&cache, &key)?;
    assert_eq!(
        live.len(),
        1,
        "fixture must publish one generation: {live:?}"
    );
    // A writer terminated mid-write leaves a generation no manifest names.
    let orphan = sharded.join("g99-1-0");
    std::fs::create_dir_all(&orphan).map_err(|err| err.to_string())?;
    std::fs::write(orphan.join("shard-00000.json"), b"partial").map_err(|err| err.to_string())?;
    let now = std::time::SystemTime::now();
    assert_eq!(
        sweep_orphan_generations(&sharded, now, ORPHAN_GENERATION_GRACE),
        0,
        "a young orphan may belong to a writer still running"
    );
    assert!(orphan.exists());
    let later = now + std::time::Duration::from_hours(2);
    assert_eq!(
        sweep_orphan_generations(&sharded, later, ORPHAN_GENERATION_GRACE),
        1
    );
    assert!(
        !orphan.exists(),
        "an old unreferenced generation must be removed"
    );
    assert_eq!(listed_generation_dirs(&cache, &key)?, live);
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn sharded_publication_sweeps_an_old_orphan_generation() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("orphan-wired", 6)?;
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    let sharded = cache.sharded_entry_dir(&key);
    let old = sharded.join("g98-1-0");
    let young = sharded.join("g99-1-0");
    for orphan in [&old, &young] {
        std::fs::create_dir_all(orphan).map_err(|err| err.to_string())?;
        std::fs::write(orphan.join("shard-00000.json"), b"partial")
            .map_err(|err| err.to_string())?;
    }
    std::fs::File::open(&old)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_hours(2))
        })
        .map_err(|err| err.to_string())?;
    let next: Vec<_> = (0..6)
        .map(|i| classified_with_pad(&format!("wired-{i}")))
        .collect();
    cache.store_classified_seams_with_record_and_byte_limits(&key, &next, None, 2, 1_000_000)?;
    assert!(!old.exists(), "publication must sweep an old orphan");
    assert!(young.exists(), "a young orphan may belong to a live writer");
    round_trip(&cache, &key, &next)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn orphan_sweep_does_nothing_without_a_valid_manifest() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("orphan-sweep-doubt", 6)?;
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    let sharded = cache.sharded_entry_dir(&key);
    let orphan = sharded.join("g99-1-0");
    std::fs::create_dir_all(&orphan).map_err(|err| err.to_string())?;
    let manifest = sharded.join("manifest.json");
    let mut bytes = std::fs::read(&manifest).map_err(|err| err.to_string())?;
    bytes.push(b'x');
    std::fs::write(&manifest, bytes).map_err(|err| err.to_string())?;
    let later = std::time::SystemTime::now() + std::time::Duration::from_hours(2);
    assert_eq!(
        sweep_orphan_generations(&sharded, later, std::time::Duration::ZERO),
        0
    );
    assert!(
        orphan.exists(),
        "an unreadable manifest must keep every generation"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn replaced_generation_cleanup_only_deletes_files_inside_generation_directories()
-> Result<(), String> {
    let dir = isolated_dir("cleanup-scope");
    ignore_remove_dir_all(&dir);
    let generation = dir.join("g1-1-0");
    std::fs::create_dir_all(&generation).map_err(|err| err.to_string())?;
    std::fs::write(generation.join("shard-00000.json"), b"old").map_err(|err| err.to_string())?;
    for sibling in ["gfoo.json", "manifest.json"] {
        std::fs::write(dir.join(sibling), b"keep").map_err(|err| err.to_string())?;
    }
    let refs = ["g1-1-0/shard-00000.json", "gfoo.json", "manifest.json"]
        .iter()
        .enumerate()
        .map(|(index, file)| ShardedCacheShardRef {
            index,
            file: (*file).to_string(),
            seams: 1,
        })
        .collect();
    let previous = ShardedCacheManifest::new(empty_key(), 3, 3, refs, None, Vec::new());
    remove_replaced_generation_files(&dir, &previous, "2-2-0");
    assert!(
        !generation.join("shard-00000.json").exists(),
        "a replaced generation file is removed"
    );
    for sibling in ["gfoo.json", "manifest.json"] {
        assert!(
            dir.join(sibling).exists(),
            "{sibling} is outside any g*/ directory"
        );
    }
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn replaced_generation_cleanup_does_not_follow_a_symlinked_generation_directory()
-> Result<(), String> {
    let dir = isolated_dir("cleanup-symlink");
    ignore_remove_dir_all(&dir);
    let outside = isolated_dir("cleanup-symlink-outside");
    ignore_remove_dir_all(&outside);
    let real = dir.join("g1-1-0");
    std::fs::create_dir_all(&real).map_err(|err| err.to_string())?;
    std::fs::write(real.join("shard-00000.json"), b"old").map_err(|err| err.to_string())?;
    std::fs::create_dir_all(&outside).map_err(|err| err.to_string())?;
    std::fs::write(outside.join("victim.json"), b"must survive").map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&outside, dir.join("g2-2-0")).map_err(|err| err.to_string())?;
    let refs = ["g1-1-0/shard-00000.json", "g2-2-0/victim.json"]
        .iter()
        .enumerate()
        .map(|(index, file)| ShardedCacheShardRef {
            index,
            file: (*file).to_string(),
            seams: 1,
        })
        .collect();
    let previous = ShardedCacheManifest::new(empty_key(), 2, 2, refs, None, Vec::new());
    remove_replaced_generation_files(&dir, &previous, "3-3-0");
    assert!(
        !real.join("shard-00000.json").exists(),
        "a file in a real generation directory is still removed"
    );
    assert!(
        outside.join("victim.json").exists(),
        "a file reached through a symlinked generation directory must survive"
    );
    ignore_remove_dir_all(&dir);
    ignore_remove_dir_all(&outside);
    Ok(())
}

#[cfg(unix)]
#[test]
fn replaced_generation_cleanup_does_not_follow_a_symlinked_entry_directory() -> Result<(), String> {
    let base = isolated_dir("cleanup-symlink-root");
    ignore_remove_dir_all(&base);
    let outside = base.join("outside");
    std::fs::create_dir_all(outside.join("g1-1-0")).map_err(|err| err.to_string())?;
    std::fs::write(outside.join("g1-1-0/victim.json"), b"must survive")
        .map_err(|err| err.to_string())?;
    let entry = base.join("entry");
    std::os::unix::fs::symlink(&outside, &entry).map_err(|err| err.to_string())?;
    let refs = vec![ShardedCacheShardRef {
        index: 0,
        file: "g1-1-0/victim.json".to_string(),
        seams: 1,
    }];
    let previous = ShardedCacheManifest::new(empty_key(), 2, 1, refs, None, Vec::new());
    remove_replaced_generation_files(&entry, &previous, "3-3-0");
    assert!(
        outside.join("g1-1-0/victim.json").exists(),
        "a symlinked entry directory must not be a delete root"
    );
    ignore_remove_dir_all(&base);
    Ok(())
}

#[test]
fn symlink_guard_rejects_parent_and_root_components() {
    let root = Path::new("/cache/sharded");
    assert!(!has_no_symlinked_ancestor(root, &root.join("g1/../x.json")));
    assert!(!has_no_symlinked_ancestor(root, &root.join("g1/..")));
    assert!(!has_no_symlinked_ancestor(
        root,
        Path::new("/elsewhere/x.json")
    ));
}

#[test]
fn tampered_previous_manifest_never_deletes_the_live_manifest() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("tampered-manifest", 6)?;
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    let manifest = cache.sharded_manifest_path(&key);
    let text = std::fs::read_to_string(&manifest).map_err(|err| err.to_string())?;
    let marker = "shard-00000.json";
    let start = text
        .find(marker)
        .and_then(|end| text[..end].rfind('"'))
        .ok_or_else(|| "fixture manifest must list a first shard".to_string())?;
    let end = text.find(marker).map_or(start, |at| at + marker.len());
    // A path inside a `g*/` directory passes the deletion-scope guard, so only
    // the integrity check on the previous manifest can protect this file.
    let victim = cache
        .sharded_entry_dir(&key)
        .join("gzz")
        .join("victim.json");
    std::fs::create_dir_all(victim.parent().ok_or("victim parent")?)
        .map_err(|err| err.to_string())?;
    std::fs::write(&victim, b"must survive").map_err(|err| err.to_string())?;
    let tampered = format!("{}\"gzz/victim.json{}", &text[..start], &text[end..]);
    std::fs::write(&manifest, tampered).map_err(|err| err.to_string())?;
    let next: Vec<_> = (0..6)
        .map(|i| classified_with_pad(&format!("after-tamper-{i}")))
        .collect();
    cache.store_classified_seams_with_record_and_byte_limits(&key, &next, None, 2, 1_000_000)?;
    assert!(manifest.exists(), "the new manifest must survive");
    assert!(
        victim.exists(),
        "a file named only by a tampered previous manifest must not be deleted"
    );
    round_trip(&cache, &key, &next)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cancellation_before_manifest_preserves_the_prior_generation() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
    let dir = isolated_dir("cancel");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_key();
    let first = vec![classified_with_pad("warm-a"), classified_with_pad("warm-b")];
    cache.store_classified_seams_with_record_and_byte_limits(&key, &first, None, 1, 1_000_000)?;
    let generations_before = listed_generation_dirs(&cache, &key)?;
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    let err = with_token(&token, || {
        cache.store_classified_seams_with_record_and_byte_limits(
            &key,
            &[
                classified_with_pad("cancelled-a"),
                classified_with_pad("cancelled-b"),
            ],
            None,
            1,
            1_000_000,
        )
    });
    match err {
        Ok(status) => {
            return Err(format!(
                "cancelled store should not succeed: {}",
                status.label
            ));
        }
        Err(err) => assert!(
            err.contains("analysis cancelled"),
            "cancellation should be named: {err}"
        ),
    }
    assert_eq!(
        listed_generation_dirs(&cache, &key)?,
        generations_before,
        "cancelled publication must not leave an extra generation directory"
    );
    round_trip(&cache, &key, &first)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn publication_ids_stay_unique_across_concurrent_calls() -> Result<(), String> {
    let handles: Vec<_> = (0..32)
        .map(|_| std::thread::spawn(publication_id))
        .collect();
    let mut ids = Vec::with_capacity(handles.len());
    for handle in handles {
        let id = handle
            .join()
            .map_err(|_join| "publication_id thread did not finish".to_string())?;
        ids.push(id);
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    if unique.len() != ids.len() {
        return Err(format!(
            "same-process concurrent publication ids collided: {ids:?}"
        ));
    }
    Ok(())
}

#[test]
fn size_probe_stops_once_the_encoded_ceiling_is_exceeded() -> Result<(), String> {
    let key = empty_key();
    let seams: Vec<_> = (0..80)
        .map(|i| classified_with_pad(&format!("n{i}")))
        .collect();
    let all = borrowed_cache_envelope(&key, &seams, None, &[]);
    let all_len = checksummed_pretty_len(&all)?;
    let ceiling = (all_len / 8).max(64);
    assert!(
        all_len > ceiling.saturating_mul(2),
        "fixture must be well above the probe ceiling: all={all_len} ceiling={ceiling}"
    );
    PLAN_ENCODE_HIGH_WATER.with(|water| water.set(0));
    assert!(
        !checksummed_pretty_fits(&all, ceiling)?,
        "full payload {all_len} must not fit under {ceiling}"
    );
    let probe = plan_encode_high_water();
    assert!(
        probe > ceiling,
        "the stopping write may overshoot by one serde chunk, got {probe} ceiling {ceiling}"
    );
    assert!(
        probe < all_len,
        "size probe must stop before serializing the full payload: probe={probe} all={all_len}"
    );

    let dir = isolated_dir("bounded-probe");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let status = cache
        .store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 100_000, ceiling)?;
    assert!(
        status.label.contains("shards_"),
        "a 100k record cap must still split on the byte ceiling: {}",
        status.label
    );
    round_trip(&cache, &key, &seams)?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn sharded_cache_paths_reject_drive_prefix_and_parent_components() -> Result<(), String> {
    let dir = Path::new("/tmp/ripr-classified-cache");
    let ok = resolve_sharded_cache_file(dir, "g1-2-3/shard-00000.json")?;
    assert!(
        ok.ends_with("g1-2-3/shard-00000.json") || ok.ends_with("g1-2-3\\shard-00000.json"),
        "expected a cache-relative generation path, got {}",
        ok.display()
    );
    for unsafe_name in [
        "",
        "..",
        "../x",
        "g1/../x",
        "C:evil.json",
        "g1/C:x",
        "g1\\x",
    ] {
        let err = resolve_sharded_cache_file(dir, unsafe_name)
            .err()
            .ok_or_else(|| {
                format!("unsafe sharded cache file {unsafe_name:?} should be rejected")
            })?;
        assert!(
            err.contains("unsafe") || err.contains("empty"),
            "unexpected diagnostic for {unsafe_name:?}: {err}"
        );
    }
    Ok(())
}

/// A previous manifest can name files outside its own generation, or files the
/// new generation reuses. Neither is a replaced generation file.
#[test]
fn replaced_generation_cleanup_keeps_reused_and_foreign_files() -> Result<(), String> {
    let dir = isolated_dir("cleanup-reused");
    ignore_remove_dir_all(&dir);
    let files = [
        "g1-1-0/shard-00000.json",
        "g2-2-0/shard-00000.json",
        "notes/shard-00000.json",
    ];
    for file in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().ok_or("fixture path has a parent")?)
            .map_err(|err| err.to_string())?;
        std::fs::write(path, b"shard").map_err(|err| err.to_string())?;
    }
    let refs = files
        .iter()
        .enumerate()
        .map(|(index, file)| ShardedCacheShardRef {
            index,
            file: (*file).to_string(),
            seams: 1,
        })
        .collect();
    let previous = ShardedCacheManifest::new(empty_key(), 3, 3, refs, None, Vec::new());
    remove_replaced_generation_files(&dir, &previous, "2-2-0");
    let present = files.map(|file| dir.join(file).exists());
    let emptied_directory_left = dir.join("g1-1-0").exists();
    ignore_remove_dir_all(&dir);
    assert_eq!(present, [false, true, true]);
    assert!(
        !emptied_directory_left,
        "the replaced generation's empty directory goes with it"
    );
    Ok(())
}

/// The sweep owns generation directories only. A link with a generation's name
/// is not one, however old it is.
#[cfg(unix)]
#[test]
fn orphan_sweep_leaves_a_link_named_like_a_generation() -> Result<(), String> {
    let (dir, cache, key, seams) = sharded_fixture("orphan-link", 6)?;
    cache.store_classified_seams_with_record_and_byte_limits(&key, &seams, None, 2, 1_000_000)?;
    let sharded = cache.sharded_entry_dir(&key);
    let target = dir.join("elsewhere");
    std::fs::create_dir_all(&target).map_err(|err| err.to_string())?;
    let link = sharded.join("g99-1-0");
    std::os::unix::fs::symlink(&target, &link).map_err(|err| err.to_string())?;
    let later = std::time::SystemTime::now() + std::time::Duration::from_hours(2);
    let removed = sweep_orphan_generations(&sharded, later, ORPHAN_GENERATION_GRACE);
    let link_kept = std::fs::symlink_metadata(&link).is_ok();
    ignore_remove_dir_all(&dir);
    assert_eq!(removed, 0);
    assert!(link_kept);
    Ok(())
}
