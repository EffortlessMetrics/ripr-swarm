//! #12940: the second-stage pool check must give the answer the complete
//! relation gives, without resolving owner calls for tests outside the pool.

use super::*;

const PRICING: &str = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
    { if amount >= threshold { amount - 10 } else { amount } }\n\
    pub fn make_quote() -> i32 { 100 }\n";

const LABELS: &str = r#"
pub fn device_labels() -> Vec<&'static str> {
    Vec::new()
}

fn exercise_device_labels() -> Vec<&'static str> {
    device_labels()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_reaches_device_labels() {
        let labels = exercise_device_labels();
        assert!(labels.is_empty());
    }
}
"#;

fn fixture() -> Result<(FixtureIndex, Vec<RepoSeam>), String> {
    let files = [
        (PathBuf::from("src/pricing.rs"), PRICING),
        (PathBuf::from("src/labels.rs"), LABELS),
        (
            PathBuf::from("tests/direct.rs"),
            "#[test] fn boundary() { assert_eq!(discounted_total(100, 100), 90); }\n\
             #[test] fn arithmetic() { assert_eq!(2 + 2, 4); }\n",
        ),
        (
            PathBuf::from("tests/billing.rs"),
            "#[test] fn discounted_total_smoke() { assert_eq!(1, 1); }\n",
        ),
        (
            PathBuf::from("tests/integration.rs"),
            "#[test] fn quote_smoke() { let _ = make_quote(); assert!(true); }\n",
        ),
        (
            PathBuf::from("tests/integration_smoke.rs"),
            "#[test] fn smoke() { let _f = crate::pricing::discounted_total; assert_eq!(1, 1); }\n",
        ),
        (
            PathBuf::from("tests/contract_tests.rs"),
            r#"
#[test]
fn return_value_contract_mentions_empty_output() {
    let note = "device_labels(";
    let return_value = Vec::<&str>::new();
    assert!(!note.is_empty());
    assert!(return_value.is_empty());
}
"#,
        ),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(
        &[
            PathBuf::from("src/pricing.rs"),
            PathBuf::from("src/labels.rs"),
        ],
        &index,
    );
    Ok((index, seams))
}

fn counted(reason: RelationReason) -> bool {
    !reason.is_proximity_only()
}

fn every_reason(_: RelationReason) -> bool {
    true
}

fn complete_answer(
    seam: &RepoSeam,
    context: &CompactGripContext<'_>,
    pool: &BTreeSet<usize>,
    counts: fn(RelationReason) -> bool,
) -> bool {
    // The unscoped relation, filtered here: the pool routes and their
    // package shortcut stay out of their own reference.
    find_related_tests_with_context(seam, context)
        .into_iter()
        .any(|(related, reason)| {
            counts(reason)
                && context
                    .tests
                    .iter()
                    .position(|indexed| std::ptr::eq(indexed, related))
                    .is_some_and(|position| pool.contains(&position))
        })
}

#[test]
fn pool_check_matches_the_complete_relation_for_every_seam_and_pool() -> Result<(), String> {
    let (index, seams) = fixture()?;
    let context = CompactGripContext::new(&index);
    let test_count = context.tests.len();
    if test_count != 7 {
        return Err(format!("fixture should index 7 tests, got {test_count}"));
    }

    // The fixture must realize every counted reason, or agreement below
    // would say nothing about the routes that differ.
    let mut realized = BTreeSet::new();
    for seam in &seams {
        for (_, reason) in find_related_tests_with_context(seam, &context) {
            realized.insert(reason.as_str());
        }
    }
    for reason in [
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
        RelationReason::AssertionTargetAffinity,
        RelationReason::OwnerNamedTest,
        RelationReason::ImportPathAffinity,
        RelationReason::FixtureOwnerAffinity,
    ] {
        if !realized.contains(reason.as_str()) {
            return Err(format!(
                "fixture realizes no {} relation; got {realized:?}",
                reason.as_str()
            ));
        }
    }

    let mut pools = (0..test_count)
        .map(|index| BTreeSet::from([index]))
        .collect::<Vec<_>>();
    pools.push(BTreeSet::new());
    pools.push((0..test_count).collect());
    let mut related = 0usize;
    let mut unrelated = 0usize;
    for counts in [counted as fn(RelationReason) -> bool, every_reason] {
        for pool in &pools {
            // One memo per pool, shared by its seams as a narrowing pass
            // shares it, so later seams of an owner read the kept answer.
            let direct_calls = PoolDirectCalls::default();
            for seam in &seams {
                let expected = complete_answer(seam, &context, pool, counts);
                let actual = relates_to_pool_test(seam, &context, pool, counts, &direct_calls);
                if actual != expected {
                    return Err(format!(
                        "seam {} pool {pool:?}: pool check {actual}, complete relation {expected}",
                        seam.id().as_str()
                    ));
                }
                if expected {
                    related += 1;
                } else {
                    unrelated += 1;
                }
            }
        }
    }
    if related == 0 || unrelated == 0 {
        return Err(format!(
            "both answers must occur: related {related}, unrelated {unrelated}"
        ));
    }
    Ok(())
}

/// The pool tests `matcher` admits for the first seam of `file`, and the
/// same walk without a pool.
type OwnerCallMatcher = fn(
    &mut BTreeMap<usize, RelationReason>,
    &CompactGripContext<'_>,
    Option<&str>,
    &OwnerContext<'_>,
    Option<&BTreeSet<usize>>,
);

fn scoped_walk_admits_only_pool_tests(
    file: &str,
    matcher: OwnerCallMatcher,
    expected: RelationReason,
) -> Result<(), String> {
    let (index, seams) = fixture()?;
    let context = CompactGripContext::new(&index);
    let seam = seams
        .iter()
        .find(|seam| seam.file() == Path::new(file))
        .ok_or_else(|| format!("fixture needs a seam in {file}"))?;
    let owner = OwnerContext::resolve(seam, &context);

    let mut every = BTreeMap::new();
    matcher(&mut every, &context, None, &owner, None);
    let admitted = match every.iter().collect::<Vec<_>>().as_slice() {
        [(index, reason)] if **reason == expected => **index,
        _ => return Err(format!("one {expected:?} test expected, got {every:?}")),
    };

    let mut inside = BTreeMap::new();
    let pool = BTreeSet::from([admitted]);
    matcher(&mut inside, &context, None, &owner, Some(&pool));
    if inside != every {
        return Err(format!("pool {pool:?} admitted {inside:?}, not {every:?}"));
    }
    let others = (0..context.tests.len())
        .filter(|index| *index != admitted)
        .collect::<BTreeSet<_>>();
    let mut outside = BTreeMap::new();
    matcher(&mut outside, &context, None, &owner, Some(&others));
    if !outside.is_empty() {
        return Err(format!("a pool without the caller admitted {outside:?}"));
    }
    Ok(())
}

#[test]
fn direct_owner_call_scope_resolves_only_pool_tests() -> Result<(), String> {
    scoped_walk_admits_only_pool_tests(
        "src/pricing.rs",
        match_direct_owner_call,
        RelationReason::DirectOwnerCall,
    )
}

#[test]
fn helper_owner_call_scope_resolves_only_pool_tests() -> Result<(), String> {
    scoped_walk_admits_only_pool_tests(
        "src/labels.rs",
        match_helper_owner_call,
        RelationReason::HelperOwnerCall,
    )
}

/// A workspace where the crowded assertion ranking truncates only while
/// other tests' owner calls are unresolved. `alphaqty` and `betalimit` are
/// the seam's assertion tokens. Forty tests call the owner and assert
/// `alphaqty`, forty assert `betalimit` without calling it, and the last
/// test asserts `alphaqty` without calling it.
fn crowded_fixture() -> Result<(FixtureIndex, Vec<RepoSeam>), String> {
    let callers = (0..40)
        .map(|n| {
            format!(
                "#[test] fn caller_{n:02}() {{ let alphaqty = graded(1, 1); \
                 assert_eq!(alphaqty, 1); }}\n"
            )
        })
        .collect::<String>();
    let others = (0..40)
        .map(|n| {
            format!(
                "#[test] fn other_{n:02}() {{ let betalimit = 3; assert_eq!(betalimit, 3); }}\n"
            )
        })
        .collect::<String>();
    let files = [
        (
            PathBuf::from("src/grade.rs"),
            "pub fn graded(alphaqty: i32, betalimit: i32) -> i32 \
             { if alphaqty >= betalimit { 1 } else { 0 } }\n",
        ),
        (PathBuf::from("tests/a_callers.rs"), callers.as_str()),
        (PathBuf::from("tests/b_others.rs"), others.as_str()),
        (
            PathBuf::from("tests/zz_pool.rs"),
            "#[test] fn last_reader() { let alphaqty = 1; assert_eq!(alphaqty, 1); }\n",
        ),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/grade.rs")], &index);
    Ok((index, seams))
}

/// The exactness argument's other half: when leaving other tests' owner
/// calls unresolved makes the ranking truncate, the pool-first pass is not
/// the answer and the complete relation decides. Here the complete relation
/// admits the pool test (the forty callers take no ranking slot, so 41
/// tests fit the limit of 64), while the pool-first pass ranks 81 and cuts it.
#[test]
fn pool_check_falls_back_to_the_complete_relation_when_the_ranking_truncates() -> Result<(), String>
{
    let (index, seams) = crowded_fixture()?;
    let context = CompactGripContext::new(&index);
    let limit = crowded_relation_limit(context.tests.len());
    if context.tests.len() != 81 || limit != 64 {
        return Err(format!(
            "fixture should index 81 tests under a limit of 64, got {} and {limit}",
            context.tests.len()
        ));
    }
    let last = context
        .tests
        .iter()
        .position(|indexed| indexed.test.name == "last_reader")
        .ok_or("fixture lost last_reader")?;
    let pool = BTreeSet::from([last]);
    let seam = seams
        .iter()
        .find(|seam| {
            let tokens = assertion_target_tokens(seam);
            tokens.contains("alphaqty") && tokens.contains("betalimit")
        })
        .ok_or_else(|| {
            format!(
                "no seam targets both tokens: {:?}",
                seams
                    .iter()
                    .map(assertion_target_tokens)
                    .collect::<Vec<_>>()
            )
        })?;

    // Complete relation: the pool test is related, by the ranked reason.
    let complete = find_related_tests_in(seam, &context, RelationScope::Pool(&pool, counted));
    match complete.as_slice() {
        [(indexed, RelationReason::AssertionTargetAffinity)]
            if indexed.test.name == "last_reader" => {}
        _ => {
            return Err(format!(
                "complete relation should admit last_reader by assertion affinity, got {:?}",
                complete
                    .iter()
                    .map(|(indexed, reason)| (indexed.test.name.as_str(), reason.as_str()))
                    .collect::<Vec<_>>()
            ));
        }
    }

    // Pool-first pass alone: truncated, and it cut the pool test.
    let direct_calls = PoolDirectCalls::default();
    let (first, exact) = related_tests_in(
        seam,
        &context,
        RelationScope::PoolFirst(&pool, counted, &direct_calls),
    );
    if exact || !first.is_empty() {
        return Err(format!(
            "the pool-first pass should truncate and drop last_reader: exact {exact}, {} related",
            first.len()
        ));
    }

    if !relates_to_pool_test(seam, &context, &pool, counted, &direct_calls) {
        return Err("the pool check must answer from the complete relation".to_string());
    }
    Ok(())
}

/// A two-package workspace: `wscore` owns `discount`, and `app` depends on
/// it. Every test lives in `app`, outside the owner's package.
fn cross_package_fixture() -> Result<(FixtureIndex, Vec<RepoSeam>), String> {
    let files = [
        (
            PathBuf::from("wscore/src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { if price >= 100 { price - 10 } else { price } }\n",
        ),
        (
            PathBuf::from("app/src/lib.rs"),
            "pub fn checkout(price: u32) -> u32 { wscore::discount(price) }\n",
        ),
        (
            PathBuf::from("app/tests/settled.rs"),
            "#[test] fn crate_qualified() { assert_eq!(wscore::discount(100), 90); }\n",
        ),
        (
            PathBuf::from("app/tests/elsewhere.rs"),
            "#[test] fn other_crate() { assert_eq!(pricing::discount(100), 90); }\n\
             #[test] fn unrelated() { assert_eq!(2 + 2, 4); }\n",
        ),
    ];
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let fixture_root = claim_index_fixture_root(stamp)?;
    let manifests = [
        (
            PathBuf::from("Cargo.toml"),
            "[workspace]\nmembers = [\"wscore\", \"app\"]\nresolver = \"2\"\n",
        ),
        (
            PathBuf::from("wscore/Cargo.toml"),
            "[package]\nname = \"wscore\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            PathBuf::from("app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nwscore = { path = \"../wscore\" }\n",
        ),
    ];
    for (path, source) in files.iter().chain(manifests.iter()) {
        let full = fixture_root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::write(full, source).map_err(|error| error.to_string())?;
    }
    // The production index build: the cross-package credit reads the
    // manifests' dependency names, which a hand-assembled index lacks.
    let paths = files
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    let index = crate::analysis::facts::build_index(&fixture_root, &paths)
        .map_err(|error| error.to_string())?;
    let seams = inventory_seams_from_index(&[PathBuf::from("wscore/src/lib.rs")], &index);
    Ok((
        FixtureIndex {
            index,
            _fixture_root: fixture_root,
        },
        seams,
    ))
}

/// #15278 credits a direct call from another package when it settles on the
/// owner. A pool holding only that outside-package test must still relate,
/// so the pool check may not answer from the owner's package alone. A call
/// spelled through another crate, and a test with no call, stay unrelated.
#[test]
fn pool_check_preserves_cross_package_direct_call_identity() -> Result<(), String> {
    let (index, seams) = cross_package_fixture()?;
    let context = CompactGripContext::new(&index);
    let position = |name: &str| {
        context
            .tests
            .iter()
            .position(|indexed| indexed.test.name == name)
            .ok_or_else(|| format!("fixture lost {name}"))
    };
    let settled = position("crate_qualified")?;
    let seam = seams
        .iter()
        .find(|seam| seam.file() == Path::new("wscore/src/lib.rs"))
        .ok_or("fixture needs a seam in wscore")?;
    // The shortcut under test only applies when the owner has a package
    // prefix and the pool test sits outside it.
    let owner_package =
        crate::analysis::test_grip_evidence::related_tests::package_prefix(seam.file());
    let settled_path = &context.tests[settled].path_normalized;
    if owner_package.as_deref() != Some("wscore/") || settled_path.starts_with("wscore/") {
        return Err(format!(
            "owner package {owner_package:?} must be wscore/ and exclude {settled_path}"
        ));
    }

    // The complete relation credits the outside-package test, and only it.
    let complete = find_related_tests_with_context(seam, &context)
        .into_iter()
        .map(|(indexed, reason)| (indexed.test.name.clone(), reason))
        .collect::<Vec<_>>();
    if complete
        != [(
            "crate_qualified".to_string(),
            RelationReason::DirectOwnerCall,
        )]
    {
        return Err(format!(
            "complete relation should credit only the settled cross-package call, got {complete:?}"
        ));
    }

    for name in ["crate_qualified", "other_crate", "unrelated"] {
        let pool = BTreeSet::from([position(name)?]);
        let direct_calls = PoolDirectCalls::default();
        let expected = complete_answer(seam, &context, &pool, counted);
        let actual = relates_to_pool_test(seam, &context, &pool, counted, &direct_calls);
        if actual != expected || expected != (pool.contains(&settled)) {
            return Err(format!(
                "pool {name}: pool check {actual}, complete relation {expected}"
            ));
        }
    }
    Ok(())
}
