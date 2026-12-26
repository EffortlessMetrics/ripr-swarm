#![cfg(not(ripr_lib_test_skip = "analysis::probe_read_trace"))]
use super::*;
use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation};

fn capture<T>(enabled: bool, work: impl FnOnce() -> T) -> Result<(T, Vec<Observation>), String> {
    struct Restore(Option<TestCapture>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CAPTURE.with(|slot| {
                if let Ok(mut capture) = slot.try_borrow_mut() {
                    *capture = self.0.take();
                }
            });
        }
    }
    let restore = Restore(CAPTURE.with(|slot| {
        slot.try_borrow_mut()
            .map(|mut current| {
                current.replace(TestCapture {
                    enabled,
                    rows: Vec::new(),
                })
            })
            .map_err(|error| error.to_string())
    })?);
    let result = work();
    let rows = CAPTURE.with(|slot| {
        let mut current = slot.try_borrow_mut().map_err(|error| error.to_string())?;
        let capture = current.as_mut().ok_or("capture disappeared")?;
        Ok::<_, String>(std::mem::take(&mut capture.rows))
    })?;
    drop(restore);
    Ok((result, rows))
}

fn probe(id: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(id.to_string()),
        location: SourceLocation::new("src/lib.rs", 1, 1),
        owner: None,
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: "total >= 10".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

#[test]
fn scope_is_per_invocation_and_disabled_or_outside_reads_emit_nothing() -> Result<(), String> {
    let (_, disabled) = capture(false, || {
        let scope = Scope::begin(&probe("disabled"));
        universe(Universe::Files);
        scope.finish();
    })?;
    assert!(disabled.is_empty());
    let (_, rows) = capture(true, || {
        file(Path::new("outside.rs"), true);
        let first = Scope::begin(&probe("first"));
        for _ in 0..2 {
            file(Path::new("first.rs"), true);
        }
        first.finish();
        let second = Scope::begin(&probe("second"));
        file(Path::new("missing.rs"), false);
        second.finish();
    })?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].probe_id.as_deref(), Some("first"));
    assert_eq!(rows[1].probe_id.as_deref(), Some("second"));
    assert_eq!(rows[0].reads.len(), 1);
    assert_eq!(rows[0].reads[0].read.kind, Kind::File);
    assert_eq!(rows[0].reads[0].read.subject, "first.rs");
    assert_eq!(rows[0].reads[0].count, 2);
    assert_eq!(rows[0].observed_read_events, 2);
    assert_eq!(rows[1].reads[0].read.kind, Kind::Absent);
    assert_eq!(rows[1].reads[0].count, 1);
    assert_eq!(rows[1].observed_read_events, 1);
    assert!(!rows.iter().any(|row| {
        row.reads
            .iter()
            .any(|read| read.read.subject == "outside.rs")
    }));
    assert!(
        rows.iter()
            .all(|row| row.classification_returned && row.coverage == "unknown" && !row.reusable)
    );
    Ok(())
}

#[test]
fn nested_scope_restores_parent_and_interruption_never_becomes_completion() -> Result<(), String> {
    let token = crate::analysis::cancellation::AnalysisCancellationToken::new();
    let (_, rows) = capture(true, || {
        crate::analysis::cancellation::with_optional_token(Some(&token), || {
            let parent = Scope::begin(&probe("parent"));
            file(Path::new("before.rs"), true);
            let child = Scope::begin(&probe("child"));
            file(Path::new("child.rs"), true);
            child.finish();
            file(Path::new("after.rs"), true);
            token.cancel(crate::analysis::cancellation::AnalysisAbortKind::Cancelled);
            parent.finish();
        });
    })?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].probe_id.as_deref(), Some("child"));
    assert_eq!(rows[1].probe_id.as_deref(), Some("parent"));
    assert_eq!(rows[0].reads.len(), 1);
    assert_eq!(rows[1].reads.len(), 2);
    assert!(rows[1].interrupted);
    assert_eq!(rows[1].analysis_completion, "not_established");
    assert!(!rows[1].reusable);
    Ok(())
}

#[test]
fn scopes_do_not_cross_worker_threads() -> Result<(), String> {
    let handles = ["worker-a", "worker-b"].map(|id| {
        std::thread::spawn(move || {
            capture(true, || {
                let scope = Scope::begin(&probe(id));
                file(Path::new(id), true);
                scope.finish();
            })
        })
    });
    for (handle, expected) in handles.into_iter().zip(["worker-a", "worker-b"]) {
        let (_, rows) = handle
            .join()
            .map_err(|panic| format!("recording worker failed: {panic:?}"))??;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].probe_id.as_deref(), Some(expected));
        assert_eq!(rows[0].reads[0].read.subject, expected);
    }
    Ok(())
}

