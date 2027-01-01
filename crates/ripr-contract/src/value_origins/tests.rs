use super::*;
fn context(receipts: Vec<OriginReceipt>) -> ValueOrigins {
    let mut context = ValueOrigins::default();
    for receipt in receipts {
        context.insert_receipt(receipt);
    }
    context
}
fn probe() -> Probe {
    Probe {
        before_condition: None,
        id: domain::ProbeId("p".into()),
        location: domain::SourceLocation::new("src/lib.rs", 3, 1),
        owner: None,
        family: domain::ProbeFamily::Predicate,
        delta: domain::DeltaKind::Control,
        before: None,
        after: None,
        expression: "x > 5".into(),
        expected_sinks: vec![],
        required_oracles: vec![],
    }
}
fn values() -> Vec<domain::ValueFact> {
    [10, 11]
        .map(|n| domain::ValueFact {
            line: 4,
            text: format!("price({n})"),
            value: n.to_string(),
            context: ValueContext::FunctionArgument,
        })
        .to_vec()
}
fn held(list: Vec<Option<PathBuf>>) -> ValueFiles {
    ValueFiles::new(list).unwrap_or(ValueFiles {
        paths: Vec::new(),
        by_value: Vec::new(),
        expanded: OnceLock::new(),
    })
}
fn receipt(file: &str) -> OriginReceipt {
    OriginReceipt {
        probe: probe(),
        values: ValuesDigest::of(&values()),
        files: held(vec![Some(file.into()), None]),
    }
}
// Check receipt matching independently of a Finding fixture's narration.
fn lookup<'a>(
    ctx: &'a ValueOrigins,
    p: &Probe,
    v: &[domain::ValueFact],
) -> Option<&'a [Option<PathBuf>]> {
    ctx.files_for(p, v)
}
#[test]
fn clones_keep_occurrences_and_unknown_origins() {
    let ctx = context(vec![receipt("tests/a.py"), receipt("tests/a.py")]);
    assert_eq!(
        lookup(&ctx, &probe(), &values()),
        Some([Some(PathBuf::from("tests/a.py")), None].as_slice())
    );
}
#[test]
fn conflicts_are_sticky_under_every_order_and_repeated_receipts() {
    for order in [["a", "b", "a"], ["a", "a", "b"], ["b", "a", "a"]] {
        let mut ctx = ValueOrigins::default();
        for file in order {
            ctx.extend(context(vec![receipt(file)]));
        }
        assert!(lookup(&ctx, &probe(), &values()).is_none());
    }
}
#[test]
fn changed_payload_order_or_full_probe_invalidates_receipt() {
    let ctx = context(vec![receipt("tests/a.py")]);
    let mut v = values();
    v[0].text.push('!');
    assert!(lookup(&ctx, &probe(), &v).is_none());
    v = values();
    v.reverse();
    assert!(lookup(&ctx, &probe(), &v).is_none());
    let mut p = probe();
    p.expression.push('!');
    assert!(lookup(&ctx, &p, &values()).is_none());
}
#[test]
fn every_value_field_and_field_boundary_is_bound() {
    // The receipt keeps a digest, not a copy (#18035): each field, and where
    // one field ends and the next begins, must still change the identity.
    let ctx = context(vec![receipt("tests/a.py")]);
    assert!(lookup(&ctx, &probe(), &values()).is_some());
    let edits: [fn(&mut domain::ValueFact); 4] = [
        |fact| fact.line += 1,
        |fact| fact.value.push('0'),
        |fact| fact.context = ValueContext::AssertionArgument,
        // Move one byte across the text/value boundary: same concatenation.
        |fact| {
            let moved = fact.text.pop().unwrap_or_default();
            fact.value.insert(0, moved);
        },
    ];
    for edit in edits {
        let mut v = values();
        edit(&mut v[1]);
        assert!(lookup(&ctx, &probe(), &v).is_none());
    }
    let mut longer = values();
    longer.push(values()[0].clone());
    assert!(lookup(&ctx, &probe(), &longer).is_none());
    assert!(lookup(&ctx, &probe(), &values()[..1]).is_none());
}
#[test]
fn malformed_occurrence_count_and_same_location_probe_collision_fail_closed() {
    let mut malformed = receipt("tests/a.py");
    malformed.files = held(vec![Some("tests/a.py".into())]);
    let ctx = context(vec![malformed]);
    assert!(lookup(&ctx, &probe(), &values()).is_none());
    let mut other = receipt("tests/b.py");
    other.probe.expression = "different expression under the same short ID".into();
    let ctx = context(vec![receipt("tests/a.py"), other]);
    assert_eq!(
        lookup(&ctx, &probe(), &values()).map(|f| f[0].as_deref()),
        Some(Some(Path::new("tests/a.py")))
    );
}
#[test]
fn rebase_moves_probe_and_origin_together() {
    let mut ctx = context(vec![receipt("tests/a.py")]);
    ctx.rebase(|p| Path::new("repo").join(p));
    let mut p = probe();
    p.location.file = PathBuf::from("repo/src/lib.rs");
    assert_eq!(
        lookup(&ctx, &p, &values()).map(|files| files[0].as_deref()),
        Some(Some(Path::new("repo/tests/a.py")))
    );
    assert!(lookup(&ctx, &probe(), &values()).is_none());
}
#[test]
fn rebind_probe_follows_a_renamed_probe_and_drops_the_old_one() {
    let mut ctx = context(vec![receipt("tests/a.py")]);
    let before = probe();
    let mut after = probe();
    after.id = domain::ProbeId("p.2".into());
    ctx.rebind_probe(&before, &after);
    assert_eq!(
        lookup(&ctx, &after, &values()).map(|files| files[0].as_deref()),
        Some(Some(Path::new("tests/a.py")))
    );
    assert!(lookup(&ctx, &before, &values()).is_none());
}

fn finding(values: Vec<domain::ValueFact>) -> domain::Finding {
    let stage =
        || domain::StageEvidence::new(domain::StageState::Yes, domain::Confidence::Medium, "s");
    domain::Finding {
        analysis_scope: domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "finding:price".into(),
        canonical_gap: None,
        probe: probe(),
        class: domain::ExposureClass::WeaklyExposed,
        ripr: domain::RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: domain::RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 0.5,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: domain::ActivationEvidence {
            observed_values: values,
            missing_discriminators: Vec::new(),
        },
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

fn files(names: &[Option<&str>]) -> Vec<Option<PathBuf>> {
    names.iter().map(|name| name.map(PathBuf::from)).collect()
}

#[test]
fn a_recorded_finding_reads_back_its_files_in_value_order() {
    let subject = finding(values());
    let mut ctx = ValueOrigins::default();
    assert_eq!(ctx.files(&subject), None);
    ctx.record(&subject, files(&[Some("tests/a.rs"), None]));
    assert_eq!(
        ctx.files(&subject),
        Some(files(&[Some("tests/a.rs"), None]).as_slice())
    );
}

#[test]
fn origins_are_recorded_only_when_there_is_one_per_observed_value() {
    let subject = finding(values());
    for wrong in [
        files(&[]),
        files(&[Some("tests/a.rs")]),
        files(&[Some("tests/a.rs"), None, None]),
    ] {
        assert_eq!(ValueOrigins::prepare(&subject, wrong.clone()), None);
        let mut ctx = ValueOrigins::default();
        ctx.record(&subject, wrong);
        assert_eq!(ctx, ValueOrigins::default());
    }
    // A finding with no observed values has nothing to locate.
    let bare = finding(Vec::new());
    assert_eq!(ValueOrigins::prepare(&bare, Vec::new()), None);
    let prepared = ValueOrigins::prepare(&subject, files(&[None, Some("tests/b.rs")]));
    assert_eq!(
        prepared.map(|receipt| receipt.files),
        Some(held(files(&[None, Some("tests/b.rs")])))
    );
}

#[test]
fn extending_keeps_receipts_from_both_contexts() {
    let here = finding(values());
    let mut there = finding(values());
    there.probe.location = domain::SourceLocation::new("src/other.rs", 9, 1);
    let mut left = ValueOrigins::default();
    left.record(&here, files(&[Some("tests/a.rs"), None]));
    let mut right = ValueOrigins::default();
    right.record(&there, files(&[None, Some("tests/b.rs")]));
    left.extend(right);
    assert_eq!(
        left.files(&here),
        Some(files(&[Some("tests/a.rs"), None]).as_slice())
    );
    assert_eq!(
        left.files(&there),
        Some(files(&[None, Some("tests/b.rs")]).as_slice())
    );
}

#[test]
fn located_evidence_splits_into_public_facts_and_ordered_origins() {
    let located = LocatedActivationEvidence {
        observed_values: values()
            .into_iter()
            .zip([Some("tests/a.rs"), None])
            .map(|(fact, file)| LocatedValueFact {
                file: file.map(PathBuf::from),
                ..LocatedValueFact::from(fact)
            })
            .collect(),
        missing_discriminators: vec![domain::MissingDiscriminatorFact {
            value: "x == 5".into(),
            reason: "boundary".into(),
            flow_sink: None,
            drafted_boundary: None,
            shape: domain::DiscriminatorShape::Boundary,
        }],
    };
    let (public, origins) = located.clone().into_public();
    assert_eq!(public.observed_values, values());
    assert_eq!(
        public.missing_discriminators,
        located.missing_discriminators
    );
    assert_eq!(origins, files(&[Some("tests/a.rs"), None]));
    // A public fact carries no origin, so converting it back invents none.
    assert_eq!(LocatedValueFact::from(values()[0].clone()).file, None);
}

#[test]
fn each_distinct_file_is_held_once_and_reads_back_per_value() {
    let list: Vec<Option<PathBuf>> = ["a", "b", "a", "a"]
        .map(|name| Some(PathBuf::from(name)))
        .into_iter()
        .chain([None, Some("b".into())])
        .collect();
    let kept = held(list.clone());
    assert_eq!(kept.paths, ["a", "b"].map(PathBuf::from));
    assert_eq!(kept.as_slice(), list);
    assert_eq!(kept.len(), list.len());
}
#[test]
fn equality_and_rebase_follow_the_files_not_how_they_are_held() {
    let read = held(vec![Some("a".into()), Some("b".into())]);
    let unread = read.clone();
    assert_eq!(read.as_slice().len(), 2);
    assert_eq!(read, unread);
    assert_ne!(read, held(vec![Some("b".into()), Some("a".into())]));
    assert_ne!(read, held(vec![Some("a".into()), None]));
    assert_ne!(read, held(vec![Some("a".into())]));

    // Two paths that rebase to one leave two entries that name one file, and
    // a list read before the rebase is not served after it.
    let mut merged = read;
    merged.rebase(|_| PathBuf::from("c"));
    let once = held(vec![Some("c".into()), Some("c".into())]);
    assert_ne!(merged.paths, once.paths);
    assert_eq!(merged, once);
    assert_eq!(merged.as_slice(), once.as_slice());
}
#[test]
fn a_public_value_list_keeps_no_spare_capacity() {
    let located: Vec<LocatedValueFact> = (0..1000)
        .map(|line| LocatedValueFact {
            file: Some("a".into()),
            line,
            text: String::new(),
            value: String::new(),
            context: ValueContext::FunctionArgument,
        })
        .collect();
    let (public, files) = LocatedActivationEvidence {
        observed_values: located,
        missing_discriminators: vec![],
    }
    .into_public();
    assert_eq!(public.observed_values.len(), files.len());
    assert_eq!(
        public.observed_values.capacity(),
        public.observed_values.len()
    );
}
/// `Path` equality skips repeated separators, so only the raw spelling shows
/// whether a recorded path was swapped for another one.
fn spellings(files: &[Option<PathBuf>]) -> Vec<Option<&std::ffi::OsStr>> {
    files
        .iter()
        .map(|file| file.as_deref().map(Path::as_os_str))
        .collect()
}
#[test]
fn two_spellings_of_one_path_read_back_as_recorded() {
    let (plain, doubled) = ("tests/a.rs", "tests//a.rs");
    assert_eq!(Path::new(plain), Path::new(doubled));
    for (first, second) in [(plain, doubled), (doubled, plain)] {
        let recorded = files(&[Some(first), None, Some(second), Some(first)]);
        let mut kept = held(recorded.clone());
        assert_eq!(spellings(kept.as_slice()), spellings(&recorded));
        // The identical path is still held once.
        assert_eq!(kept.paths.len(), 2);
        // Receipts still agree by path, not by spelling.
        assert_eq!(
            kept,
            held(files(&[Some(plain), None, Some(plain), Some(plain)]))
        );

        // A rebase sees each spelling, so it may send them to different files.
        let rebase = |path: &Path| {
            PathBuf::from(if path.as_os_str() == doubled {
                "doubled.rs"
            } else {
                "plain.rs"
            })
        };
        kept.rebase(rebase);
        let moved: Vec<_> = recorded
            .iter()
            .map(|file| file.as_deref().map(rebase))
            .collect();
        assert_eq!(spellings(kept.as_slice()), spellings(&moved));
    }
}
#[test]
fn leading_files_agree_with_the_full_list_without_building_it() {
    let subject = finding(values());
    let mut ctx = ValueOrigins::default();
    assert_eq!(ctx.leading_files(&subject, 2), None);
    ctx.record(&subject, files(&[Some("tests/a.rs"), None]));

    let first = Some(Path::new("tests/a.rs"));
    assert_eq!(ctx.leading_files(&subject, 0), Some(vec![]));
    assert_eq!(ctx.leading_files(&subject, 1), Some(vec![first]));
    assert_eq!(ctx.leading_files(&subject, 9), Some(vec![first, None]));
    let built = |ctx: &ValueOrigins| {
        ctx.0
            .values()
            .flatten()
            .filter(|receipt| receipt.files.expanded.get().is_some())
            .count()
    };
    assert_eq!(built(&ctx), 0);
    assert_eq!(ctx.files(&subject).map(<[_]>::len), Some(2));
    assert_eq!(built(&ctx), 1);

    // A receipt that disagrees past the asked-for entries still refuses.
    ctx.record(&subject, files(&[Some("tests/a.rs"), Some("tests/b.rs")]));
    assert_eq!(ctx.leading_files(&subject, 1), None);
    assert_eq!(ctx.files(&subject), None);
}