#[test]
fn abandonment_and_saturation_never_hide_whole_set_reads_or_claim_closure() -> Result<(), String> {
    let (_, rows) = capture(true, || {
        let _abandoned = Scope::begin(&probe("bounded"));
        for index in 0..MAX_READS + 10 {
            file(Path::new(&format!("source-{index}.rs")), true);
        }
        universe(Universe::Tests);
    })?;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert!(!row.classification_returned);
    assert!(row.universe_observed);
    assert_eq!(row.reads.len(), MAX_READS);
    assert_eq!(row.dropped_read_events, 11);
    assert_eq!(row.analysis_completion, "not_established");
    assert_eq!(row.coverage, "unknown");
    assert!(!row.reusable);
    assert_eq!(row.unknown_inputs, UNKNOWN_INPUTS);
    Ok(())
}

#[test]
fn site_tallies_keep_distinct_reads_visible_past_the_detail_cap() -> Result<(), String> {
    let (_, rows) = capture(true, || {
        let scope = Scope::begin(&probe("many"));
        for index in 0..MAX_READS + 36 {
            // Same subject twice: events double, distinct subjects do not.
            for _ in 0..2 {
                file(Path::new(&format!("distinct-{index}.rs")), true);
            }
        }
        scope.finish();
    })?;
    let row = rows.first().ok_or("missing row")?;
    assert_eq!(row.reads.len(), MAX_READS);
    assert_eq!(row.sites.len(), 1);
    let site = &row.sites[0];
    assert_eq!(site.kind, Kind::File);
    assert_eq!(site.events, 2 * (MAX_READS as u64 + 36));
    assert_eq!(site.distinct_subjects, MAX_READS as u64 + 36);
    assert!(!site.distinct_is_lower_bound);
    assert_eq!(row.dropped_site_events, 0);
    Ok(())
}

/// One call per line: each line is its own `Location`, so this reads from
/// 65 distinct calling sites.
fn read_from_sixty_five_sites() {
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
    file(Path::new("site.rs"), true);
}

fn read_from_known_site() {
    file(Path::new("known.rs"), true);
}

#[test]
fn site_cap_drops_new_sites_but_keeps_counting_known_ones() -> Result<(), String> {
    let (_, rows) = capture(true, || {
        let scope = Scope::begin(&probe("sites"));
        read_from_known_site();
        read_from_known_site();
        read_from_sixty_five_sites();
        read_from_known_site();
        scope.finish();
    })?;
    let row = rows.first().ok_or("missing row")?;
    assert_eq!(MAX_READS, 64);
    // The known site plus 63 of the 65 helper sites fill the map; the last two
    // helper sites are new after it is full, so their events are dropped.
    assert_eq!(row.sites.len(), MAX_READS);
    assert_eq!(row.dropped_site_events, 2);
    assert_eq!(row.observed_read_events, 2 + 65 + 1);
    // The known site keeps counting after the cap is reached.
    assert!(row.sites.iter().any(|site| site.events == 3));
    Ok(())
}

#[test]
fn distinct_count_is_a_lower_bound_once_its_memory_bound_is_reached() -> Result<(), String> {
    let (_, rows) = capture(true, || {
        let scope = Scope::begin(&probe("saturated"));
        for index in 0..MAX_DISTINCT + 5 {
            file(Path::new(&format!("s-{index}.rs")), true);
        }
        scope.finish();
    })?;
    let site = rows
        .first()
        .and_then(|row| row.sites.first())
        .ok_or("missing site")?;
    assert_eq!(site.events, MAX_DISTINCT as u64 + 5);
    assert_eq!(site.distinct_subjects, MAX_DISTINCT as u64);
    assert!(site.distinct_is_lower_bound);
    Ok(())
}

#[test]
fn memo_reads_are_recorded_on_hit_and_miss_and_attributed_to_the_caller() -> Result<(), String> {
    use crate::analysis::syntax::run_memo::{self, Product};
    let (_, rows) = capture(true, || {
        let scope = Scope::begin(&probe("memo"));
        // Outside a memo scope nothing is consulted, so nothing is read.
        run_memo::memoize(Product::ExternalDocs, 0, "src", || 1usize);
        let _memo = run_memo::enter();
        for _ in 0..2 {
            // First call computes, second is a warm hit; both consult the entry.
            run_memo::memoize(Product::ExternalDocs, 0, "src", || 1usize);
        }
        run_memo::memoize_many(Product::LocalTestMacros, &["a", "b"], |source| source.len());
        scope.finish();
    })?;
    let row = rows.first().ok_or("missing row")?;
    let memo: Vec<_> = row
        .reads
        .iter()
        .filter(|entry| entry.read.kind == Kind::Memo)
        .collect();
    // One entry read twice, plus two distinct batch entries.
    assert_eq!(memo.len(), 3);
    assert_eq!(memo.iter().map(|entry| entry.count).sum::<u64>(), 4);
    let first = &memo
        .iter()
        .find(|entry| entry.count == 2)
        .ok_or("no repeat")?;
    assert!(first.read.subject.starts_with("external_docs:"));
    assert_eq!(first.read.subject.len(), "external_docs:".len() + 64);
    // The site is the consumer's call, not run_memo's own body.
    assert!(
        memo.iter()
            .all(|entry| Path::new(entry.read.site.file).ends_with("probe_read_trace/tests.rs"))
    );
    assert!(!row.universe_observed);
    Ok(())
}

#[test]
fn nominal_observer_memo_hits_retain_file_and_function_dependencies() -> Result<(), String> {
    use crate::analysis::classify::nominal_observer_trace_decisions;
    let path = Path::new("src/lib.rs");
    let facts = crate::analysis::rust_index::summarize_file(path.to_path_buf(),
        "pub struct Counter; impl Counter { pub fn bump(&mut self) {} }\n#[derive(PartialEq)] pub enum State { Idle, Done }".to_string());
    let mut index = crate::analysis::facts::RustIndex::default();
    index.insert_file(path.to_path_buf(), facts, true);
    let owner = index
        .functions()
        .iter()
        .find(|owner| owner.name == "bump")
        .cloned()
        .ok_or("missing owner")?;
    let (_, rows) = capture(true, || {
        for label in ["cold", "warm"] {
            let scope = Scope::begin(&probe(label));
            assert_eq!(
                nominal_observer_trace_decisions(&owner, "State", &index),
                (true, true)
            );
            scope.finish();
        }
    })?;
    assert_eq!(rows.len(), 2);
    for row in rows {
        for dependency in ["files", "functions"] {
            assert!(
                row.reads
                    .iter()
                    .any(|entry| entry.read.kind == Kind::Universe
                        && entry.read.subject == dependency),
                "cold and warm decisions must declare {dependency}"
            );
        }
        assert!(
            !row.reusable,
            "diagnostic dependencies do not become a sealed reuse ledger"
        );
    }
    Ok(())
}

#[test]
fn wire_bound_omits_whole_details_instead_of_truncating_and_writer_failure_is_fallible()
-> Result<(), String> {
    let (_, rows) = capture(true, || {
        let scope = Scope::begin(&probe("escaped"));
        for index in 0..MAX_READS {
            file(Path::new(&format!("{index}{}", "\"\\".repeat(240))), true);
        }
        scope.finish();
    })?;
    let row = rows.into_iter().next().ok_or("missing escaped row")?;
    let mut wire = Vec::new();
    write_observation(&mut wire, row.clone()).map_err(|error| error.to_string())?;
    assert!(wire.len() <= MAX_ROW_BYTES + PREFIX.len() + 1);
    let value: serde_json::Value =
        serde_json::from_slice(&wire[PREFIX.len()..]).map_err(|error| error.to_string())?;
    assert_eq!(value["read_detail_omitted"], true);
    assert_eq!(value["reads"], serde_json::json!([]));
    // Site totals are not read detail and survive the omission.
    assert_eq!(value["sites"][0]["distinct_subjects"], MAX_READS);
    assert_eq!(value["coverage"], "unknown");
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(
        write_observation(&mut Closed, row.clone())
            .err()
            .map(|error| error.kind()),
        Some(io::ErrorKind::BrokenPipe)
    );
    struct Partial(Vec<u8>);
    impl Write for Partial {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.len() >= PREFIX.len() + 3 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let count = bytes.len().min(PREFIX.len() + 3 - self.0.len());
            self.0.extend_from_slice(&bytes[..count]);
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut partial = Partial(Vec::new());
    assert_eq!(
        write_observation(&mut partial, row)
            .err()
            .map(|error| error.kind()),
        Some(io::ErrorKind::BrokenPipe)
    );
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&partial.0[PREFIX.len()..]) {
        return Err(format!(
            "partial diagnostic unexpectedly parsed as complete JSON: {value}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
mod producer;
