mod assertion_call_kind;
mod associated_import_affinity;
mod boolean_owner_pin;
mod boundary_input_limit;
mod enclosing_arm;
mod framework_snapshot;
mod module_extraction;
pub(super) mod panic_marker;
mod pool_relation;
mod predicate_boundary_pairing;
mod rebound_assertion_macro;
mod shared_execution_context;
mod unread_owner_result_field;
mod unselected_arm;
mod warm_entrypoint;
mod whole_value_field_pin;

use super::related_tests::context::*;
use super::related_tests::*;
use super::*;
use crate::analysis::facts::{FunctionSourceRole, WorkspaceRootAuthority, build_index};
use crate::analysis::repair_route::{
    RepairRouteState, RepairTargetSelection, is_safe_for_repair_packet, repair_packet_eligibility,
};
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::analysis::seam_classification::{ClassifiedSeam, classify_seam};
use crate::analysis::seam_inventory::inventory_seams_from_index;
use crate::analysis::seams::{ExpectedSink, RequiredDiscriminator, SeamGripClass};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink as symlink_file;
#[cfg(windows)]
use std::os::windows::fs::symlink_file;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[test]
fn suffixed_decimal_arguments_preserve_whole_literal_boundaries() {
    for (literal, expected) in [
        ("100i32", "100"),
        ("-100i32", "-100"),
        ("1_00u64", "1_00"),
        ("0usize", "0"),
    ] {
        assert_eq!(scalar_values(literal), [expected], "{literal}");
    }
    for expression in [
        "100i32 as i8",
        "100i32.abs()",
        "100i32..101i32",
        "100i32 + 1",
        "value100i32",
        "1e2f64",
        "0x64u8",
        "-100u32",
    ] {
        assert!(scalar_values(expression).is_empty(), "{expression}");
    }
}

fn index_from_files(files: &[(PathBuf, &str)]) -> Result<FixtureIndex, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    index_from_files_at_stamp(files, stamp)
}

pub(super) fn claim_index_fixture_root(stamp: u128) -> Result<AuthorityFixtureRoot, String> {
    static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let id = NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-3410-memory-{}-{stamp}-{id}",
            std::process::id()
        ));
        match fs::create_dir(&root) {
            Ok(()) => return Ok(AuthorityFixtureRoot(root)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("claim index fixture {}: {error}", root.display())),
        }
    }
    Err("could not claim a unique index fixture root after 32 attempts".to_string())
}

fn index_from_files_at_stamp(
    files: &[(PathBuf, &str)],
    stamp: u128,
) -> Result<FixtureIndex, String> {
    let adapter = RaRustSyntaxAdapter;
    let mut index = RustIndex::default();
    for (path, source) in files {
        let facts = adapter.summarize_file(path, source)?;
        index.extend_tests(facts.tests.iter().cloned());
        index.extend_functions(facts.functions.iter().cloned());
        index.insert_file_only(path.clone(), facts);
    }
    let fixture_root = claim_index_fixture_root(stamp)?;
    fs::write(
        fixture_root.join("Cargo.toml"),
        "[package]\nname = \"memory-fixture\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    for (path, source) in files {
        let full = fixture_root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::write(full, source).map_err(|error| error.to_string())?;
    }
    index.workspace_authority = Some(WorkspaceRootAuthority::from_sources(
        &fixture_root,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path, facts.data().source.as_ref())),
    ));
    crate::analysis::facts::compose_fixture_source_roles(&mut index, &fixture_root);
    Ok(FixtureIndex {
        index,
        _fixture_root: fixture_root,
    })
}

pub(super) struct AuthorityFixtureRoot(PathBuf);

impl std::ops::Deref for AuthorityFixtureRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for AuthorityFixtureRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct FixtureIndex {
    index: RustIndex,
    _fixture_root: AuthorityFixtureRoot,
}

impl std::ops::Deref for FixtureIndex {
    type Target = RustIndex;

    fn deref(&self) -> &Self::Target {
        &self.index
    }
}

impl std::ops::DerefMut for FixtureIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.index
    }
}

fn authority_fixture_root(label: &str) -> Result<AuthorityFixtureRoot, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-3410-{label}-{stamp}"));
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn score(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 1 } else { 0 } }\n#[cfg(test)]\nmod tests { #[test] fn score_boundary() { assert_eq!(super::score(1, 1), 1); } }\n",
    )
    .map_err(|error| error.to_string())?;
    Ok(AuthorityFixtureRoot(root))
}

fn authority_fixture_target(root: &Path) -> Result<(RustIndex, RepoSeam, String), String> {
    let file = PathBuf::from("src/lib.rs");
    let index = build_index(root, std::slice::from_ref(&file))?;
    let seam = inventory_seams_from_index(std::slice::from_ref(&file), &index)
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected fixture predicate seam".to_string())?;
    Ok((
        index,
        seam,
        fs::read_to_string(root.join(file)).map_err(|error| error.to_string())?,
    ))
}

/// Resolve one test target through a fresh evidence context, as the
/// production seam loop does; fresh so each call sees the index as mutated.
fn target_for_index(
    index: &RustIndex,
    seam: &RepoSeam,
    test: &TestSummary,
    relation: RelationReason,
) -> Option<TestTargetEvidence> {
    let context = CompactGripContext::new(index);
    test_target_evidence(&context, seam, test, relation)
}

fn fixture_thread_panic(label: &str, payload: Box<dyn std::any::Any + Send>) -> String {
    let detail = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("non-string panic payload");
    format!("{label} index fixture thread panicked: {detail}")
}

#[test]
fn simultaneous_same_stamp_indexes_keep_distinct_live_target_authority() -> Result<(), String> {
    let file = PathBuf::from("src/lib.rs");
    let source = "pub fn score(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 1 } else { 0 } }\n#[cfg(test)]\nmod tests { #[test] fn score_boundary() { assert_eq!(super::score(1, 1), 1); } }\n";
    let files = [(file.clone(), source)];
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (first, second) = std::thread::scope(|scope| {
        let first_barrier = Arc::clone(&barrier);
        let second_barrier = Arc::clone(&barrier);
        let files_ref = &files;
        let first_thread = scope.spawn(move || {
            let _ = first_barrier.wait();
            index_from_files_at_stamp(files_ref, 4377)
        });
        let second_thread = scope.spawn(move || {
            let _ = second_barrier.wait();
            index_from_files_at_stamp(files_ref, 4377)
        });
        let first = first_thread
            .join()
            .map_err(|payload| fixture_thread_panic("first", payload))??;
        let second = second_thread
            .join()
            .map_err(|payload| fixture_thread_panic("second", payload))??;
        Ok::<(FixtureIndex, FixtureIndex), String>((first, second))
    })?;

    let first_root = first._fixture_root.0.clone();
    let second_root = second._fixture_root.0.clone();
    if first_root == second_root {
        return Err(format!(
            "same-stamp index fixtures shared one root: {}",
            first_root.display()
        ));
    }
    let indexed_target = |fixture: &FixtureIndex| -> Result<TestTargetEvidence, String> {
        let seam = inventory_seams_from_index(std::slice::from_ref(&file), fixture)
            .into_iter()
            .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "fixture lost its predicate seam".to_string())?;
        let test = fixture
            .tests()
            .iter()
            .find(|test| test.name == "score_boundary")
            .ok_or_else(|| "fixture lost its indexed test".to_string())?;
        target_for_index(fixture, &seam, test, RelationReason::DirectOwnerCall)
            .ok_or_else(|| "live fixture lost its current indexed target".to_string())
    };
    let first_target = indexed_target(&first)?;
    let second_target = indexed_target(&second)?;
    if first_target.symbol_id() != second_target.symbol_id() {
        return Err("identical indexed fixtures disagreed on the test symbol".to_string());
    }
    let expected_digest = crate::analysis::facts::source_digest(source.as_bytes());
    let second_digest = second
        .workspace_authority
        .as_ref()
        .and_then(|authority| authority.files.get(&file))
        .map(|authority| authority.source_digest.as_str())
        .ok_or_else(|| "second fixture lost its indexed source digest".to_string())?;
    if second_digest != expected_digest {
        return Err(format!(
            "second fixture digest changed: expected {expected_digest}, got {second_digest}"
        ));
    }

    drop(first);
    let current_source = fs::read_to_string(second_root.join(&file))
        .map_err(|error| format!("peer cleanup removed the surviving fixture: {error}"))?;
    if current_source != source {
        return Err("peer cleanup changed the surviving fixture source".to_string());
    }
    let surviving_target = indexed_target(&second)?;
    if surviving_target.symbol_id() != second_target.symbol_id() {
        return Err("peer cleanup changed the surviving indexed test symbol".to_string());
    }

    fs::write(second_root.join(&file), format!("{source}// stale\n"))
        .map_err(|error| format!("write stale fixture source: {error}"))?;
    let seam = inventory_seams_from_index(std::slice::from_ref(&file), &second)
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "stale fixture lost its indexed seam".to_string())?;
    let test = second
        .tests()
        .iter()
        .find(|test| test.name == "score_boundary")
        .ok_or_else(|| "stale fixture lost its indexed test".to_string())?;
    if target_for_index(&second, &seam, test, RelationReason::DirectOwnerCall).is_some() {
        return Err("stale fixture source retained an indexed target".to_string());
    }
    Ok(())
}

#[test]
fn production_manifestless_directories_keep_distinct_package_identity() -> Result<(), String> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-3410-manifestless-{stamp}"));
    let _cleanup = FixtureCleanup(root.clone());
    let first = PathBuf::from("first/lib.rs");
    let second = PathBuf::from("second/lib.rs");
    for (path, source) in [
        (&first, "pub fn first() -> i32 { 1 }\n"),
        (&second, "pub fn second() -> i32 { 2 }\n"),
    ] {
        let full = root.join(path);
        fs::create_dir_all(
            full.parent()
                .ok_or_else(|| "fixture parent missing".to_string())?,
        )
        .map_err(|error| error.to_string())?;
        fs::write(full, source).map_err(|error| error.to_string())?;
    }
    let index = build_index(&root, &[first.clone(), second.clone()])?;
    let authority = index
        .workspace_authority
        .as_ref()
        .ok_or_else(|| "missing workspace authority".to_string())?;
    let first_identity = authority
        .files
        .get(&first)
        .ok_or_else(|| "missing first authority".to_string())?
        .package_identity
        .clone();
    let second_identity = authority
        .files
        .get(&second)
        .ok_or_else(|| "missing second authority".to_string())?
        .package_identity
        .clone();
    if first_identity == second_identity {
        return Err(format!(
            "unrelated manifest-less directories collapsed to {first_identity:?}"
        ));
    }
    if authority.validates_target(&first, &second, "pub fn first() -> i32 { 1 }\n") {
        return Err(
            "manifest-less files in unrelated directories shared target identity".to_string(),
        );
    }
    Ok(())
}

#[test]
fn production_target_evidence_carries_portable_root_and_currentness_authority() -> Result<(), String>
{
    let root = authority_fixture_root("positive")?;
    let (index, seam, _) = authority_fixture_target(&root)?;
    let evidence = evidence_for_seam(&seam, &index);
    let target = evidence
        .related_tests
        .iter()
        .find_map(|related| related.test_target.as_ref())
        .ok_or_else(|| "current indexed target must be accepted".to_string())?;
    if target.workspace_identity.is_empty()
        || target.currentness != TestTargetCurrentness::Current
        || target.file != Path::new("src/lib.rs")
    {
        return Err(format!("unexpected authority evidence: {target:?}"));
    }

    let relocated = authority_fixture_root("relocated")?;
    fs::write(
        relocated.join("src/lib.rs"),
        fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let (relocated_index, relocated_seam, _) = authority_fixture_target(&relocated)?;
    let relocated_target = evidence_for_seam(&relocated_seam, &relocated_index)
        .related_tests
        .into_iter()
        .find_map(|related| related.test_target.clone())
        .ok_or_else(|| "relocated fixture must remain accepted".to_string())?;
    if relocated_target.workspace_identity != target.workspace_identity {
        return Err("relocation changed portable workspace identity".to_string());
    }
    Ok(())
}

#[test]
fn production_target_evidence_hashes_each_test_file_once_per_context() -> Result<(), String> {
    let root = authority_fixture_root("digest-memo")?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn score(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 1 } else { 0 } }\n#[cfg(test)]\nmod tests {\n#[test] fn score_boundary() { assert_eq!(super::score(1, 1), 1); }\n#[test] fn score_below() { assert_eq!(super::score(0, 1), 0); }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let (index, seam, _) = authority_fixture_target(&root)?;
    let file = PathBuf::from("src/lib.rs");
    let authority_digest = index
        .workspace_authority
        .as_ref()
        .and_then(|authority| authority.files.get(&file))
        .map(|file| file.source_digest.clone())
        .ok_or_else(|| "missing file authority".to_string())?;
    let context = CompactGripContext::new(&index);
    let related = context
        .tests
        .iter()
        .filter(|indexed| indexed.test.file == file)
        .map(|indexed| indexed.test)
        .collect::<Vec<_>>();
    if related.len() < 2 {
        return Err(format!(
            "fixture needs two tests in one file, got {}",
            related.len()
        ));
    }
    for test in &related {
        if test_target_evidence(&context, &seam, test, RelationReason::DirectOwnerCall).is_none() {
            return Err(format!("current target `{}` was rejected", test.name));
        }
    }
    let cache = memo(&context.source_digest_cache);
    if cache.len() != 1 || cache.get(file.as_path()) != Some(&authority_digest) {
        return Err(format!(
            "expected one memoized digest equal to the authority digest, got {cache:?}"
        ));
    }
    drop(cache);
    // Reuse, not just presence: a poisoned memo entry must decide the next
    // validation, so a lookup that recomputes the digest would be caught.
    memo(&context.source_digest_cache).insert(file.as_path(), "sha256:poisoned".to_string());
    if test_target_evidence(&context, &seam, related[0], RelationReason::DirectOwnerCall).is_some()
    {
        return Err("validation recomputed the digest instead of reusing the memo".to_string());
    }
    if context
        .indexed_source_digest(Path::new("src/unindexed.rs"))
        .is_some()
    {
        return Err("unindexed file produced a digest".to_string());
    }
    Ok(())
}

#[test]
fn target_admission_is_decided_once_per_test_file_per_seam() -> Result<(), String> {
    let root = authority_fixture_root("admission-memo")?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn score(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 1 } else { 0 } }\n#[cfg(test)]\nmod tests {\n#[test] fn score_boundary() { assert_eq!(super::score(1, 1), 1); }\n#[test] fn score_below() { assert_eq!(super::score(0, 1), 0); }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let (index, seam, _) = authority_fixture_target(&root)?;
    let file = PathBuf::from("src/lib.rs");
    let context = CompactGripContext::new(&index);
    let related = context
        .tests
        .iter()
        .filter(|indexed| indexed.test.file == file)
        .map(|indexed| indexed.test)
        .collect::<Vec<_>>();
    if related.len() < 2 {
        return Err(format!("fixture needs two tests, got {}", related.len()));
    }
    let mut admitted = std::collections::HashMap::new();
    let relation = RelationReason::DirectOwnerCall;
    if test_target_evidence_memo(&context, &seam, related[0], relation, &mut admitted).is_none() {
        return Err("first test must be admitted".to_string());
    }
    if admitted.get(file.as_path()) != Some(&true) {
        return Err(format!("verdict was not recorded: {admitted:?}"));
    }
    // A poisoned digest cache would reject a fresh admission; the shared map
    // must still decide for the second test of the same file.
    context
        .source_digest_cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(file.as_path(), "sha256:poisoned".to_string());
    if test_target_evidence_memo(&context, &seam, related[1], relation, &mut admitted).is_none() {
        return Err("shared verdict was not reused for the second test".to_string());
    }
    if test_target_evidence_memo(
        &context,
        &seam,
        related[1],
        relation,
        &mut std::collections::HashMap::new(),
    )
    .is_some()
    {
        return Err("a fresh map must re-validate and reject the poisoned digest".to_string());
    }
    Ok(())
}

#[test]
fn value_facts_share_one_file_scan_per_file() -> Result<(), String> {
    let root = authority_fixture_root("file-scan-memo")?;
    fs::write(
        root.join("src/lib.rs"),
        "mod other;\nconst LIMIT: i32 = 7;\npub fn score(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 1 } else { 0 } }\n#[cfg(test)]\nmod tests {\n#[test] fn score_boundary() { assert_eq!(super::score(LIMIT, LIMIT), 1); }\n#[test] fn score_below() { assert_eq!(super::score(0, LIMIT), 0); }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/other.rs"),
        "#[test] fn other_score() { assert_eq!(crate::score(2, 1), 1); }\n",
    )
    .map_err(|error| error.to_string())?;
    let files = [PathBuf::from("src/lib.rs"), PathBuf::from("src/other.rs")];
    let index = build_index(&root, &files)?;
    let context = CompactGripContext::new(&index);
    let in_file = |file: &Path| {
        context
            .tests
            .iter()
            .filter(|indexed| indexed.test.file == file)
            .collect::<Vec<_>>()
    };
    let lib_tests = in_file(&files[0]);
    let other_tests = in_file(&files[1]);
    let ([first, second], [other]) = (lib_tests.as_slice(), other_tests.as_slice()) else {
        return Err(format!(
            "fixture expects two lib tests and one other test, got {} and {}",
            lib_tests.len(),
            other_tests.len()
        ));
    };
    if !Arc::ptr_eq(&first.file_value_scan, &second.file_value_scan) {
        return Err("tests in one file must share one file scan".to_string());
    }
    if Arc::ptr_eq(&first.file_value_scan, &other.file_value_scan) {
        return Err("tests in different files must not share a file scan".to_string());
    }
    first.value_facts(&index);
    if second.file_value_scan.get().is_none() {
        return Err("first test's facts did not populate the shared file scan".to_string());
    }
    if !first
        .value_facts(&index)
        .shares_module_constants_with(second.value_facts(&index))
    {
        return Err("tests in one file must share one constants map, not clone it".to_string());
    }
    // Identity alone would pass with an empty shared scan: both tests must
    // still resolve the same-file constant through it.
    let seam = inventory_seams_from_index(&files[..1], &index)
        .into_iter()
        .next()
        .ok_or_else(|| "expected a fixture seam".to_string())?;
    for indexed in [first, second] {
        let env =
            crate::analysis::value_resolution::ValueEnv::new(&seam, indexed.value_facts(&index));
        let resolved = env.resolve("LIMIT");
        if !resolved.iter().any(|(value, _)| value == "7") {
            return Err(format!(
                "`{}` did not resolve LIMIT through the shared scan: {resolved:?}",
                indexed.test.name
            ));
        }
    }
    Ok(())
}

#[test]
fn production_target_evidence_rejects_authority_failures() -> Result<(), String> {
    let root = authority_fixture_root("negative")?;
    let (mut index, seam, source) = authority_fixture_target(&root)?;
    let file = PathBuf::from("src/lib.rs");
    let test = index
        .files()
        .get(&file)
        .and_then(|facts| facts.tests.first())
        .cloned()
        .ok_or_else(|| "missing fixture test".to_string())?;
    if target_for_index(&index, &seam, &test, RelationReason::DirectOwnerCall).is_none() {
        return Err("baseline authority target unexpectedly missing".to_string());
    }

    fs::write(root.join(&file), format!("{source}// stale\n"))
        .map_err(|error| error.to_string())?;
    if target_for_index(&index, &seam, &test, RelationReason::DirectOwnerCall).is_some() {
        return Err("stale source was accepted".to_string());
    }
    fs::write(root.join(&file), &source).map_err(|error| error.to_string())?;
    fs::remove_file(root.join(&file)).map_err(|error| error.to_string())?;
    if target_for_index(&index, &seam, &test, RelationReason::DirectOwnerCall).is_some() {
        return Err("missing source was accepted".to_string());
    }
    fs::write(root.join(&file), &source).map_err(|error| error.to_string())?;

    index
        .workspace_authority
        .as_mut()
        .ok_or_else(|| "missing authority".to_string())?
        .root = root.join("wrong-root");
    if target_for_index(&index, &seam, &test, RelationReason::DirectOwnerCall).is_some() {
        return Err("wrong root authority was accepted".to_string());
    }
    index
        .workspace_authority
        .as_mut()
        .ok_or_else(|| "missing authority".to_string())?
        .root = root.to_path_buf();
    let original_package = index
        .workspace_authority
        .as_ref()
        .and_then(|authority| authority.files.get(&file))
        .map(|file| file.package_identity.clone())
        .ok_or_else(|| "missing file authority".to_string())?;
    index
        .workspace_authority
        .as_mut()
        .ok_or_else(|| "missing authority".to_string())?
        .files
        .insert(
            PathBuf::from("src/other.rs"),
            crate::analysis::facts::WorkspaceFileAuthority {
                source_digest: "sha256:other".to_string(),
                package_identity: "other-package".to_string(),
                valid: true,
            },
        );
    let mismatch_seam = RepoSeam::new(
        "src/other.rs",
        seam.owner(),
        seam.kind(),
        seam.byte_offset(),
        seam.display_line(),
        seam.expression(),
        seam.required_discriminator().clone(),
        seam.expected_sink(),
    );
    if target_for_index(
        &index,
        &mismatch_seam,
        &test,
        RelationReason::DirectOwnerCall,
    )
    .is_some()
    {
        return Err("package mismatch was accepted".to_string());
    }
    index
        .workspace_authority
        .as_mut()
        .ok_or_else(|| "missing authority".to_string())?
        .files
        .remove(PathBuf::from("src/other.rs").as_path());
    index
        .workspace_authority
        .as_mut()
        .ok_or_else(|| "missing authority".to_string())?
        .files
        .get_mut(&file)
        .ok_or_else(|| "missing file authority".to_string())?
        .package_identity = original_package;
    let duplicate = index
        .files()
        .get(&file)
        .and_then(|facts| {
            facts
                .functions
                .iter()
                .find(|function| function.source_role.is_evidence_role())
                .cloned()
        })
        .ok_or_else(|| "missing test function".to_string())?;
    let mut facts = index
        .owned_file(&file)
        .ok_or_else(|| "missing file facts".to_string())?;
    facts.functions.push(duplicate);
    index.insert_file_only(file.clone(), facts);
    if target_for_index(&index, &seam, &test, RelationReason::DirectOwnerCall).is_some() {
        return Err("duplicate target identity was accepted".to_string());
    }

    let mut traversal = test.clone();
    traversal.file = PathBuf::from("../src/lib.rs");
    let authority = index
        .workspace_authority
        .as_ref()
        .ok_or_else(|| "missing authority".to_string())?;
    if authority.validates_target(&traversal.file, seam.file(), &source) {
        return Err("authority accepted traversal target".to_string());
    }
    if target_for_index(&index, &seam, &traversal, RelationReason::DirectOwnerCall).is_some() {
        return Err("traversal target was accepted".to_string());
    }
    let mut absolute = test;
    absolute.file = root.join("src/lib.rs");
    if authority.validates_target(&absolute.file, seam.file(), &source) {
        return Err("authority accepted absolute target".to_string());
    }
    if target_for_index(&index, &seam, &absolute, RelationReason::DirectOwnerCall).is_some() {
        return Err("absolute target was accepted".to_string());
    }
    Ok(())
}

#[test]
fn production_target_evidence_rejects_symlink_escape() -> Result<(), String> {
    let root = authority_fixture_root("symlink")?;
    let outside = authority_fixture_root("symlink-outside")?;
    let link = root.join("src/escaped.rs");
    if let Err(error) = symlink_file(outside.join("src/lib.rs"), &link) {
        // Unprivileged Windows hosts report ERROR_PRIVILEGE_NOT_HELD
        // (os error 1314) instead of PermissionDenied, so both mean "this
        // host cannot create the fixture" and skip the containment check.
        let privilege_missing = error.kind() == std::io::ErrorKind::PermissionDenied
            || error.raw_os_error() == Some(1314);
        if privilege_missing {
            eprintln!(
                "skipping symlink containment check: fixture creation is not permitted ({error})"
            );
            return Ok(());
        }
        return Err(format!(
            "symlink containment fixture could not be created: {error}"
        ));
    }
    let relative = PathBuf::from("src/escaped.rs");
    let index = build_index(&root, std::slice::from_ref(&relative))?;
    let seam = inventory_seams_from_index(std::slice::from_ref(&relative), &index)
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected symlink predicate seam".to_string())?;
    let evidence = evidence_for_seam(&seam, &index);
    if evidence
        .related_tests
        .iter()
        .any(|related| related.test_target.is_some())
    {
        return Err("symlink escape target was accepted".to_string());
    }
    Ok(())
}

#[test]
fn direct_function_import_aliases_follow_nested_lexical_scopes() -> Result<(), String> {
    let aliases = direct_function_import_aliases(
        r#"
use crate::child::{
    compute as run,
    unique,
};

fn outer_before() {
    run();
}

mod nested {
    use crate::other::compute as run;

    fn nested_call() {
        run();
    }
}

fn outer_after() {
    run();
}
"#,
    );
    let run = aliases
        .get("run")
        .ok_or_else(|| "run alias should be indexed".to_string())?;
    assert!(
        aliases.contains_key("unique"),
        "grouped direct import should retain unique alias"
    );
    let before = run
        .binding_at(5)
        .ok_or_else(|| "outer binding before nested module".to_string())?;
    let nested = run
        .binding_at(12)
        .ok_or_else(|| "nested binding inside nested module".to_string())?;
    let after = run
        .binding_at(21)
        .ok_or_else(|| "outer binding after nested module".to_string())?;
    assert_eq!(
        (before.module_path.as_str(), before.name.as_str()),
        ("child", "compute")
    );
    assert_eq!(
        (nested.module_path.as_str(), nested.name.as_str()),
        ("other", "compute")
    );
    assert_eq!(
        (after.module_path.as_str(), after.name.as_str()),
        ("child", "compute")
    );
    let conflicts = direct_function_import_aliases(
        "use crate::child::compute as run;\nuse crate::other::compute as run;\nfn call() { run(); }",
    );
    assert!(
        conflicts
            .get("run")
            .and_then(|alias| alias.binding_at(2))
            .is_none(),
        "same-scope conflicting aliases must fail closed"
    );
    let before_import =
        direct_function_import_aliases("fn before() { run(); }\nuse crate::child::compute as run;");
    assert_eq!(
        before_import
            .get("run")
            .and_then(|alias| alias.binding_at(1))
            .map(|binding| (binding.module_path.as_str(), binding.name.as_str())),
        Some(("child", "compute")),
        "same-scope use bindings apply before their textual import line"
    );
    let grouped_conflict = direct_function_import_aliases(
        "use crate::child::{compute as run, unique as run};\nfn call() { run(); }",
    );
    assert!(
        grouped_conflict
            .get("run")
            .and_then(|alias| alias.binding_at(2))
            .is_none(),
        "duplicate aliases in one grouped declaration must fail closed"
    );
    let one_line_block = direct_function_import_aliases(
        "fn outer_before() { run(); }\nmod nested {\n    use crate::other::compute as run; let closing = '}'; run(); }\nfn outer_after() { run(); }\nuse crate::child::compute as run;",
    );
    let inline_run = one_line_block
        .get("run")
        .ok_or_else(|| "one-line block run alias should be indexed".to_string())?;
    assert_eq!(
        inline_run
            .binding_at(1)
            .map(|binding| (binding.module_path.as_str(), binding.name.as_str())),
        Some(("child", "compute"))
    );
    assert_eq!(
        inline_run
            .binding_at(3)
            .map(|binding| (binding.module_path.as_str(), binding.name.as_str())),
        Some(("other", "compute"))
    );
    assert_eq!(
        inline_run
            .binding_at(4)
            .map(|binding| (binding.module_path.as_str(), binding.name.as_str())),
        Some(("child", "compute")),
        "one-line block closing brace must not leak nested alias"
    );
    assert_eq!(
        strip_comments_and_strings("    let closing = '}';"),
        "    let closing = ;",
        "braces in character literals must be ignored before scope tracking"
    );
    assert_eq!(
        strip_comments_and_strings("    let smile = '\\u{1F600}';"),
        "    let smile = ;",
        "braces in Unicode character escapes must be ignored before scope tracking"
    );
    assert_eq!(
        strip_comments_and_strings("fn nested<'a>() { 'outer: loop {} }"),
        "fn nested<'a>() { 'outer: loop {} }",
        "lifetimes and loop labels must not be mistaken for character literals"
    );
    let nested_group =
        direct_function_import_aliases("use crate::a::{b::compute as run};\nfn call() { run(); }");
    assert!(
        nested_group
            .get("run")
            .and_then(|alias| alias.binding_at(2))
            .is_none(),
        "nested grouped import paths must fail closed"
    );
    let stale_use = direct_function_import_aliases(
        "mod nested {\n    use crate::other::compute as run\n    fn nested() { run(); }\n}\nuse crate::child::compute as run;\nfn outer() { run(); }",
    );
    assert_eq!(
        stale_use
            .get("run")
            .and_then(|alias| alias.binding_at(6))
            .map(|binding| (binding.module_path.as_str(), binding.name.as_str())),
        Some(("child", "compute")),
        "unterminated use fragments must not consume later items"
    );
    Ok(())
}

#[test]
fn module_import_aliases_follow_nested_lexical_scopes() -> Result<(), String> {
    let aliases = module_import_aliases(
        r#"
use crate::outer_owner as pipe;
use crate::only_here as unique;

fn outer_before() {
    pipe::compute();
}

mod nested {
    use crate::nested_owner as pipe;

    fn nested_call() {
        pipe::compute();
    }
}

fn outer_after() {
    pipe::compute();
}
"#,
    );
    let pipe = aliases
        .get("pipe")
        .ok_or_else(|| "pipe alias should be indexed".to_string())?;
    assert_eq!(
        pipe.module_path_at(6),
        Some("outer_owner"),
        "outer binding before the nested module"
    );
    assert_eq!(
        pipe.module_path_at(13),
        Some("nested_owner"),
        "nested module resolves its nearest binding"
    );
    assert_eq!(
        pipe.module_path_at(18),
        Some("outer_owner"),
        "outer binding after the nested module"
    );
    assert_eq!(
        aliases
            .get("unique")
            .and_then(|alias| alias.module_path_at(13)),
        None,
        "an outer module alias must not leak into a nested module"
    );

    let conflicts = module_import_aliases(
        "use crate::child as pipe;\nuse crate::other as pipe;\nfn call() { pipe::compute(); }",
    );
    assert!(
        conflicts
            .get("pipe")
            .and_then(|alias| alias.module_path_at(3))
            .is_none(),
        "same-scope conflicting module aliases must fail closed"
    );

    // An inline one-liner `mod nested { ... }` records the parent module
    // depth before its opening brace, so the alias must fail closed on that
    // line rather than credit the parent binding (#3544 review).
    let inline_nested = module_import_aliases(
        "use crate::only_here as unique;
mod nested { fn call() { unique::compute(); } }
fn outer_call() { unique::compute(); }",
    );
    let inline_unique = inline_nested
        .get("unique")
        .ok_or_else(|| "inline nested alias should be indexed".to_string())?;
    assert!(
        inline_unique.module_path_at(2).is_none(),
        "an inline nested-module opening line must not resolve the parent alias"
    );
    assert_eq!(
        inline_unique.module_path_at(3),
        Some("only_here"),
        "calls after the inline module still resolve the parent alias"
    );

    // The shared lexical scanner narrows a block-local module alias to its
    // own block instead of publishing it file-wide.
    let block_local = module_import_aliases(
        "fn outer() {\n    use crate::child as pipe;\n    pipe::compute();\n}\nfn sibling() { pipe::compute(); }",
    );
    let block_pipe = block_local
        .get("pipe")
        .ok_or_else(|| "block-local alias should be indexed".to_string())?;
    assert_eq!(block_pipe.module_path_at(3), Some("child"));
    assert!(
        block_pipe.module_path_at(5).is_none(),
        "a block-local module alias must not leak to a sibling function"
    );

    // The shared scanner also joins continuation lines, so a multi-line
    // self-alias import is recognized rather than dropped.
    let multi_line = module_import_aliases(
        "use crate::pipeline::{\n    self as pipe,\n};\nfn call() { pipe::compute(); }",
    );
    assert_eq!(
        multi_line
            .get("pipe")
            .and_then(|alias| alias.module_path_at(4)),
        Some("pipeline"),
        "a multi-line self-alias import resolves through the shared scanner"
    );

    let platform_gated = module_import_aliases(
        "#[cfg(unix)]\nuse crate::unix_owner as pipe;\n#[cfg(windows)]\nuse crate::windows_owner as pipe;\nfn call() { pipe::compute(); }",
    );
    assert!(
        platform_gated
            .get("pipe")
            .and_then(|alias| alias.module_path_at(5))
            .is_none(),
        "cfg-gated platform imports of one alias must stay unresolved"
    );

    let repeated =
        module_import_aliases("use crate::child as pipe;\nuse crate::child as pipe;\nfn call() {}");
    assert_eq!(
        repeated
            .get("pipe")
            .and_then(|alias| alias.module_path_at(3)),
        Some("child"),
        "a repeated identical import is not an ambiguity"
    );

    let sibling_modules = module_import_aliases(
        "mod first {\n    use crate::child as pipe;\n    fn call() { pipe::compute(); }\n}\nmod second {\n    use crate::other as pipe;\n    fn call() { pipe::compute(); }\n}",
    );
    let sibling_pipe = sibling_modules
        .get("pipe")
        .ok_or_else(|| "sibling module alias should be indexed".to_string())?;
    assert_eq!(sibling_pipe.module_path_at(3), Some("child"));
    assert_eq!(sibling_pipe.module_path_at(7), Some("other"));
    Ok(())
}

#[test]
fn alias_resolution_fails_closed_when_a_scope_closes_mid_line() -> Result<(), String> {
    // #3487 review (Codex P1): a block can close part-way through a line with
    // a call after the brace. Rust binds that call to the outer alias, but a
    // line coordinate cannot say which side of the brace the call sits on, so
    // neither binding may be credited.
    let source = "fn f() {\n    {\n        use crate::child as pipe;\n        helper();\n    } pipe::compute();\n}\nuse crate::outer as pipe;";
    let pipe = module_import_aliases(source)
        .get("pipe")
        .cloned()
        .ok_or_else(|| "pipe alias should be indexed".to_string())?;
    assert_eq!(
        pipe.module_path_at(3),
        Some("child"),
        "a line fully inside the block still resolves to the block binding"
    );
    assert!(
        pipe.module_path_at(5).is_none(),
        "a call on a line where the scope closes mid-line must stay unresolved"
    );
    assert_eq!(
        pipe.module_path_at(7),
        Some("outer"),
        "a line after the block resolves to the outer binding"
    );

    let function_source = "fn f() {\n    {\n        use crate::child::compute as run;\n        helper();\n    } run();\n}\nuse crate::outer::compute as run;";
    let run = direct_function_import_aliases(function_source)
        .get("run")
        .cloned()
        .ok_or_else(|| "run alias should be indexed".to_string())?;
    assert_eq!(
        run.binding_at(3)
            .map(|binding| binding.module_path.as_str()),
        Some("child")
    );
    assert!(
        run.binding_at(5).is_none(),
        "the direct-function path must fail closed on the same layout"
    );

    // A brace that closes at end of line, with only a statement terminator
    // after it, carries no call and stays resolvable.
    let terminated =
        "fn f() {\n    {\n        use crate::child as pipe;\n        pipe::compute();\n    };\n}";
    assert_eq!(
        module_import_aliases(terminated)
            .get("pipe")
            .and_then(|alias| alias.module_path_at(5)),
        Some("child"),
        "a closing brace with only a statement terminator after it stays resolvable"
    );
    Ok(())
}

#[test]
fn direct_helper_import_aliases_fail_closed_on_same_scope_alias_conflicts() {
    let allowed =
        std::collections::BTreeSet::from(["outer_owner".to_string(), "nested_owner".to_string()]);
    let conflicting = direct_helper_import_aliases(
        "use crate::outer_owner::compute as run;\nuse crate::nested_owner::compute as run;\n",
        &allowed,
    );
    assert!(
        !conflicting.contains_key("run"),
        "two file-scope imports of one alias name different targets: {conflicting:?}"
    );
    let repeated = direct_helper_import_aliases(
        "use crate::outer_owner::compute as run;\nuse crate::outer_owner::compute as run;\n",
        &allowed,
    );
    assert!(
        repeated.contains_key("run"),
        "a repeated identical helper import is not an ambiguity: {repeated:?}"
    );
    let distinct = direct_helper_import_aliases(
        "use crate::outer_owner::compute as run;\nuse crate::nested_owner::compute as other;\n",
        &allowed,
    );
    assert_eq!(
        distinct.len(),
        2,
        "distinct aliases stay credited: {distinct:?}"
    );
}

#[test]
fn call_arguments_uses_identifier_boundary_for_callee_name() {
    let text =
        "fn borrowed_amount_matches() { let amount = 100; let actual = amount_matches(&amount); }";

    assert_eq!(
        call_arguments(text, "amount_matches"),
        Some(vec!["&amount".to_string()])
    );
}

/// The evidence phases ride the shared trace-line owner (#5213), so these
/// assert the *evidence* phase labels reach the wire in that one shape rather
/// than pinning a second copy of the format.
#[test]
fn latency_trace_line_uses_repo_exposure_trace_shape() {
    let line = crate::analysis::resource_cost::latency_trace_line(
        "evidence_for_seams_progress",
        "processed_500_of_12337",
        Duration::from_millis(42),
    );

    assert_eq!(
        line,
        "ripr_repo_exposure_latency phase=evidence_for_seams_progress status=processed_500_of_12337 duration_ms=42"
    );
}

#[test]
fn evidence_for_seams_reports_honest_units_to_the_inventory_listener() -> Result<(), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn boundary_case() {
    assert_eq!(discounted_total(100, 100), 90);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    assert!(
        !seams.is_empty(),
        "pricing fixture must yield seams so the reporter has a denominator"
    );
    let total = u64::try_from(seams.len()).unwrap_or(u64::MAX);
    let log = Arc::new(std::sync::Mutex::new(Vec::<(u64, u64)>::new()));
    let captured = Arc::clone(&log);
    crate::analysis::inventory_progress::with_listener(
        Some(Arc::new(move |completed, reported_total| {
            match captured.lock() {
                Ok(mut rows) => rows.push((completed, reported_total)),
                Err(poisoned) => poisoned.into_inner().push((completed, reported_total)),
            }
        })),
        || {
            let _ = evidence_for_seams(&seams, &index);
        },
    );
    let rows = match log.lock() {
        Ok(rows) => rows.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    assert!(
        rows.first() == Some(&(0, total)),
        "denominator must be visible before the walk: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(completed, reported_total)| { *completed == total && *reported_total == total }),
        "final report must close the honest count: {rows:?}"
    );
    assert!(
        rows.iter()
            .all(|(_, reported_total)| *reported_total == total),
        "listener must not invent a second denominator: {rows:?}"
    );
    Ok(())
}

#[test]
fn latency_trace_line_can_report_evidence_context_start() {
    let line = crate::analysis::resource_cost::latency_trace_line(
        "evidence_context",
        "start_seams_12337",
        Duration::ZERO,
    );

    assert_eq!(
        line,
        "ripr_repo_exposure_latency phase=evidence_context status=start_seams_12337 duration_ms=0"
    );
}

#[test]
fn oracle_semantics_explains_broad_error_gap_and_upgrade() {
    let semantics = oracle_semantics_for(
        &OracleKind::BroadError,
        &OracleStrength::Weak,
        SeamKind::ErrorVariant,
    );

    assert_eq!(semantics.observes, "some error occurred");
    assert_eq!(
        semantics.missing,
        "the exact error variant or payload that would discriminate the changed behavior"
    );
    assert_eq!(
        semantics.upgrade_suggestion.as_deref(),
        Some("assert the exact error variant with matches! or assert_matches!")
    );
}

#[test]
fn oracle_semantics_explains_smoke_only_boundary_gap() {
    let semantics = oracle_semantics_for(
        &OracleKind::SmokeOnly,
        &OracleStrength::Smoke,
        SeamKind::PredicateBoundary,
    );

    assert_eq!(
        semantics.observes,
        "the call completed or returned a broad ok/some/none shape"
    );
    assert_eq!(
        semantics.missing,
        "the output value, error variant, field, effect, or call discriminator"
    );
    assert_eq!(
        semantics.upgrade_suggestion.as_deref(),
        Some("add an exact returned-value assertion at the missing boundary value")
    );
}

#[test]
fn oracle_semantics_keeps_exact_value_without_extra_upgrade() {
    let semantics = oracle_semantics_for(
        &OracleKind::ExactValue,
        &OracleStrength::Strong,
        SeamKind::ReturnValue,
    );

    assert_eq!(
        semantics.observes,
        "the exact value or value pattern asserted by the test"
    );
    assert_eq!(
        semantics.missing,
        "no obvious value-shape discriminator gap under static scope"
    );
    assert!(semantics.upgrade_suggestion.is_none());
}

#[test]
fn oracle_semantics_covers_supported_oracle_families() {
    let cases = [
        // #3731 review (coderabbit): a STRONG oracle gets no upgrade
        // suggestion — the same kind at medium-or-below keeps one.
        (
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
            SeamKind::ErrorVariant,
            "the exact error variant",
            None,
        ),
        (
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
            SeamKind::ReturnValue,
            "whole output object equality",
            None,
        ),
        (
            OracleKind::Snapshot,
            OracleStrength::Medium,
            SeamKind::ReturnValue,
            "a snapshot of rendered or debug output",
            Some(
                "add an exact assertion for the changed field or value when the snapshot is broad",
            ),
        ),
        (
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            SeamKind::MatchArm,
            "a partial relationship or broad predicate about the result",
            Some("assert the exact enum or value produced by the changed match arm"),
        ),
        (
            OracleKind::MockExpectation,
            OracleStrength::Medium,
            SeamKind::SideEffect,
            "an expected call, event, state write, or persistence effect",
            None,
        ),
        (
            OracleKind::Unknown,
            OracleStrength::Unknown,
            SeamKind::CallPresence,
            "no recognized concrete oracle shape",
            Some("assert the expected call happened with the relevant arguments"),
        ),
        (
            OracleKind::Unknown,
            OracleStrength::None,
            SeamKind::FieldConstruction,
            "no recognized test oracle",
            Some("assert the specific output field that carries the changed behavior"),
        ),
    ];

    for (kind, strength, seam_kind, observes, upgrade) in cases {
        let semantics = oracle_semantics_for(&kind, &strength, seam_kind);
        assert_eq!(semantics.observes, observes);
        assert_eq!(semantics.upgrade_suggestion.as_deref(), upgrade);
    }
}

// #3731 review (coderabbit): the upgrade suggestion is gated on strength —
// a STRONG oracle already discriminates, so the same kind at strong carries
// no suggestion while medium-or-below keeps it (both branches).
#[test]
fn strong_oracle_carries_no_upgrade_suggestion_but_weaker_strength_keeps_it() {
    let strong = oracle_semantics_for(
        &OracleKind::ExactErrorVariant,
        &OracleStrength::Strong,
        SeamKind::ErrorVariant,
    );
    assert!(
        strong.upgrade_suggestion.is_none(),
        "a strong oracle must not suggest an upgrade: {:?}",
        strong.upgrade_suggestion
    );
    let medium = oracle_semantics_for(
        &OracleKind::ExactErrorVariant,
        &OracleStrength::Medium,
        SeamKind::ErrorVariant,
    );
    assert_eq!(
        medium.upgrade_suggestion.as_deref(),
        Some("assert the payload inside the matched error variant when payload behavior changed"),
        "medium-or-below keeps the upgrade suggestion"
    );
}

#[test]
fn opaque_custom_assertion_helper_stays_unknown_oracle() -> Result<(), String> {
    let files: Vec<(PathBuf, &str)> = vec![
        (
            PathBuf::from("src/pricing.rs"),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                 { if amount >= threshold { amount - 10 } else { amount } }\n",
        ),
        (
            PathBuf::from("tests/pricing_tests.rs"),
            "#[test]\n\
                 fn opaque_helper() {\n\
                     let total = discounted_total(100, 100);\n\
                     assert_discount_is_valid(&total);\n\
                 }\n",
        ),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let first = evidence
        .related_tests
        .first()
        .ok_or_else(|| "related test present".to_string())?;

    assert_eq!(first.oracle_kind, OracleKind::Unknown);
    assert_eq!(first.oracle_strength, OracleStrength::Unknown);
    assert_eq!(evidence.discriminate.state, StageState::Unknown);
    let semantics =
        oracle_semantics_for(&first.oracle_kind, &first.oracle_strength, predicate.kind());
    assert_eq!(semantics.observes, "no recognized concrete oracle shape");
    assert_eq!(
        semantics.upgrade_suggestion.as_deref(),
        Some("add an exact returned-value assertion at the missing boundary value")
    );
    Ok(())
}

#[test]
fn duplicative_equality_assertion_stays_weak_oracle() -> Result<(), String> {
    let files: Vec<(PathBuf, &str)> = vec![
        (
            PathBuf::from("src/pricing.rs"),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                 { if amount >= threshold { amount - 10 } else { amount } }\n",
        ),
        (
            PathBuf::from("tests/pricing_tests.rs"),
            "#[test]\n\
                 fn duplicated_equality() {\n\
                     let total = discounted_total(100, 100);\n\
                     assert_eq!(total, total);\n\
                 }\n",
        ),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let first = evidence
        .related_tests
        .first()
        .ok_or_else(|| "related test present".to_string())?;

    assert_eq!(first.oracle_kind, OracleKind::RelationalCheck);
    assert_eq!(first.oracle_strength, OracleStrength::Weak);
    assert_eq!(evidence.discriminate.state, StageState::Weak);
    let semantics =
        oracle_semantics_for(&first.oracle_kind, &first.oracle_strength, predicate.kind());
    assert_eq!(
        semantics.missing,
        "the exact changed value or boundary discriminator"
    );
    Ok(())
}

#[test]
fn given_boundary_seam_when_tests_skip_equal_value_then_evidence_reports_missing_boundary_discriminator()
-> Result<(), String> {
    // Production predicate compares amount >= threshold.
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    // Test calls owner with values strictly above and strictly below
    // the threshold but never with the equality case.
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn below_threshold_has_no_discount() {
    assert_eq!(discounted_total(50, 100), 50);
}

#[test]
fn far_above_threshold_discounts() {
    assert_eq!(discounted_total(10000, 100), 9990);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate seam".to_string())?;

    let evidence = evidence_for_seam(predicate, &index);
    if evidence.related_tests.is_empty() {
        return Err("expected reach evidence to find related tests".to_string());
    }
    if evidence.missing_discriminators.is_empty() {
        return Err(format!(
            "expected at least one missing-discriminator hypothesis for boundary seam `{}`",
            predicate.expression()
        ));
    }
    let mentions_threshold = evidence
        .missing_discriminators
        .iter()
        .any(|fact| fact.value.contains("threshold"));
    if !mentions_threshold {
        return Err(format!(
            "missing-discriminator hypothesis should name the boundary identifier; got {:?}",
            evidence
                .missing_discriminators
                .iter()
                .map(|f| f.value.clone())
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// #4214: grip must name the equality boundary for strict predicates too.
/// `amount > 100` and `amount >= 100` differ only at `amount == 100`, so
/// tests at 50 and 200 cannot tell the operators apart. `check` already
/// names that discriminator; the grip path used to skip strict operators
/// and grade the seam `strongly_gripped` with nothing missing.
#[test]
fn given_strict_boundary_seam_when_tests_skip_equal_value_then_grip_names_missing_boundary()
-> Result<(), String> {
    // (operator, boundary literal, boundary test input, expected missing
    // equality boundary). Inputs are source spellings so digit separators
    // can differ between the predicate and the test.
    let cases = [
        (">", "100", None, true),
        ("<", "100", None, true),
        (">", "100", Some("101"), true),
        ("<", "100", Some("99"), true),
        (">", "100", Some("100"), false),
        ("<", "100", Some("100"), false),
        (">=", "100", None, true),
        (">=", "100", Some("100"), false),
        ("<=", "100", None, true),
        ("<=", "100", Some("100"), false),
        (">", "1_000", Some("1000"), false),
        (">", "1000", Some("1_000"), false),
        (">", "1_000", Some("1001"), true),
    ];
    for (operator, boundary, boundary_input, expect_missing) in cases {
        let prod = PathBuf::from("src/lib.rs");
        let prod_src = format!(
            "pub fn fee(amount: u64) -> u64 {{ if amount {operator} {boundary} {{ 0 }} else {{ 5 }} }}\n"
        );
        let numeric = |literal: &str| literal.replace('_', "").parse::<u64>();
        let threshold = numeric(boundary).map_err(|error| error.to_string())?;
        // Keep every fixture assertion true for its operator.
        let taken: fn(u64, u64) -> bool = match operator {
            ">" => |amount, threshold| amount > threshold,
            "<" => |amount, threshold| amount < threshold,
            ">=" => |amount, threshold| amount >= threshold,
            "<=" => |amount, threshold| amount <= threshold,
            other => return Err(format!("fixture has no model for operator `{other}`")),
        };
        let fee = |amount: u64| if taken(amount, threshold) { 0 } else { 5 };
        let boundary_test = match boundary_input {
            Some(input) => format!(
                "#[test]\nfn near_boundary() {{ assert_eq!(fee({input}), {}); }}\n",
                fee(numeric(input).map_err(|error| error.to_string())?)
            ),
            None => String::new(),
        };
        let (low, high) = (threshold / 2, threshold * 2);
        let tests_src = format!(
            "#[test]\nfn low() {{ assert_eq!(fee({low}), {}); }}\n#[test]\nfn high() {{ assert_eq!(fee({high}), {}); }}\n{boundary_test}",
            fee(low),
            fee(high)
        );
        let tests = PathBuf::from("tests/fee.rs");
        let index = index_from_files(&[(prod, prod_src.as_str()), (tests, tests_src.as_str())])?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let predicate = seams
            .iter()
            .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| {
                format!("expected a predicate seam for `amount {operator} {boundary}`")
            })?;
        if predicate.expression().trim() != format!("amount {operator} {boundary}") {
            return Err(format!(
                "fixture parsed the wrong subject: `{}`",
                predicate.expression()
            ));
        }
        let evidence = evidence_for_seam(predicate, &index);
        if evidence.related_tests.len() < 2 {
            return Err(format!(
                "`{operator}` fixture should relate the value tests, got {:?}",
                evidence.related_tests
            ));
        }
        let missing: Vec<&str> = evidence
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect();
        let class = crate::analysis::seam_classification::classify_seam(predicate, &evidence);
        if expect_missing {
            if missing != [format!("{boundary} (equality boundary)")] {
                return Err(format!(
                    "`{operator} {boundary}` with boundary input {boundary_input:?} must name the equality boundary, got {missing:?}"
                ));
            }
            if class == SeamGripClass::StronglyGripped {
                return Err(format!(
                    "`{operator} {boundary}` with boundary input {boundary_input:?} must not be strongly gripped"
                ));
            }
        } else if !missing.is_empty() || class != SeamGripClass::StronglyGripped {
            return Err(format!(
                "`{operator} {boundary}` with boundary input {boundary_input:?} should be strongly gripped with nothing missing, got {} {missing:?}",
                class.as_str()
            ));
        }
    }
    Ok(())
}

/// #14487: a test line that calls a free owner twice supplies both inputs to
/// the seam, as it already does to the diff-scoped probe path (#13373).
/// `assert_eq!(ok(12), true); assert_eq!(ok(11), false);` on one line covers `n > 11` at its
/// equality boundary, so `ripr check` reads the probe `exposed`; the seam
/// used to read only the line's first call, name `11 (equality boundary)`
/// missing, and send a weak-grip gap to the gate. The negatives keep the
/// expansion bounded: a line without the boundary input still names it, a
/// boundary call no assertion observes directly (`!ok(11)`, `let _ =
/// ok(11)`) lends no input, and neither does a same-line call that resolves
/// to a rival module's `ok`.
#[test]
fn given_two_owner_calls_on_one_test_line_when_second_hits_boundary_then_seam_reads_it()
-> Result<(), String> {
    // (test file source, expected missing equality boundary)
    let cases = [
        (
            "#[test]\nfn b() { assert_eq!(ok(12), true); assert_eq!(ok(11), false); }\n",
            false,
        ),
        (
            "#[test]\nfn b() { assert_eq!(ok(11), false); assert_eq!(ok(12), true); }\n",
            false,
        ),
        (
            "#[test]\nfn b() { assert_eq!(ok(12), true); assert_eq!(ok(13), true); }\n",
            true,
        ),
        (
            "#[test]\nfn b() { assert_eq!(ok(12), true); assert_eq!(!ok(11), true); }\n",
            true,
        ),
        (
            "#[test]\nfn b() { assert_eq!(ok(12), true); let _ = ok(11); }\n",
            true,
        ),
        (
            "mod other { pub fn ok(_: u32) -> bool { false } }\n#[test]\nfn b() { assert_eq!(ok(12), true); assert_eq!(other::ok(11), false); }\n",
            true,
        ),
    ];
    for (tests_src, expect_missing) in cases {
        let prod_src = "pub fn ok(n: u32) -> bool { n > 11 }\n";
        let index = index_from_files(&[
            (PathBuf::from("src/lib.rs"), prod_src),
            (PathBuf::from("tests/t.rs"), tests_src),
        ])?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let predicate = seams
            .iter()
            .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "expected a predicate seam for `n > 11`".to_string())?;
        if predicate.expression().trim() != "n > 11" {
            return Err(format!(
                "fixture parsed the wrong subject: `{}`",
                predicate.expression()
            ));
        }
        let evidence = evidence_for_seam(predicate, &index);
        if evidence.related_tests.is_empty() {
            return Err(format!("fixture should relate test `b`: {tests_src}"));
        }
        let missing: Vec<&str> = evidence
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect();
        let class = classify_seam(predicate, &evidence);
        if expect_missing {
            if missing != ["11 (equality boundary)"] || class == SeamGripClass::StronglyGripped {
                return Err(format!(
                    "{tests_src:?} must keep `11 (equality boundary)` missing, got {} {missing:?}",
                    class.as_str()
                ));
            }
        } else if !missing.is_empty() || class != SeamGripClass::StronglyGripped {
            return Err(format!(
                "{tests_src:?} should be strongly gripped with nothing missing, got {} {missing:?}",
                class.as_str()
            ));
        }
    }
    // The rival negative must fail on the identity guard, not on the shape
    // reading: the observed-call reader does list `other::ok(11)`'s row, so
    // only `qualified_owner_calls_resolve` keeps it from the seam.
    let rival_src = "mod other { pub fn ok(_: u32) -> bool { false } }\n#[test]\nfn b() { assert_eq!(ok(12), true); assert_eq!(other::ok(11), false); }\n";
    let index = index_from_files(&[
        (
            PathBuf::from("src/lib.rs"),
            "pub fn ok(n: u32) -> bool { n > 11 }\n",
        ),
        (PathBuf::from("tests/t.rs"), rival_src),
    ])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| {
            function.name == "ok" && function.file.as_path() == Path::new("src/lib.rs")
        })
        .ok_or_else(|| "rival fixture lost the owner `ok`".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "b")
        .ok_or_else(|| "rival fixture lost test `b`".to_string())?;
    let (call_line, call_text) = test
        .body_calls()
        .find(|call| call.name == "ok")
        .map(|call| (call.line, call.text.to_string()))
        .ok_or_else(|| "rival fixture lost its owner call".to_string())?;
    let rows = crate::analysis::classify::observed_owner_call_rows_on_line(
        test, call_line, &call_text, owner, &index,
    );
    if !rows
        .iter()
        .any(|row| row.len() == 1 && row.first().map(|value| value.trim()) == Some("11"))
    {
        return Err(format!(
            "the rival line's observed rows should list `other::ok(11)`, so the guard is what refuses it: {rows:?}"
        ));
    }
    given_same_line_boundary_call_the_seam_cannot_trust_then_boundary_stays_missing()
}

/// #14487 review (PR #15517): three same-line shapes whose second boundary
/// call must not reach the seam. Each fixture's premise is asserted (its
/// owner-call line holds the shape) before the seam's verdict is read.
fn given_same_line_boundary_call_the_seam_cannot_trust_then_boundary_stays_missing()
-> Result<(), String> {
    // (label, test file source, text the owner-call line must hold)
    let cases = [
        (
            "unexecuted branch",
            "#[test]\nfn b() { assert_eq!(ok(12), true); if false { assert_eq!(ok(11), false); } }\n",
            "if false { assert_eq!(ok(11), false); }",
        ),
        (
            "uncalled closure",
            "#[test]\nfn b() { assert_eq!(ok(12), true); let _f = || assert_eq!(ok(11), false); }\n",
            "|| assert_eq!(ok(11), false)",
        ),
        (
            "multi-line rival assertion",
            "mod other { pub fn ok(_: u32) -> bool { false } }\n#[test]\nfn b() { assert_eq!(ok(12), true); assert_eq!(ok(13), true); assert_eq!(\n    other::ok(\n        11), false);\n}\n",
            "assert_eq!(ok(13), true); assert_eq!(",
        ),
        (
            "field argument reassigned on the line",
            "struct Case { n: u32 }\n#[test]\nfn b() { let mut case = Case { n: 11 }; assert_eq!(ok(12), true); case.n = 13; assert_eq!(ok(case.n), true); }\n",
            "assert_eq!(ok(case.n), true)",
        ),
    ];
    for (label, tests_src, premise) in cases {
        let index = index_from_files(&[
            (
                PathBuf::from("src/lib.rs"),
                "pub fn ok(n: u32) -> bool { n > 11 }\n",
            ),
            (PathBuf::from("tests/t.rs"), tests_src),
        ])?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "b")
            .ok_or_else(|| format!("{label}: fixture lost test `b`"))?;
        if !test
            .body_calls()
            .any(|call| call.name == "ok" && call.text.contains(premise))
        {
            return Err(format!(
                "{label}: no owner-call line holds the intended shape `{premise}`"
            ));
        }
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let predicate = seams
            .iter()
            .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| format!("{label}: expected a predicate seam for `n > 11`"))?;
        let evidence = evidence_for_seam(predicate, &index);
        if evidence.related_tests.is_empty() {
            return Err(format!("{label}: fixture should relate test `b`"));
        }
        let missing: Vec<&str> = evidence
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect();
        let class = classify_seam(predicate, &evidence);
        if missing != ["11 (equality boundary)"] || class == SeamGripClass::StronglyGripped {
            return Err(format!(
                "{label}: must keep `11 (equality boundary)` missing, got {} {missing:?}",
                class.as_str()
            ));
        }
    }
    Ok(())
}

/// #4228: a reversed literal (`100 < amount`) or a local boundary
/// (`let limit = 100;`) names its boundary and closes only when a test
/// passes the boundary value. The same shapes close in `check`
/// (`classify::activation` tests), including a folded local on the left
/// (#4270). A local no evaluator can fold stays a static limitation,
/// never strongly gripped.
#[test]
fn given_reversed_or_local_boundary_when_test_hits_boundary_then_grip_closes() -> Result<(), String>
{
    // (owner body lines, compared subject, `amount` above the boundary
    // takes the branch, boundary is inclusive, boundary token in the
    // missing discriminator; `None` means a static limitation).
    let shapes = [
        (
            "    if 100 < amount { 0 } else { 5 }",
            "100 < amount",
            false,
            Some("100"),
        ),
        (
            "    if 100 <= amount { 0 } else { 5 }",
            "100 <= amount",
            true,
            Some("100"),
        ),
        (
            "    let limit = 100;\n    if amount > limit { 0 } else { 5 }",
            "amount > limit",
            false,
            Some("limit"),
        ),
        (
            "    let limit = 100;\n    if amount >= limit { 0 } else { 5 }",
            "amount >= limit",
            true,
            Some("limit"),
        ),
        (
            "    let limit = 100;\n    if limit < amount { 0 } else { 5 }",
            "limit < amount",
            false,
            Some("limit"),
        ),
        (
            "    let limit = 100;\n    if limit <= amount { 0 } else { 5 }",
            "limit <= amount",
            true,
            Some("limit"),
        ),
        // #4270: only a local the evaluator folds orients the predicate;
        // an input-derived left-hand local stays a static limitation.
        (
            "    let limit = amount / 2 + 50;\n    if limit < amount { 0 } else { 5 }",
            "limit < amount",
            false,
            None,
        ),
        (
            "    let limit = 100; if amount > limit { 0 } else { 5 }",
            "amount > limit",
            false,
            None,
        ),
        (
            "    let limit = amount / 2 + 50;\n    if amount > limit { 0 } else { 5 }",
            "amount > limit",
            false,
            None,
        ),
    ];
    for (body, subject, inclusive, token) in shapes {
        let fee = |amount: u64| {
            let taken = if inclusive {
                amount >= 100
            } else {
                amount > 100
            };
            if taken { 0 } else { 5 }
        };
        for boundary_input in [None, Some(99_u64), Some(101), Some(100)] {
            let prod_src = format!("pub fn fee(amount: u64) -> u64 {{\n{body}\n}}\n");
            let boundary_test = boundary_input.map_or_else(String::new, |input| {
                format!(
                    "#[test]\nfn near_boundary() {{ assert_eq!(fee({input}), {}); }}\n",
                    fee(input)
                )
            });
            let tests_src = format!(
                "#[test]\nfn low() {{ assert_eq!(fee(50), 5); }}\n#[test]\nfn high() {{ assert_eq!(fee(200), 0); }}\n{boundary_test}"
            );
            let index = index_from_files(&[
                (PathBuf::from("src/lib.rs"), prod_src.as_str()),
                (PathBuf::from("tests/fee.rs"), tests_src.as_str()),
            ])?;
            let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
            let predicate = seams
                .iter()
                .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
                .ok_or_else(|| format!("expected a predicate seam for `{subject}`"))?;
            if predicate.expression().trim() != subject {
                return Err(format!(
                    "fixture parsed the wrong subject: `{}`",
                    predicate.expression()
                ));
            }
            let evidence = evidence_for_seam(predicate, &index);
            if evidence.related_tests.len() < 2 {
                return Err(format!(
                    "`{subject}` fixture should relate the value tests, got {:?}",
                    evidence.related_tests
                ));
            }
            let missing: Vec<&str> = evidence
                .missing_discriminators
                .iter()
                .map(|fact| fact.value.as_str())
                .collect();
            let class = crate::analysis::seam_classification::classify_seam(predicate, &evidence);
            let label = format!("`{subject}` ({body:?}) with boundary input {boundary_input:?}");
            match token {
                None => {
                    if !missing.is_empty()
                        || class == SeamGripClass::StronglyGripped
                        || evidence.activate.state != StageState::Unknown
                    {
                        return Err(format!(
                            "{label} must stay a static limitation, got {} {missing:?}",
                            class.as_str()
                        ));
                    }
                }
                Some(_) if boundary_input == Some(100) => {
                    if !missing.is_empty() || class != SeamGripClass::StronglyGripped {
                        return Err(format!(
                            "{label} should be strongly gripped with nothing missing, got {} {missing:?}",
                            class.as_str()
                        ));
                    }
                }
                Some(token) => {
                    if missing != [format!("{token} (equality boundary)")]
                        || class == SeamGripClass::StronglyGripped
                    {
                        return Err(format!(
                            "{label} must name `{token}` as the missing boundary, got {} {missing:?}",
                            class.as_str()
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// #4228 review: a reversed negative or char literal is named whole, and
/// a same-named local declared only after the predicate does not hide the
/// constant the predicate compares.
#[test]
fn given_whole_literal_or_later_shadow_when_test_hits_boundary_then_grip_closes()
-> Result<(), String> {
    // (production source, compared subject, off-boundary call, boundary
    // call, missing token).
    let cases = [
        (
            "pub fn fee(amount: i64) -> u64 {\n    if -100 < amount { 0 } else { 5 }\n}\n",
            "-100 < amount",
            "fee(-99)",
            "fee(-100)",
            "-100",
        ),
        // #4271: a decimal boundary is read whole, so a test at `1.2`
        // does not stand in for the boundary `1.5`.
        (
            "pub fn fee(amount: f64) -> u64 {\n    if amount > 1.5 { 0 } else { 5 }\n}\n",
            "amount > 1.5",
            "fee(1.2)",
            "fee(1.5)",
            "1.5",
        ),
        // A suffixed decimal keeps its fraction too: `fee(1.0)` does not
        // hit `1.5f64`.
        (
            "pub fn fee(amount: f64) -> u64 {\n    if amount > 1.5f64 { 0 } else { 5 }\n}\n",
            "amount > 1.5f64",
            "fee(1.0)",
            "fee(1.5)",
            "1.5",
        ),
        // A type suffix is not a second literal: `9.5f64` is 9.5, not 64,
        // and `99u32` is 99, not 32.
        (
            "pub fn fee(amount: f64) -> u64 {\n    if amount > 9.5f64 { 0 } else { 5 }\n}\n",
            "amount > 9.5f64",
            "fee(64)",
            "fee(9.5)",
            "9.5",
        ),
        (
            "pub fn fee(amount: u32) -> u64 {\n    if amount > 99u32 { 0 } else { 5 }\n}\n",
            "amount > 99u32",
            "fee(32)",
            "fee(99)",
            "99",
        ),
        (
            "pub fn fee(amount: f64) -> u64 {\n    if 1.5f64 < amount { 0 } else { 5 }\n}\n",
            "1.5f64 < amount",
            "fee(1.0)",
            "fee(1.5)",
            "1.5",
        ),
        (
            "pub fn fee(amount: f64) -> u64 {\n    if -1.5 < amount { 0 } else { 5 }\n}\n",
            "-1.5 < amount",
            "fee(-1.2)",
            "fee(-1.5)",
            "-1.5",
        ),
        (
            "pub fn fee(grade: char) -> u64 {\n    if 'm' < grade { 0 } else { 5 }\n}\n",
            "'m' < grade",
            "fee('n')",
            "fee('m')",
            "'m'",
        ),
        (
            "const LIMIT: u64 = 100;\npub fn fee(amount: u64) -> u64 {\n    let charged = if amount > LIMIT { 0 } else { 5 };\n    let LIMIT = 200;\n    charged + LIMIT - LIMIT\n}\n",
            "amount > LIMIT",
            "fee(101)",
            "fee(100)",
            "LIMIT",
        ),
    ];
    for (prod_src, subject, off_call, at_call, token) in cases {
        for (call, expect_closed) in [(off_call, false), (at_call, true)] {
            let tests_src = format!(
                "#[test]\nfn far() {{ assert_eq!({far}, 5); }}\n#[test]\nfn boundary() {{ assert_eq!({call}, {expected}); }}\n",
                expected = if expect_closed { 5 } else { 0 },
                far = off_call
                    .replace("-99", "-150")
                    .replace("'n'", "'a'")
                    .replace("101", "50"),
            );
            let index = index_from_files(&[
                (PathBuf::from("src/lib.rs"), prod_src),
                (PathBuf::from("tests/fee.rs"), tests_src.as_str()),
            ])?;
            let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
            let predicate = seams
                .iter()
                .find(|seam| {
                    seam.kind() == SeamKind::PredicateBoundary
                        && seam.expression().contains(subject)
                })
                .ok_or_else(|| format!("expected a predicate seam for `{subject}`"))?;
            let evidence = evidence_for_seam(predicate, &index);
            if evidence.related_tests.is_empty() {
                return Err(format!("`{subject}` fixture should relate its tests"));
            }
            let missing: Vec<&str> = evidence
                .missing_discriminators
                .iter()
                .map(|fact| fact.value.as_str())
                .collect();
            let class = crate::analysis::seam_classification::classify_seam(predicate, &evidence);
            if expect_closed {
                if !missing.is_empty() {
                    return Err(format!(
                        "`{subject}` with {call} must close, got {} {missing:?}",
                        class.as_str()
                    ));
                }
            } else if missing != [format!("{token} (equality boundary)")]
                || class == SeamGripClass::StronglyGripped
            {
                return Err(format!(
                    "`{subject}` with {call} must name `{token}` as missing, got {} {missing:?}",
                    class.as_str()
                ));
            }
        }
    }
    Ok(())
}

/// #6677: dropping `call_presence` for a consumed call must leave the
/// consumer's own seam to carry the behavior. The shape is rust-hex's
/// `serialize_upper`: a let-bound call feeding a tail call. An exact output
/// assertion grips that tail; an `is_empty` check does not.
#[test]
fn given_consumed_call_when_consumer_tail_is_asserted_then_consumer_seam_carries_the_grip()
-> Result<(), String> {
    let prod_src = "pub fn upper_hex(data: &[u8]) -> String {\n    let s = encode_upper(data);\n    finish(&s)\n}\n";
    for (assertion, expect_strong) in [
        ("assert_eq!(upper_hex(&[1, 10]), \"010A\");", true),
        ("assert!(!upper_hex(&[1, 10]).is_empty());", false),
    ] {
        let tests_src = format!("#[test]\nfn upper() {{ {assertion} }}\n");
        let index = index_from_files(&[
            (PathBuf::from("src/lib.rs"), prod_src),
            (PathBuf::from("tests/hex.rs"), tests_src.as_str()),
        ])?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let consumed = seams.iter().find(|seam| {
            seam.kind() == SeamKind::CallPresence
                && seam.expression().trim() == "encode_upper(data)"
        });
        if let Some(seam) = consumed {
            return Err(format!("consumed call kept a call_presence seam: {seam:?}"));
        }
        let consumer = seams
            .iter()
            .find(|seam| seam.kind() == SeamKind::ReturnValue)
            .ok_or_else(|| format!("expected the tail's return_value seam, got {seams:?}"))?;
        if consumer.expression().trim() != "finish(&s)" {
            return Err(format!(
                "fixture parsed the wrong consumer: `{}`",
                consumer.expression()
            ));
        }
        let evidence = evidence_for_seam(consumer, &index);
        if evidence.related_tests.is_empty() {
            return Err(format!("`{assertion}` should relate to the consumer seam"));
        }
        let class = crate::analysis::seam_classification::classify_seam(consumer, &evidence);
        if (class == SeamGripClass::StronglyGripped) != expect_strong {
            return Err(format!(
                "`{assertion}` graded the consumer {}, expected strongly gripped: {expect_strong}",
                class.as_str()
            ));
        }
    }
    Ok(())
}

#[test]
fn given_boundary_seam_when_test_uses_equal_value_and_exact_assertion_then_discriminate_evidence_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn equality_boundary_returns_discount() {
    assert_eq!(discounted_total(100, 100), 90);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate seam".to_string())?;

    let evidence = evidence_for_seam(predicate, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "expected discriminate=Yes, got {} ({})",
            evidence.discriminate.state.as_str(),
            evidence.discriminate.summary
        ));
    }
    assert!(
        evidence.missing_discriminators.is_empty(),
        "equal boundary arguments should satisfy the missing-discriminator hypothesis: {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_boundary_seam_when_parameter_operands_are_called_with_equal_strings_then_missing_discriminator_is_cleared()
-> Result<(), String> {
    let prod = PathBuf::from("src/similarity.rs");
    let prod_src = r#"
pub fn similarity_key_contains(haystack: &str, needle: &str) -> bool {
    haystack == needle || haystack.contains(needle)
}
"#;
    let tests = PathBuf::from("tests/similarity_tests.rs");
    let tests_src = r#"
#[test]
fn exact_similarity_key_matches() {
    assert!(similarity_key_contains("apply_discount", "apply_discount"));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/similarity.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary && s.expression().contains("haystack == needle")
        })
        .ok_or_else(|| "expected equality predicate seam".to_string())?;

    let evidence = evidence_for_seam(predicate, &index);

    assert!(
        evidence.missing_discriminators.is_empty(),
        "equal string boundary arguments should clear the missing-discriminator hypothesis: {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_error_variant_seam_when_test_only_asserts_is_err_then_discriminate_evidence_is_weak()
-> Result<(), String> {
    let prod = PathBuf::from("src/parse.rs");
    let prod_src = r#"
pub enum AuthError { RevokedToken, Expired }

pub fn parse(value: &str) -> Result<i32, AuthError> {
    if value.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok(0)
}
"#;
    let tests = PathBuf::from("tests/parse_tests.rs");
    let tests_src = r#"
#[test]
fn parse_rejects_empty() {
    assert!(parse("").is_err());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parse.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ErrorVariant)
        .ok_or_else(|| "expected error_variant seam".to_string())?;
    assert_eq!(
        error_seam.required_discriminator(),
        &RequiredDiscriminator::ErrorVariant {
            variant: "AuthError::RevokedToken".to_string(),
        }
    );

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state != StageState::Weak
        && evidence.discriminate.state != StageState::Unknown
    {
        return Err(format!(
            "expected discriminate=Weak|Unknown for is_err-only oracle, got {}",
            evidence.discriminate.state.as_str()
        ));
    }
    Ok(())
}

#[test]
fn given_error_variant_seam_when_test_asserts_exact_variant_then_discriminate_evidence_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/parse.rs");
    let prod_src = r#"
pub enum AuthError { RevokedToken, Expired }

pub fn parse(value: &str) -> Result<i32, AuthError> {
    if value.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok(0)
}
"#;
    let tests = PathBuf::from("tests/parse_tests.rs");
    let tests_src = r#"
#[test]
fn parse_returns_revoked_token_on_empty() {
    assert!(matches!(parse(""), Err(AuthError::RevokedToken)));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parse.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ErrorVariant)
        .ok_or_else(|| "expected error_variant seam".to_string())?;

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "expected discriminate=Yes for matches!(...AuthError::RevokedToken), got {} ({})",
            evidence.discriminate.state.as_str(),
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

#[test]
fn given_opaque_error_variant_without_payload_evidence_then_discrimination_stays_fail_closed()
-> Result<(), String> {
    let seam = crate::analysis::seams::RepoSeam::new(
        "src/parse.rs",
        "parse",
        SeamKind::ErrorVariant,
        0,
        1,
        "return Err(make_error(reason));",
        RequiredDiscriminator::ErrorVariant {
            variant: "return Err(make_error(reason));".to_string(),
        },
        ExpectedSink::ReturnValue,
    );

    assert!(!super::error_variant_oracle_matches_seam_variant(
        &seam,
        "assert_eq!(result, Err(make_error(reason)));"
    ));
    Ok(())
}

#[test]
fn given_boxed_wrapper_seam_when_seam_carries_no_variant_identity_then_variant_authority_stays_fail_closed()
-> Result<(), String> {
    // #3700: the diff-mode wrapper credit flows through the ErrorPath family
    // fall-through, not through this repo-mode variant authority. The wrapper
    // seam expression carries no parseable variant identity, so the authority
    // must refuse to bind a downcast oracle — including the exact variant the
    // wrapper really propagates. If this binding ever starts returning true
    // for an unparseable wrapper identity, the fail-closed boundary has moved.
    let seam = crate::analysis::seams::RepoSeam::new(
        "src/lib.rs",
        "parse_summary",
        SeamKind::ErrorVariant,
        0,
        1,
        "try_parse_summary(raw).map_err(Into::into)",
        RequiredDiscriminator::ErrorVariant {
            variant: "try_parse_summary(raw).map_err(Into::into)".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    assert!(!super::error_variant_oracle_matches_seam_variant(
        &seam,
        "matches!(error.downcast_ref::<ParseSummaryError>(), Some(ParseSummaryError::MalformedSource))"
    ));

    // Positive control: the same downcast oracle binds once the seam carries
    // the producer-resolved variant identity of the typed callee.
    let typed_seam = crate::analysis::seams::RepoSeam::new(
        "src/lib.rs",
        "try_parse_summary",
        SeamKind::ErrorVariant,
        0,
        1,
        "return Err(ParseSummaryError::MalformedSource);",
        RequiredDiscriminator::ErrorVariant {
            variant: "ParseSummaryError::MalformedSource".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    assert!(super::error_variant_oracle_matches_seam_variant(
        &typed_seam,
        "matches!(error.downcast_ref::<ParseSummaryError>(), Some(ParseSummaryError::MalformedSource))"
    ));
    Ok(())
}

#[test]
fn given_error_constructor_payload_seam_when_test_asserts_exact_payload_then_discriminate_evidence_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/entry_validation.rs");
    let prod_src = r#"
#[derive(Debug, PartialEq, Eq)]
pub struct CargoAllowError(String);

impl CargoAllowError {
    pub fn new(message: String) -> Self {
        Self(message)
    }
}

pub fn validate_allow_entry_identity(id: &str, already_seen: bool) -> Result<(), CargoAllowError> {
    if already_seen {
        return Err(CargoAllowError::new(format!("duplicate allow id `{}`", id)));
    }
    Ok(())
}
"#;
    let tests = PathBuf::from("tests/entry_validation_tests.rs");
    let tests_src = r#"
use entry_validation::{CargoAllowError, validate_allow_entry_identity};

#[test]
fn duplicate_allow_id_reports_exact_error_payload() {
    let duplicate_id = "duplicate";
    let err = validate_allow_entry_identity(duplicate_id, true)
        .expect_err("duplicate allow ids should fail identity validation");
    assert_eq!(
        err,
        CargoAllowError::new(format!("duplicate allow id `{}`", duplicate_id))
    );
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/entry_validation.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ErrorVariant
                && seam.expression().contains("CargoAllowError::new")
        })
        .ok_or_else(|| "expected CargoAllowError::new error_variant seam".to_string())?;

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "expected discriminate=Yes for exact constructor payload assertion, got {} ({})",
            evidence.discriminate.state.as_str(),
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

#[test]
fn given_tuple_variant_seam_when_test_asserts_same_payload_then_discriminate_evidence_is_yes()
-> Result<(), String> {
    // #3244 review: end-to-end positive for the tuple-variant payload guard.
    // The seam constructs `LedgerError::InsufficientFunds("account 42")`;
    // the oracle must observe the same variant with the same payload.
    let prod = PathBuf::from("src/ledger.rs");
    let prod_src = r#"
#[derive(Debug, PartialEq, Eq)]
pub enum LedgerError { InsufficientFunds(String), Unknown }

pub fn withdraw(balance: i32) -> Result<i32, LedgerError> {
    if balance < 0 {
        return Err(LedgerError::InsufficientFunds("account 42".to_string()));
    }
    Ok(balance)
}
"#;
    let tests = PathBuf::from("tests/ledger_tests.rs");
    let tests_src = r#"
use ledger::{LedgerError, withdraw};

#[test]
fn negative_balance_reports_the_frozen_account() {
    let err = withdraw(-1).expect_err("negative balance must fail");
    assert_eq!(err, LedgerError::InsufficientFunds("account 42".to_string()));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/ledger.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ErrorVariant && seam.expression().contains("InsufficientFunds")
        })
        .ok_or_else(|| "expected InsufficientFunds error_variant seam".to_string())?;

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "expected discriminate=Yes for exact tuple-variant payload assertion, got {} ({})",
            evidence.discriminate.state.as_str(),
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

#[test]
fn given_tuple_variant_seam_when_test_asserts_wrong_payload_then_credit_is_withheld()
-> Result<(), String> {
    // #3244 review: the negative codex demanded. Same variant identity, wrong
    // payload literal — identity coincidence must not receive discriminating
    // credit through the variant-identity route.
    let prod = PathBuf::from("src/ledger.rs");
    let prod_src = r#"
#[derive(Debug, PartialEq, Eq)]
pub enum LedgerError { InsufficientFunds(String), Unknown }

pub fn withdraw(balance: i32) -> Result<i32, LedgerError> {
    if balance < 0 {
        return Err(LedgerError::InsufficientFunds("account 42".to_string()));
    }
    Ok(balance)
}
"#;
    let tests = PathBuf::from("tests/ledger_tests.rs");
    let tests_src = r#"
use ledger::{LedgerError, withdraw};

#[test]
fn negative_balance_reports_some_frozen_account() {
    let err = withdraw(-1).expect_err("negative balance must fail");
    assert_eq!(err, LedgerError::InsufficientFunds("account 99".to_string()));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/ledger.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ErrorVariant && seam.expression().contains("InsufficientFunds")
        })
        .ok_or_else(|| "expected InsufficientFunds error_variant seam".to_string())?;

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state == StageState::Yes {
        return Err(format!(
            "wrong-payload tuple-variant assertion must not be discriminating credit, summary: {}",
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

#[test]
fn error_constructor_payload_match_requires_same_constructor_and_literal() -> Result<(), String> {
    let seam = r#"return Err(CargoAllowError::new(format!("duplicate allow id `{}`", id)));"#;
    let matching_oracle =
        r#"assert_eq!(err, CargoAllowError::new(format!("duplicate allow id `{}`", id)));"#;
    if !error_constructor_payload_oracle_matches_seam(seam, matching_oracle) {
        return Err("same constructor and payload literal should match".to_string());
    }

    let different_payload =
        r#"assert_eq!(err, CargoAllowError::new(format!("unknown allow id `{}`", id)));"#;
    if error_constructor_payload_oracle_matches_seam(seam, different_payload) {
        return Err("different payload literal must not match".to_string());
    }

    let different_constructor =
        r#"assert_eq!(err, OtherAllowError::new(format!("duplicate allow id `{}`", id)));"#;
    if error_constructor_payload_oracle_matches_seam(seam, different_constructor) {
        return Err("different constructor path must not match".to_string());
    }
    let assertion_message_only = r#"assert_eq!(err, CargoAllowError::new(format!("unknown allow id `{}`", id)), "duplicate allow id `{}`");"#;
    if error_constructor_payload_oracle_matches_seam(seam, assertion_message_only) {
        return Err("assertion message literals must not satisfy constructor payload".to_string());
    }

    let multi_arg_seam =
        r#"return Err(CargoAllowError::new("E_DUPLICATE", "duplicate allow id"));"#;
    let partially_shared_multi_arg =
        r#"assert_eq!(err, CargoAllowError::new("E_DUPLICATE", "unknown allow id"));"#;
    if error_constructor_payload_oracle_matches_seam(multi_arg_seam, partially_shared_multi_arg) {
        return Err("partially shared constructor literals must not match".to_string());
    }
    Ok(())
}

#[test]
fn given_string_error_payload_seam_when_test_asserts_exact_err_then_discriminate_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/artifact_sample_schema_support.rs");
    let prod_src = r#"
pub fn schema_covers_sample_value(path: &str, missing: &[&str]) -> Result<(), String> {
    if !missing.is_empty() {
        return Err(format!(
            "{path} is missing schema-required keys: {}",
            missing.join(", ")
        ));
    }
    Ok(())
}
"#;
    let tests = PathBuf::from("tests/artifact_sample_schema_support_tests.rs");
    let tests_src = r#"
use artifact_sample_schema_support::schema_covers_sample_value;

#[test]
fn artifact_sample_validator_reports_object_shape_errors() {
    assert_eq!(
        schema_covers_sample_value("$", &["name"]),
        Err("$ is missing schema-required keys: name".to_string())
    );
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(
        &[PathBuf::from("src/artifact_sample_schema_support.rs")],
        &index,
    );
    let error_seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ErrorVariant
                && seam.expression().contains("schema-required keys")
        })
        .ok_or_else(|| "expected string payload error_variant seam".to_string())?;

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "expected discriminate=Yes for exact Err(String) payload assertion, got {} ({})",
            evidence.discriminate.state.as_str(),
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

#[test]
fn given_bound_string_error_payload_assertion_then_discriminate_is_yes() -> Result<(), String> {
    let prod = PathBuf::from("src/artifact_sample_schema_support.rs");
    let prod_src = r#"
pub fn schema_covers_sample_value(path: &str, reference: &str) -> Result<(), String> {
    return Err(format!("{path} schema uses non-local ref {reference}"));
}
"#;
    let tests = PathBuf::from("tests/artifact_sample_schema_support_tests.rs");
    let tests_src = r#"
use artifact_sample_schema_support::schema_covers_sample_value;

#[test]
fn artifact_sample_validator_reports_ref_errors() {
    let path = "$";
    let reference = "other.json";
    let err = schema_covers_sample_value(path, reference)
        .expect_err("non-local schema refs should fail validation");
    assert_eq!(err, format!("{path} schema uses non-local ref {reference}"));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(
        &[PathBuf::from("src/artifact_sample_schema_support.rs")],
        &index,
    );
    let error_seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ErrorVariant
                && seam.expression().contains("schema uses non-local ref")
        })
        .ok_or_else(|| "expected string payload error_variant seam".to_string())?;

    let evidence = evidence_for_seam(error_seam, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "expected discriminate=Yes for bound exact string payload assertion, got {} ({})",
            evidence.discriminate.state.as_str(),
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

#[test]
fn string_error_payload_match_ignores_assertion_message_and_thin_templates() -> Result<(), String> {
    let seam =
        r#"return Err(format!("{path} is missing schema-required keys: {}", missing.join(", ")));"#;
    let matching_oracle =
        r#"assert_eq!(validate(), Err("$ is missing schema-required keys: name".to_string()));"#;
    if !error_string_payload_oracle_matches_seam(seam, matching_oracle) {
        return Err("format payload should match concrete asserted Err string".to_string());
    }

    let assertion_message_only = r#"assert_eq!(validate(), Err("$ has unrelated error".to_string()), "$ is missing schema-required keys: name");"#;
    if error_string_payload_oracle_matches_seam(seam, assertion_message_only) {
        return Err("assertion message must not satisfy string error payload".to_string());
    }

    let thin_template = r#"return Err(format!("{}"));"#;
    let observed = r#"assert_eq!(validate(), Err("anything".to_string()));"#;
    if error_string_payload_oracle_matches_seam(thin_template, observed) {
        return Err("format templates without meaningful fixed text must fail closed".to_string());
    }
    Ok(())
}

#[test]
fn string_error_payload_match_accepts_multiline_any_of_assertion() -> Result<(), String> {
    let seam = r#"return Err(format!(
            "{path} did not match any anyOf branch: {}",
            errors.join("; ")
        ))"#;
    let matching_oracle = r##"assert_eq!(
            schema_covers_sample_value(&any_of_schema, &any_of_schema, &json_value(r#""check""#), "$.mode"),
            Err("$.mode did not match any anyOf branch: $.mode has value \"check\", expected const \"allow\"; $.mode has value \"check\", expected const \"audit\"".to_string())
        );"##;
    if !error_string_payload_oracle_matches_seam(seam, matching_oracle) {
        return Err("real cargo-allow anyOf payload assertion should match".to_string());
    }
    Ok(())
}

#[test]
fn string_error_payload_match_requires_exact_plain_payload() -> Result<(), String> {
    let seam = r#"return Err("permission denied".to_string());"#;
    let containing_oracle = r#"assert_eq!(validate(), Err("not permission denied".to_string()));"#;
    if error_string_payload_oracle_matches_seam(seam, containing_oracle) {
        return Err("plain error payloads must not match by substring".to_string());
    }

    let exact_oracle = r#"assert_eq!(validate(), Err("permission denied".to_string()));"#;
    if !error_string_payload_oracle_matches_seam(seam, exact_oracle) {
        return Err("plain error payloads should still match exact assertions".to_string());
    }
    Ok(())
}

#[test]
fn string_error_payload_match_fails_closed_for_unmatched_payload_shapes() -> Result<(), String> {
    let cases = [
        (
            "non Err seam",
            r#"return Ok(());"#,
            r#"assert_eq!(validate(), Err("permission denied".to_string()));"#,
            false,
        ),
        (
            "oracle without payload literal",
            r#"return Err("permission denied".to_string());"#,
            r#"assert!(validate().is_err());"#,
            false,
        ),
        (
            "missing required format fragment",
            r#"return Err(format!("schema-required {path} keys missing"));"#,
            r#"assert_eq!(validate(), Err("schema-required $".to_string()));"#,
            false,
        ),
        (
            "first required format fragment absent",
            r#"return Err(format!("schema-required {path} keys missing"));"#,
            r#"assert_eq!(validate(), Err("prefix $ keys missing".to_string()));"#,
            false,
        ),
        (
            "shared delimiter literal is auxiliary",
            r#"return Err(format!("left payload {}", values.join(", ")));"#,
            r#"assert_eq!(validate(), Err(format!("right payload {}", values.join(", "))));"#,
            false,
        ),
        (
            "leading fixed fragment is anchored",
            r#"return Err(format!("permission denied: {reason}"));"#,
            r#"assert_eq!(validate(), Err("not permission denied: root".to_string()));"#,
            false,
        ),
        (
            "trailing fixed fragment is anchored",
            r#"return Err(format!("{path} permission denied"));"#,
            r#"assert_eq!(validate(), Err("$.mode permission denied extra".to_string()));"#,
            false,
        ),
        (
            "leading placeholder can precede fixed text",
            r#"return Err(format!("{path} schema uses non-local ref {reference}"));"#,
            r#"assert_eq!(validate(), Err("$ schema uses non-local ref other.json".to_string()));"#,
            true,
        ),
        (
            "escaped braces remain fixed text",
            r#"return Err(format!("schema {{required}} {path} keys missing"));"#,
            r#"assert_eq!(validate(), Err("schema {required} $.mode keys missing".to_string()));"#,
            true,
        ),
    ];
    for (label, seam, oracle, expected) in cases {
        let actual = error_string_payload_oracle_matches_seam(seam, oracle);
        if actual != expected {
            return Err(format!(
                "{label}: expected {expected}, got {actual} for seam {seam:?} and oracle {oracle:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn given_side_effect_seam_when_no_effect_observer_exists_then_observe_evidence_is_weak_or_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/publish.rs");
    // The production function calls `service.publish(...)` — a method
    // whose name matches `is_effect_call_name`, so the parser emits
    // a side_effect probe shape on the call site.
    let prod_src = r#"
pub struct Service;
pub struct Event;

impl Service {
    pub fn publish(&mut self, _event: Event) {}
}

pub fn publish_message(service: &mut Service, event: Event) {
    service.publish(event);
}
"#;
    let tests = PathBuf::from("tests/publish_tests.rs");
    // Test reaches `publish_message` but does not observe the
    // side-effect (no mock, no assertion that the publish happened).
    let tests_src = r#"
#[test]
fn publish_runs_without_panic() {
    let mut service = Service;
    publish_message(&mut service, Event);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/publish.rs")], &index);
    let side_effect = seams
        .iter()
        .find(|s| s.kind() == SeamKind::SideEffect)
        .ok_or_else(|| {
            format!(
                "expected side_effect seam, got kinds: {:?}",
                seams.iter().map(|s| s.kind().as_str()).collect::<Vec<_>>()
            )
        })?;

    let evidence = evidence_for_seam(side_effect, &index);
    match evidence.observe.state {
        StageState::No | StageState::Weak | StageState::Unknown => Ok(()),
        other => Err(format!(
            "expected observe in {{No, Weak, Unknown}} for side-effect with no observer, got {}",
            other.as_str()
        )),
    }
}

#[test]
fn given_side_effect_seam_when_event_assertion_exists_then_oracle_observes_effect()
-> Result<(), String> {
    let prod = PathBuf::from("src/publish.rs");
    let prod_src = r#"
pub struct Service;
pub struct Event;

impl Service {
    pub fn publish(&mut self, _event: Event) {}
}

pub fn publish_message(service: &mut Service, event: Event) {
    service.publish(event);
}
"#;
    let tests = PathBuf::from("tests/publish_tests.rs");
    let tests_src = r#"
#[test]
fn publish_records_event() {
    let mut service = Service;
    publish_message(&mut service, Event);
    assert!(service.published_events().contains(&"message"));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/publish.rs")], &index);
    let side_effect = seams
        .iter()
        .find(|s| s.kind() == SeamKind::SideEffect)
        .ok_or_else(|| "expected side_effect seam".to_string())?;

    let evidence = evidence_for_seam(side_effect, &index);
    assert_eq!(evidence.observe.state, StageState::Yes);
    assert_eq!(evidence.propagate.state, StageState::Yes);
    assert_eq!(evidence.discriminate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.oracle_kind == OracleKind::MockExpectation)
    );
    Ok(())
}

#[test]
fn given_opaque_helper_when_values_cannot_be_seen_then_evidence_records_static_limitation()
-> Result<(), String> {
    // Test reaches the owner only through a helper, so no concrete
    // activation values are visible. Activation should not be Yes.
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
fn make_input() -> (i32, i32) { (50, 100) }

#[test]
fn helper_path_runs() {
    let (a, t) = make_input();
    let _ = discounted_total(a, t);
    assert!(true);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate seam".to_string())?;

    let evidence = evidence_for_seam(predicate, &index);
    if evidence.activate.state == StageState::Yes {
        return Err(format!(
            "expected activate != Yes for helper-supplied values, got {} ({})",
            evidence.activate.state.as_str(),
            evidence.activate.summary
        ));
    }
    Ok(())
}

#[test]
fn evidence_for_seams_is_deterministic_across_input_order() -> Result<(), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn boundary_case() {
    assert_eq!(discounted_total(100, 100), 90);
}
#[test]
fn below_case() {
    assert_eq!(discounted_total(50, 100), 50);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let mut seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let forward_ids: Vec<String> = evidence_for_seams(&seams, &index)
        .iter()
        .map(|e| e.seam_id.as_str().to_string())
        .collect();
    seams.reverse();
    let reversed_ids: Vec<String> = evidence_for_seams(&seams, &index)
        .iter()
        .map(|e| e.seam_id.as_str().to_string())
        .collect();
    if forward_ids != reversed_ids {
        return Err(format!(
            "evidence order is not stable:\n  forward: {forward_ids:?}\n  reversed: {reversed_ids:?}"
        ));
    }
    Ok(())
}

#[test]
fn evidence_cost_trace_collection_does_not_change_evidence_bytes() -> Result<(), String> {
    // #9575: the per-seam cost trace is measurement only. Evidence with
    // collection on must serialize byte-identically to evidence with it
    // off, in the same order.
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn boundary_case() {
    assert_eq!(discounted_total(100, 100), 90);
}
#[test]
fn below_case() {
    assert_eq!(discounted_total(50, 100), 50);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    if seams.is_empty() {
        return Err("fixture produced no seams".to_string());
    }
    let off = EvidencePass::new(&index).evidence_for_traced(&seams, false);
    let on = EvidencePass::new(&index).evidence_for_traced(&seams, true);
    let off_bytes = serde_json::to_string(&off).map_err(|err| err.to_string())?;
    let on_bytes = serde_json::to_string(&on).map_err(|err| err.to_string())?;
    if off_bytes != on_bytes {
        return Err("cost trace collection changed evidence bytes".to_string());
    }
    Ok(())
}

#[test]
fn seam_cost_trace_aggregates_occupancy_window_and_tokens() {
    let record = |seam_id: &str, ms: u64, worker: Option<usize>| SeamCostRecord {
        seam_id: seam_id.to_string(),
        duration: Duration::from_millis(ms),
        worker,
    };
    let records = vec![
        record("src/a.rs::first", 10, Some(1)),
        record("src/a.rs::second", 30, Some(0)),
        record("src/b.rs::third seam", 20, Some(1)),
        record("src/b.rs::fourth", 40, None),
    ];
    let occupancy = worker_occupancy(&records);
    assert_eq!(occupancy.len(), 3);
    // Busiest first; the two 30ms workers tie-break by worker index.
    assert_eq!(occupancy[0], (None, 1, Duration::from_millis(40)));
    assert_eq!(occupancy[1], (Some(0), 1, Duration::from_millis(30)));
    assert_eq!(occupancy[2], (Some(1), 2, Duration::from_millis(30)));
    assert_eq!(
        trace_token("src/b.rs::third seam", 96),
        "src/b.rs::third_seam"
    );
    assert_eq!(trace_token("abcdef", 3), "abc");
    let trace = SeamCostTrace::default();
    trace.record("src/a.rs::first", Duration::from_millis(5), Some(0));
    trace.record("src/a.rs::second", Duration::from_millis(6), Some(0));
    let stored = trace.records();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1].seam_id, "src/a.rs::second");
}

#[test]
fn seam_cost_trace_emission_names_phases_window_and_memo() {
    // More records than the last-window cap, across two workers, so the
    // emitted phases must prove the window boundary and worker split.
    // Removing emit_seam_cost_trace empties the recording and fails here.
    let records: Vec<SeamCostRecord> = (0..20)
        .map(|index| SeamCostRecord {
            seam_id: format!("src/w.rs::seam{index:02}"),
            duration: Duration::from_millis(index as u64 + 1),
            worker: Some(index % 2),
        })
        .collect();
    let memo = crate::analysis::syntax::run_memo::MemoStats {
        hits: 11,
        misses: 3,
    };
    let (_, phases) = crate::analysis::resource_cost::record_latency_phases(|| {
        emit_seam_cost_trace(&records, memo, Duration::from_millis(210));
    });
    let by_phase = |name: &str| {
        phases
            .iter()
            .filter(|phase| phase.phase == name)
            .map(|phase| phase.status.clone())
            .collect::<Vec<_>>()
    };
    let durations = by_phase("evidence_seam_durations");
    assert_eq!(durations.len(), 1, "{phases:?}");
    assert!(durations[0].contains("seams_20_"), "{}", durations[0]);
    let occupancy = by_phase("evidence_worker_occupancy");
    assert_eq!(occupancy.len(), 3, "{phases:?}");
    assert!(
        occupancy
            .iter()
            .any(|s| s.contains("summary_workers_2_seams_20")),
        "{occupancy:?}"
    );
    let worker_seams: usize = occupancy
        .iter()
        .filter(|s| s.starts_with("worker_"))
        .filter_map(|s| {
            s.split("_seams_")
                .nth(1)?
                .split('_')
                .next()?
                .parse::<usize>()
                .ok()
        })
        .sum();
    assert_eq!(worker_seams, 20);
    let window = by_phase("evidence_last_window");
    assert_eq!(window.len(), 1, "{phases:?}");
    assert!(window[0].starts_with("last_16_"), "{}", window[0]);
    assert!(window[0].contains("seam04"), "{}", window[0]);
    assert!(window[0].contains("seam19"), "{}", window[0]);
    assert!(!window[0].contains("seam03"), "{}", window[0]);
    let memo_lines = by_phase("evidence_run_memo");
    assert_eq!(memo_lines, vec!["hits_11_misses_3".to_string()]);
}

#[test]
fn evidence_pass_scans_each_test_body_once_not_once_per_oracle_ask() -> Result<(), String> {
    // The seam pass asks the shadow check about the same test bodies again and
    // again (per seam, stage and oracle). A worker's run memo must absorb the
    // repeats: the item-syntax prefilter runs once per distinct body (#13577).
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn boundary_case() {
    assert_eq!(discounted_total(100, 100), 90);
    assert_eq!(discounted_total(101, 100), 91);
}
#[test]
fn below_case() {
    assert_eq!(discounted_total(50, 100), 50);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    // Independent reference: the distinct test bodies the pass can ask about.
    let distinct: std::collections::HashSet<&str> = index
        .tests()
        .iter()
        .filter(|test| !test.assertions.is_empty())
        .map(|test| test.body.as_str())
        .collect();
    assert_eq!(distinct.len(), 2, "fixture holds two asserting tests");
    // One worker, so the thread-local counters see every ask.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .map_err(|error| format!("pool builds: {error}"))?;
    let (asks, scans) = pool.install(|| {
        let asks = crate::analysis::classify::owner_item_ask_count();
        let scans = crate::analysis::classify::owner_item_scan_count();
        let _ = evidence_for_seams(&seams, &index);
        (
            crate::analysis::classify::owner_item_ask_count() - asks,
            crate::analysis::classify::owner_item_scan_count() - scans,
        )
    });
    assert!(
        asks > distinct.len(),
        "the pass must ask more often than there are bodies ({asks} asks)"
    );
    assert!(scans >= 1, "the prefilter ran");
    assert!(
        scans <= distinct.len(),
        "{scans} prefilter runs for {} distinct bodies over {asks} asks",
        distinct.len()
    );
    Ok(())
}

#[test]
fn evidence_for_seams_matches_single_seam_evidence_while_reusing_context() -> Result<(), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn equality_boundary_returns_discount() {
    assert_eq!(discounted_total(100, 100), 90);
}
#[test]
fn import_only_mentions_owner() {
    use crate::pricing::discounted_total;
    assert_eq!(1, 1);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let batch = evidence_for_seams(&seams, &index);

    for seam in &seams {
        let single = evidence_for_seam(seam, &index);
        let Some(from_batch) = batch.iter().find(|entry| entry.seam_id == *seam.id()) else {
            return Err(format!(
                "batch evidence missing seam {}",
                seam.id().as_str()
            ));
        };
        let single_json =
            serde_json::to_string(&single).map_err(|err| format!("encode single: {err}"))?;
        let batch_json =
            serde_json::to_string(from_batch).map_err(|err| format!("encode batch: {err}"))?;
        assert_eq!(single_json, batch_json);
    }
    Ok(())
}

#[test]
fn evidence_for_seams_shares_one_record_per_distinct_related_test() -> Result<(), String> {
    // #5341: seams relating to the same test under the same reason hold one
    // shared record, not a copy each. Keyed memoization alone would keep the
    // values equal; only pointer identity proves the memory is shared.
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}

pub fn shipping(amount: i32, threshold: i32) -> i32 {
    if amount > threshold { 0 } else { 5 }
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn equality_boundary_returns_discount() {
    assert_eq!(discounted_total(100, 100), 90);
    assert_eq!(shipping(100, 50), 0);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let batch = evidence_for_seams(&seams, &index);
    let grips: Vec<&std::sync::Arc<RelatedTestGrip>> = batch
        .iter()
        .flat_map(|evidence| evidence.related_tests.iter())
        .collect();
    let mut pairs = 0;
    for (position, left) in grips.iter().enumerate() {
        for right in &grips[position + 1..] {
            if left == right {
                pairs += 1;
                assert!(
                    std::sync::Arc::ptr_eq(left, right),
                    "equal related-test records must share one allocation"
                );
            }
        }
    }
    if pairs == 0 {
        return Err(format!(
            "fixture must relate one test to several seams; got {} grips over {} seams",
            grips.len(),
            batch.len()
        ));
    }
    Ok(())
}

#[test]
fn shared_grips_keep_each_path_spelling() -> Result<(), String> {
    // `PathBuf` equality ignores `./` segments, so these two grips compare
    // equal. Sharing them would print the first spelling for both seams.
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), "pub fn f() {}\n")])?;
    let context = CompactGripContext::new(&index);
    let grip = |file: &str| RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "f_works".to_string(),
        file: PathBuf::from(file),
        line: 3,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    };
    let plain = context.share_grip(grip("tests/f.rs"));
    let dotted = context.share_grip(grip("tests/./f.rs"));
    let again = context.share_grip(grip("tests/f.rs"));
    let dotted_again = context.share_grip(grip("tests/./f.rs"));
    assert_eq!(*plain, *dotted, "fixture spellings must compare equal");
    assert!(!std::sync::Arc::ptr_eq(&plain, &dotted));
    assert_eq!(dotted.file.as_os_str(), "tests/./f.rs");
    assert!(std::sync::Arc::ptr_eq(&plain, &again));
    assert!(
        std::sync::Arc::ptr_eq(&dotted, &dotted_again),
        "a second spelling must be shared too"
    );
    Ok(())
}

#[test]
fn window_boundaries_release_only_unheld_shared_grips() -> Result<(), String> {
    // A streamed review drops each window's seams it does not keep; the
    // shared records only those seams held must go with them.
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), "pub fn f() {}\n")])?;
    let context = CompactGripContext::new(&index);
    let grip = |test_name: &str| RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: test_name.to_string(),
        file: PathBuf::from("tests/f.rs"),
        line: 3,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    };
    let kept = context.share_grip(grip("kept_works"));
    let discarded = std::sync::Arc::downgrade(&context.share_grip(grip("discarded_works")));
    context.clear_window_memos();
    assert!(
        discarded.upgrade().is_none(),
        "a record no seam holds must be released at the window boundary"
    );
    assert!(
        std::sync::Arc::ptr_eq(&kept, &context.share_grip(grip("kept_works"))),
        "a record a kept seam holds must stay shared"
    );
    Ok(())
}

#[test]
fn shared_grips_keep_every_semantic_field_distinct() -> Result<(), String> {
    // #5341: two records share backing only when every semantic field is
    // equal. Each variant below differs from `base` in exactly one field.
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), "pub fn f() {}\n")])?;
    let context = CompactGripContext::new(&index);
    let base = RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "f_works".to_string(),
        file: PathBuf::from("tests/f.rs"),
        line: 3,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    };
    let target = TestTargetEvidence::from_index(
        crate::domain::SymbolId("tests/f.rs::f_works".to_string()),
        PathBuf::from("tests/f.rs"),
        3,
        TestKind::Integration,
        RelationReason::DirectOwnerCall,
        "sha256:workspace".to_string(),
    );
    let variants = [
        (
            "test_name",
            RelatedTestGrip {
                test_name: "f_fails".to_string(),
                ..base.clone()
            },
        ),
        (
            "file",
            RelatedTestGrip {
                file: PathBuf::from("tests/g.rs"),
                ..base.clone()
            },
        ),
        (
            "line",
            RelatedTestGrip {
                line: 4,
                ..base.clone()
            },
        ),
        (
            "test_target",
            RelatedTestGrip {
                test_target: Some(target.clone()),
                ..base.clone()
            },
        ),
        (
            "oracle_kind",
            RelatedTestGrip {
                oracle_kind: OracleKind::RelationalCheck,
                ..base.clone()
            },
        ),
        (
            "oracle_strength",
            RelatedTestGrip {
                oracle_strength: OracleStrength::Weak,
                ..base.clone()
            },
        ),
        (
            "evidence_summary",
            RelatedTestGrip {
                evidence_summary: "relational assertion".to_string(),
                ..base.clone()
            },
        ),
        (
            "relation_reason",
            RelatedTestGrip {
                relation_reason: RelationReason::SameModule,
                ..base.clone()
            },
        ),
        (
            "relation_confidence",
            RelatedTestGrip {
                relation_confidence: RelationConfidence::Low,
                ..base.clone()
            },
        ),
    ];
    let shared_base = context.share_grip(base.clone());
    for (field, variant) in variants {
        assert_ne!(variant, base, "{field}: fixture must differ from the base");
        let shared = context.share_grip(variant.clone());
        assert!(
            !Arc::ptr_eq(&shared, &shared_base),
            "{field}: a record differing only in {field} must not share the base"
        );
        assert_eq!(
            *shared, variant,
            "{field}: sharing must not rewrite the record"
        );
        assert!(
            Arc::ptr_eq(&shared, &context.share_grip(variant)),
            "{field}: a repeat of the variant must share it"
        );
    }
    // Two present targets that differ only in their identity stay distinct.
    let other_target = TestTargetEvidence::from_index(
        crate::domain::SymbolId("tests/f.rs::f_works_too".to_string()),
        PathBuf::from("tests/f.rs"),
        3,
        TestKind::Integration,
        RelationReason::DirectOwnerCall,
        "sha256:workspace".to_string(),
    );
    let with_target = context.share_grip(RelatedTestGrip {
        test_target: Some(target),
        ..base.clone()
    });
    let with_other = context.share_grip(RelatedTestGrip {
        test_target: Some(other_target),
        ..base.clone()
    });
    assert_ne!(*with_target, *with_other, "fixture targets must differ");
    assert!(!Arc::ptr_eq(&with_target, &with_other));
    assert!(Arc::ptr_eq(&shared_base, &context.share_grip(base)));
    Ok(())
}

#[test]
fn shared_grips_retain_one_record_per_distinct_grip_at_high_fan_out() -> Result<(), String> {
    // #5341: retained related-test records scale with distinct records, not
    // with seam x test occurrences. Before sharing, 6,000 occurrences meant
    // 6,000 records.
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), "pub fn f() {}\n")])?;
    let context = CompactGripContext::new(&index);
    let grip = |test_name: &str| RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: test_name.to_string(),
        file: PathBuf::from("tests/f.rs"),
        line: 3,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    };
    let names = ["a_works", "b_works", "c_works"];
    let seams: Vec<Vec<Arc<RelatedTestGrip>>> = (0..2_000)
        .map(|_| {
            names
                .iter()
                .map(|name| context.share_grip(grip(name)))
                .collect()
        })
        .collect();
    let occurrences: usize = seams.iter().map(Vec::len).sum();
    let records: std::collections::HashSet<*const RelatedTestGrip> =
        seams.iter().flatten().map(Arc::as_ptr).collect();
    assert_eq!(occurrences, 6_000);
    assert_eq!(records.len(), names.len());
    Ok(())
}

#[test]
fn window_boundaries_keep_a_held_second_spelling_shared() -> Result<(), String> {
    // A window boundary may drop the first spelling's holders while a kept
    // seam still holds the second spelling; that record must stay shared.
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), "pub fn f() {}\n")])?;
    let context = CompactGripContext::new(&index);
    let grip = |file: &str| RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "f_works".to_string(),
        file: PathBuf::from(file),
        line: 3,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    };
    let plain = Arc::downgrade(&context.share_grip(grip("tests/f.rs")));
    let dotted = context.share_grip(grip("tests/./f.rs"));
    context.clear_window_memos();
    assert!(
        plain.upgrade().is_none(),
        "an unheld first spelling must be released even while a second is held"
    );
    assert!(Arc::ptr_eq(
        &dotted,
        &context.share_grip(grip("tests/./f.rs"))
    ));
    assert_eq!(
        context.share_grip(grip("tests/f.rs")).file.as_os_str(),
        "tests/f.rs"
    );
    Ok(())
}

#[test]
fn cancelled_evidence_pass_releases_provisional_shared_grips() -> Result<(), String> {
    use crate::analysis::cancellation::{self, AnalysisAbortKind, AnalysisCancellationToken};
    use std::sync::Weak;
    let (index, seams) = parallel_evidence_fixture()?;
    let pass = EvidencePass::new(&index);
    let context = pass
        .context
        .as_ref()
        .ok_or("fixture must build a context")?;
    let provisional: Weak<RelatedTestGrip> = {
        let shared = context.share_grip(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "below_threshold_has_no_discount".to_string(),
            file: PathBuf::from("tests/pricing_tests.rs"),
            line: 12,
            test_target: None,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "exact returned value assertion".to_string(),
            relation_reason: RelationReason::DirectOwnerCall,
            relation_confidence: RelationConfidence::High,
        });
        Arc::downgrade(&shared)
    };
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    let evidence = cancellation::with_token(&token, || pass.evidence_for(&seams));
    assert!(
        evidence.is_empty(),
        "cancelled evidence production must stay non-complete"
    );
    assert!(
        provisional.upgrade().is_none(),
        "provisional shared-grip records must be released after a cancelled pass"
    );
    Ok(())
}

fn parallel_evidence_fixture() -> Result<(FixtureIndex, Vec<RepoSeam>), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub struct Quote { pub amount: i32, pub tier: u8 }

pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}

pub fn quote(amount: i32) -> Quote {
    Quote { amount, tier: if amount > 500 { 2 } else { 1 } }
}

pub fn parse(value: &str) -> Result<i32, String> {
    if value.is_empty() { return Err("empty".to_string()); }
    value.parse::<i32>().map_err(|err| err.to_string())
}
"#;
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let tests_src = r#"
#[test]
fn boundary_case() {
    assert_eq!(discounted_total(100, 100), 90);
}
#[test]
fn quote_tier() {
    let q = quote(600);
    assert!(q.tier > 0);
}
#[test]
fn parse_rejects_empty() {
    assert!(parse("").is_err());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    if seams.len() < 4 {
        return Err(format!(
            "fixture should yield several seams, got {}",
            seams.len()
        ));
    }
    Ok((index, seams))
}

#[test]
fn evidence_pass_output_is_identical_on_one_and_many_threads() -> Result<(), String> {
    let (index, seams) = parallel_evidence_fixture()?;
    let run = |threads: usize| -> Result<String, String> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .map_err(|err| format!("pool: {err}"))?;
        let evidence = pool.install(|| evidence_for_seams(&seams, &index));
        serde_json::to_string(&evidence).map_err(|err| format!("encode: {err}"))
    };
    let serial = run(1)?;
    let parallel = run(4)?;
    if serial != parallel {
        return Err("parallel evidence differs from the single-thread pass".into());
    }
    if serial.matches("seam_id").count() != seams.len() {
        return Err("every seam must produce evidence".into());
    }
    Ok(())
}

#[test]
fn direct_candidate_walk_observes_cancellation() -> Result<(), String> {
    use crate::analysis::cancellation::{self, AnalysisAbortKind, AnalysisCancellationToken};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    let prod = PathBuf::from("src/value.rs");
    let tests = (0..65)
        .map(|i| format!("#[test] fn case_{i}() {{ assert_eq!(value(), 1); }}\n"))
        .collect::<String>();
    let index = index_from_files(&[
        (prod.clone(), "pub fn value() -> i32 { 1 }"),
        (PathBuf::from("tests/value.rs"), &tests),
    ])?;
    let seams = inventory_seams_from_index(&[prod], &index);
    let seam = seams.first().ok_or("fixture needs a return seam")?;
    let context = CompactGripContext::new(&index);
    let owner = related_tests::OwnerContext::resolve(seam, &context);
    let mut complete = BTreeMap::new();
    related_tests::match_direct_owner_call(&mut complete, &context, None, &owner, None);
    assert_eq!(complete.len(), 65);
    let started = Instant::now();
    let calls = Arc::new(AtomicUsize::new(0));
    let clock_calls = Arc::clone(&calls);
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_secs(1),
        Arc::new(move || {
            if clock_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                started
            } else {
                started + Duration::from_secs(1)
            }
        }),
    );
    let mut interrupted = BTreeMap::new();
    cancellation::with_token(&token, || {
        related_tests::match_direct_owner_call(&mut interrupted, &context, None, &owner, None);
    });
    assert_eq!(
        interrupted.len(),
        32,
        "a live first batch must stop at the next periodic checkpoint"
    );
    assert_eq!(
        token.observed_abort(),
        Some(AnalysisAbortKind::DeadlineExceeded)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    Ok(())
}

#[test]
fn evidence_pass_discards_seam_when_deadline_expires_during_relation_walk() -> Result<(), String> {
    use crate::analysis::cancellation::{self, AnalysisAbortKind, AnalysisCancellationToken};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    let (index, seams) = parallel_evidence_fixture()?;
    let pass = EvidencePass::new(&index);
    let context = pass.context.as_ref().ok_or("fixture context must build")?;
    let seam = seams
        .iter()
        .find(|seam| {
            find_related_tests_with_context(seam, context)
                .iter()
                .any(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
        })
        .ok_or("fixture needs a directly related test")?;
    assert_eq!(pass.evidence_for(std::slice::from_ref(seam)).len(), 1);
    let started = Instant::now();
    let calls = Arc::new(AtomicUsize::new(0));
    let clock_calls = Arc::clone(&calls);
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_secs(1),
        Arc::new(move || {
            if clock_calls.fetch_add(1, Ordering::SeqCst) >= 2 {
                started + Duration::from_secs(1)
            } else {
                started
            }
        }),
    );
    let evidence =
        cancellation::with_token(&token, || pass.evidence_for(std::slice::from_ref(seam)));
    assert!(
        evidence.is_empty(),
        "the interrupted seam must not become evidence"
    );
    assert_eq!(
        token.observed_abort(),
        Some(AnalysisAbortKind::DeadlineExceeded)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    Ok(())
}

#[test]
fn evidence_pass_workers_inherit_the_callers_cancellation() -> Result<(), String> {
    use crate::analysis::cancellation::{self, AnalysisAbortKind, AnalysisCancellationToken};
    let (index, seams) = parallel_evidence_fixture()?;
    // The test thread is not a rayon worker, so the parallel pass injects
    // every seam into the global pool and none of them runs on the thread
    // that holds the token. That is the production shape: callers install
    // the token on their own thread before analysis.
    if rayon::current_thread_index().is_some() {
        return Err("the caller must not be a rayon worker".into());
    }
    // Build the context outside both scopes: a cancelled token fails the
    // context build, which would return nothing before any worker runs.
    let pass = EvidencePass::new(&index);
    let live = AnalysisCancellationToken::new();
    let completed = cancellation::with_token(&live, || pass.evidence_for(&seams));
    if completed.len() != seams.len() {
        return Err("a live token must not drop seams".into());
    }
    let cancelled = AnalysisCancellationToken::new();
    cancelled.cancel(AnalysisAbortKind::Cancelled);
    // Workers that did not inherit the token would see no cancellation and
    // evaluate every seam.
    let evidence = cancellation::with_token(&cancelled, || pass.evidence_for(&seams));
    if !evidence.is_empty() {
        return Err(format!(
            "cancelled pass evaluated {} seams on rayon workers",
            evidence.len()
        ));
    }
    Ok(())
}

/// #9211 for the seam walk: a stage big enough to need the whole-index tables
/// pays the workspace macro-site scan once on the caller before any seam is
/// queued, not whichever worker asks first while the others wait. A small
/// stage reads none of them and pays nothing.
#[test]
fn evidence_pass_warms_the_workspace_scan_once_and_only_for_large_stages() -> Result<(), String> {
    let (index, seams) = parallel_evidence_fixture()?;
    let pass = EvidencePass::new(&index);
    let context = pass
        .context
        .as_ref()
        .ok_or("the fixture must build a context")?;
    if seams.len() >= WARM_MIN_SEAMS {
        return Err("the fixture must be a small stage".into());
    }
    let evidence = pass.evidence_for(&seams);
    if evidence.len() != seams.len() {
        return Err("every seam must produce evidence".into());
    }
    if context.workspace_scan_passes() != 0 {
        return Err("a small stage must not pay the whole-index scan".into());
    }
    pass.warm_shared_tables(context, None, &None);
    // At most the ambiguity pass plus one completion; the fixture has no
    // macro-site consumer, so only the warm can have paid it.
    let paid = context.workspace_scan_passes();
    if !(1..=2).contains(&paid) {
        return Err(format!("expected the primed scan, got {paid} passes"));
    }
    pass.warm_shared_tables(context, None, &None);
    pass.evidence_for(&seams);
    if context.workspace_scan_passes() != paid {
        return Err("a later stage must not rescan the workspace".into());
    }
    Ok(())
}

#[test]
fn given_compact_evidence_when_direct_owner_call_reaches_error_seam_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/parse.rs");
    let prod_src = r#"
pub enum AuthError { RevokedToken, Expired }

pub fn parse(value: &str) -> Result<i32, AuthError> {
    if value.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok(0)
}
"#;
    let tests = PathBuf::from("tests/parse_tests.rs");
    let tests_src = r#"
#[test]
fn parse_rejects_empty() {
    assert!(parse("").is_err());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parse.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ErrorVariant)
        .ok_or_else(|| "expected error_variant seam".to_string())?;
    let context = CompactGripContext::new(&index);

    let evidence = compact_evidence_for_seam(error_seam, &context);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert_eq!(evidence.related_tests.len(), 0);
    assert_eq!(evidence.observed_values.len(), 0);
    assert_eq!(evidence.missing_discriminators.len(), 0);
    Ok(())
}

#[test]
fn given_full_evidence_when_no_arg_owner_call_reaches_return_seam_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/labels.rs");
    let prod_src = r#"
pub fn device_labels() -> Vec<&'static str> {
    Vec::new()
}
"#;
    let tests = PathBuf::from("tests/labels_tests.rs");
    let tests_src = r#"
#[test]
fn device_labels_start_empty() {
    assert!(device_labels().is_empty());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.expression().contains("Vec::new()"))
        .ok_or_else(|| "expected Vec::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "no-arg activation should not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("direct owner call for value-insensitive seam"),
        "activation summary should explain the value-insensitive owner-call route: {}",
        evidence.activate.summary
    );
    // #10701: the only debt is the exact changed return value (the weak
    // `is_empty()` oracle), never a boundary-value fact.
    assert!(
        evidence
            .missing_discriminators
            .iter()
            .all(|fact| fact.value == return_seam.expression()),
        "return-value no-arg activation must not create boundary debt: {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_full_evidence_when_multiline_no_arg_owner_call_reaches_return_seam_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/labels.rs");
    let prod_src = r#"
pub fn device_labels() -> Vec<&'static str> {
    Vec::new()
}
"#;
    let tests = PathBuf::from("tests/labels_tests.rs");
    let tests_src = r#"
#[test]
fn device_labels_start_empty() {
    let labels = device_labels(
    );
    assert!(labels.is_empty());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.expression().contains("Vec::new()"))
        .ok_or_else(|| "expected Vec::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "multiline no-arg activation should not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("direct owner call for value-insensitive seam"),
        "activation summary should explain the value-insensitive owner-call route: {}",
        evidence.activate.summary
    );
    // #10701: the only debt is the exact changed return value (the weak
    // `is_empty()` oracle), never a boundary-value fact.
    assert!(
        evidence
            .missing_discriminators
            .iter()
            .all(|fact| fact.value == return_seam.expression()),
        "multiline value-insensitive direct owner calls must not create boundary debt: {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_full_evidence_when_one_hop_helper_calls_owner_then_value_insensitive_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/labels.rs");
    let source_src = r#"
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
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.owner().ends_with("::device_labels")
                && s.expression().contains("Vec::new()")
        })
        .ok_or_else(|| "expected Vec::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected helper owner-call related test, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "one-hop helper activation should not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the helper owner-call route: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "helper owner calls must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_full_evidence_when_one_hop_helper_does_not_call_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/labels.rs");
    let source_src = r#"
pub fn device_labels() -> Vec<&'static str> {
    Vec::new()
}

fn exercise_device_labels() -> Vec<&'static str> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_value_contract_mentions_empty_output() {
        let return_value = exercise_device_labels();
        assert!(return_value.is_empty());
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.owner().ends_with("::device_labels")
                && s.expression().contains("Vec::new()")
        })
        .ok_or_else(|| "expected Vec::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::No,
        "#5335: no related test is seen calling the owner"
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "helper that does not call the owner must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence
            .activate
            .summary
            .contains("No direct owner call observed for value-insensitive seam"),
        "activation summary should keep owner-call limitation, got {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_full_evidence_when_generic_helper_name_mentions_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/parser.rs");
    let source_src = r#"
pub fn parse() -> String {
    String::new()
}

fn parse_fixture() -> String {
    parse()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_checks_empty_output() {
        let parsed = parse_fixture();
        assert!(parsed.is_empty());
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parser.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.owner().ends_with("::parse")
                && s.expression().contains("String::new()")
        })
        .ok_or_else(|| "expected String::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "generic helper-owner token must not get helper relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.observed_values.is_empty(),
        "generic helper route must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_value_insensitive_seam_when_only_affinity_related_then_activation_names_owner_call_limitation()
-> Result<(), String> {
    let prod = PathBuf::from("src/labels.rs");
    let prod_src = r#"
pub fn device_labels() -> Vec<&'static str> {
    Vec::new()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    let tests_src = r#"
#[test]
fn return_value_contract_mentions_empty_output() {
    // Text mentions like `device_labels(` are not owner calls.
    let note = "device_labels(";
    let return_value = Vec::<&str>::new();
    assert!(!note.is_empty());
    assert!(return_value.is_empty());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.expression().contains("Vec::new()"))
        .ok_or_else(|| "expected Vec::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::AssertionTargetAffinity),
        "expected assertion-target affinity related test, got {:?}",
        evidence.related_tests
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::DirectOwnerCall),
        "string/comment owner mentions must not become direct owner-call evidence: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence
            .activate
            .summary
            .contains("No direct owner call observed for value-insensitive seam"),
        "activation summary should name the owner-call limitation, got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "affinity-only activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_value_insensitive_seam_when_multi_owner_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/labels.rs");
    let prod_src = r#"
pub const DEVICE_LABELS_EMPTY: &str = "empty";
pub const USER_LABELS_READY: &str = "ready";

pub fn device_label_status() -> &'static str {
    DEVICE_LABELS_EMPTY
}

pub fn user_label_status() -> &'static str {
    USER_LABELS_READY
}

pub fn exercise_statuses() -> (&'static str, &'static str) {
    (device_label_status(), user_label_status())
}
"#;
    let tests = PathBuf::from("tests/status_contract.rs");
    let tests_src = r#"
use labels::{exercise_statuses, DEVICE_LABELS_EMPTY};

#[test]
fn status_wrapper_observes_device_target() {
    let (return_value, _) = exercise_statuses();
    assert_eq!(return_value, DEVICE_LABELS_EMPTY);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.owner().ends_with("::device_label_status")
                && s.expression().contains("DEVICE_LABELS_EMPTY")
        })
        .ok_or_else(|| "expected DEVICE_LABELS_EMPTY return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected target-affinity production wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the target-affinity owner-call route: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "target-affinity wrapper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_value_insensitive_seam_when_multi_owner_wrapper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/labels.rs");
    let prod_src = r#"
pub const DEVICE_LABELS_EMPTY: &str = "empty";
pub const USER_LABELS_READY: &str = "ready";

pub fn device_label_status() -> &'static str {
    DEVICE_LABELS_EMPTY
}

pub fn user_label_status() -> &'static str {
    USER_LABELS_READY
}

pub fn exercise_statuses() -> (&'static str, &'static str) {
    (device_label_status(), user_label_status())
}
"#;
    let tests = PathBuf::from("tests/status_contract.rs");
    let tests_src = r#"
use labels::{exercise_statuses, USER_LABELS_READY};

#[test]
fn status_wrapper_observes_user_target() {
    let (_, user_status) = exercise_statuses();
    assert_eq!(user_status, USER_LABELS_READY);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.owner().ends_with("::device_label_status")
                && s.expression().contains("DEVICE_LABELS_EMPTY")
        })
        .ok_or_else(|| "expected DEVICE_LABELS_EMPTY return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "other target token must not prove device owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "other-target wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_full_evidence_when_owner_call_with_opaque_args_reaches_return_seam_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/labels.rs");
    let prod_src = r#"
pub fn render_label(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/labels_tests.rs");
    let tests_src = r#"
fn fixture_label() -> String { "alpha".to_string() }

#[test]
fn render_label_matches_fixture() {
    let label = fixture_label();
    assert_eq!(render_label(&label), "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.expression().contains("to_string"))
        .ok_or_else(|| "expected to_string return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "opaque direct-call arguments must not become observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("direct owner call for value-insensitive seam"),
        "activation summary should explain the value-insensitive owner-call route: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "value-insensitive direct owner calls must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_compact_evidence_when_import_affinity_has_no_owner_call_then_activation_is_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/parse.rs");
    let prod_src = r#"
pub enum AuthError { RevokedToken, Expired }

pub fn parse(value: &str) -> Result<i32, AuthError> {
    if value.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok(0)
}
"#;
    let tests = PathBuf::from("tests/wrapper_tests.rs");
    let tests_src = r#"
fn helper() -> Result<i32, AuthError> { Err(AuthError::RevokedToken) }

#[test]
fn wrapper_rejects_empty() {
    use crate::parse;
    assert!(helper().is_err());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parse.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ErrorVariant)
        .ok_or_else(|| "expected error_variant seam".to_string())?;
    let context = CompactGripContext::new(&index);

    let related = find_related_tests_compact(error_seam, &context);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].test.name, "wrapper_rejects_empty");

    let evidence = compact_evidence_for_seam(error_seam, &context);
    // #5335 review (coderabbitai, devin): the test only imports `parse`, it
    // never calls it, so an import-path affinity relation is not owner
    // reach. The import does name the owner somewhere in the workspace, so
    // unseen reach keeps the seam `weak` instead of claiming a confirmed
    // gap; before the shared reach rule this read `yes`.
    assert_eq!(evidence.reach.state, StageState::Weak);
    assert_eq!(evidence.activate.state, StageState::Unknown);
    Ok(())
}

#[test]
fn given_compact_related_tests_when_more_than_limit_match_then_results_are_capped()
-> Result<(), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let mut tests_src = String::new();
    for idx in 0..14 {
        tests_src.push_str(&format!(
            "#[test]\nfn direct_{idx:02}() {{ assert_eq!(discounted_total(100, 100), 90); }}\n"
        ));
    }
    let tests = PathBuf::from("tests/pricing_tests.rs");
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src.as_str())])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate seam".to_string())?;
    let context = CompactGripContext::new(&index);

    let related = find_related_tests_compact(predicate, &context);

    assert_eq!(related.len(), COMPACT_RELATED_TEST_LIMIT);
    assert_eq!(related[0].test.name, "direct_00");
    assert_eq!(
        related[COMPACT_RELATED_TEST_LIMIT - 1].test.name,
        "direct_11"
    );
    Ok(())
}

#[test]
fn given_compact_import_affinity_when_owner_only_in_comment_or_string_then_no_relation_is_found()
-> Result<(), String> {
    let prod = PathBuf::from("src/parse.rs");
    let prod_src = r#"
pub enum AuthError { RevokedToken, Expired }

pub fn parse(value: &str) -> Result<i32, AuthError> {
    if value.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok(0)
}
"#;
    let tests = PathBuf::from("tests/noise_tests.rs");
    let tests_src = r#"
#[test]
fn wrapper_mentions_owner_only_in_non_code() {
    // use crate::parse;
    let _path = "crate::parse";
    assert!(helper().is_err());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parse.rs")], &index);
    let error_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ErrorVariant)
        .ok_or_else(|| "expected error_variant seam".to_string())?;
    let context = CompactGripContext::new(&index);

    let related = find_related_tests_compact(error_seam, &context);

    assert_eq!(related.len(), 0);
    Ok(())
}

// -- relation_reason / relation_confidence ranking ----------------
//
// Pins the ranking contract:
//   confidence (high first) → reason priority → file → name → line.
// Reason detection is exercised here through `find_related_tests`
// via `evidence_for_seam`. Each test fabricates a small index and
// inspects the first emitted RelatedTestGrip per seam.

fn first_grip_for(
    seam_file: &str,
    prod_src: &str,
    tests: &[(&str, &str)],
) -> Result<RelatedTestGrip, String> {
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from(seam_file), prod_src)];
    for (path, src) in tests {
        files.push((PathBuf::from(*path), *src));
    }
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from(seam_file)], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    evidence
        .related_tests
        .into_iter()
        .next()
        .map(|test| test.as_ref().clone())
        .ok_or_else(|| "at least one related test".to_string())
}

#[test]
fn given_direct_owner_call_and_same_file_match_when_related_tests_are_ranked_then_direct_call_is_first()
-> Result<(), String> {
    // One test in the same file (would match same_test_file) plus
    // one that calls the owner directly. Ranking must put the
    // direct-call test first.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    // Test in pricing_tests.rs has the same file stem as src/pricing.rs.
    let same_file_only = (
        "tests/pricing_tests.rs",
        "#[test] fn pricing_smoke() { assert_eq!(1, 1); }\n",
    );
    // Test in unrelated.rs calls the owner directly.
    let direct = (
        "tests/unrelated.rs",
        "#[test] fn calls_owner() { assert_eq!(discounted_total(100, 100), 90); }\n",
    );

    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(same_file_only.0), same_file_only.1),
        (PathBuf::from(direct.0), direct.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    let first = evidence
        .related_tests
        .first()
        .ok_or_else(|| "at least one related test".to_string())?;
    let labels: Vec<_> = evidence
        .related_tests
        .iter()
        .map(|g| (g.test_name.clone(), g.relation_reason))
        .collect();
    assert_eq!(
        first.relation_reason,
        RelationReason::DirectOwnerCall,
        "direct owner call must outrank same-file affinity; got grips {labels:?}"
    );
    assert_eq!(first.relation_confidence, RelationConfidence::High);
    Ok(())
}

/// #4760: compact grip must not credit `direct_owner_call` when the test
/// calls a same-named trait method on a different impl type.
#[test]
fn given_two_impls_when_compact_grip_sees_other_type_call_then_not_direct_owner_call()
-> Result<(), String> {
    let prod_src = r#"
pub struct WhileSome { pub remaining: usize }
pub struct Combinations { pub remaining: usize }
impl Iterator for WhileSome {
    type Item = usize;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn size_hint(&self) -> (usize, Option<usize>) { (0, Some(self.remaining)) }
}
impl Iterator for Combinations {
    type Item = usize;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.remaining, Some(self.remaining)) }
}
"#;
    let other_type_test = (
        "tests/size_hints.rs",
        r#"
#[test]
fn combinations_inexact_size_hints() {
    let it = Combinations { remaining: 3 };
    assert_eq!(it.size_hint().1, Some(3));
}
"#,
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), prod_src),
        (PathBuf::from(other_type_test.0), other_type_test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let while_some = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.expression().contains("(0, Some(self.remaining))")
        })
        .ok_or_else(|| {
            format!(
                "WhileSome size_hint return seam present; seams: {:?}",
                seams
                    .iter()
                    .map(|s| (s.kind(), s.expression().to_string()))
                    .collect::<Vec<_>>()
            )
        })?;
    let evidence = evidence_for_seam(while_some, &index);
    let labels: Vec<_> = evidence
        .related_tests
        .iter()
        .map(|g| (g.test_name.clone(), g.relation_reason))
        .collect();
    assert!(
        !labels.is_empty(),
        "the same-named call is still related: {labels:?}"
    );
    assert!(
        labels
            .iter()
            .all(|(_, reason)| *reason != RelationReason::DirectOwnerCall),
        "other-type size_hint must not be direct_owner_call: {labels:?}"
    );
    Ok(())
}

/// #4760: compact grip keeps `direct_owner_call` when the test constructs
/// the changed impl type.
#[test]
fn given_two_impls_when_compact_grip_sees_owner_type_call_then_direct_owner_call()
-> Result<(), String> {
    let prod_src = r#"
pub struct WhileSome { pub remaining: usize }
pub struct Combinations { pub remaining: usize }
impl Iterator for WhileSome {
    type Item = usize;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn size_hint(&self) -> (usize, Option<usize>) { (0, Some(self.remaining)) }
}
impl Iterator for Combinations {
    type Item = usize;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.remaining, Some(self.remaining)) }
}
"#;
    let owner_type_test = (
        "tests/size_hints.rs",
        r#"
#[test]
fn while_some_size_hint_upper_bound() {
    let it = WhileSome { remaining: 2 };
    assert_eq!(it.size_hint().1, Some(it.remaining));
}
"#,
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), prod_src),
        (PathBuf::from(owner_type_test.0), owner_type_test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let while_some = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.expression().contains("(0, Some(self.remaining))")
        })
        .ok_or_else(|| "WhileSome size_hint return seam present".to_string())?;
    let evidence = evidence_for_seam(while_some, &index);
    let labels: Vec<_> = evidence
        .related_tests
        .iter()
        .map(|g| (g.test_name.clone(), g.relation_reason))
        .collect();
    assert!(
        labels
            .iter()
            .any(|(name, reason)| name == "while_some_size_hint_upper_bound"
                && *reason == RelationReason::DirectOwnerCall),
        "owner-type size_hint must stay direct_owner_call: {labels:?}"
    );
    Ok(())
}

/// #6713 bytesize shape: a free `kb` beside the associated `ByteSize::kb`.
/// `test_body` is the single inline test's body.
fn free_kb_return_evidence(
    test_body: &str,
) -> Result<(TestGripEvidence, crate::analysis::seams::SeamGripClass), String> {
    let prod_src = format!(
        r#"
pub const KB: u64 = 1_000;

pub fn kb(size: impl Into<u64>) -> u64 {{
    size.into() * KB
}}

#[derive(Debug, PartialEq)]
pub struct ByteSize(pub u64);

impl ByteSize {{
    pub const fn kb(size: u64) -> ByteSize {{
        ByteSize(size + KB)
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn units() {{
        {test_body}
    }}
}}
"#
    );
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod_src.as_str())];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let free_kb = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.expression() == "size.into() * KB")
        .ok_or_else(|| "free kb return seam present".to_string())?;
    let evidence = evidence_for_seam(free_kb, &index);
    let class = crate::analysis::seam_classification::classify_seam(free_kb, &evidence);
    Ok((evidence, class))
}

/// #6713: a test that only calls the associated `ByteSize::kb` neither
/// calls nor activates the free `kb`, so the free function's return seam
/// cannot read strongly gripped from it.
#[test]
fn given_free_fn_when_tests_call_only_same_named_associated_fn_then_not_strongly_gripped()
-> Result<(), String> {
    let (evidence, class) =
        free_kb_return_evidence("assert_eq!(ByteSize::kb(1), ByteSize(1_000));")?;
    let labels: Vec<_> = evidence
        .related_tests
        .iter()
        .map(|g| (g.test_name.clone(), g.relation_reason))
        .collect();
    assert!(
        labels
            .iter()
            .all(|(_, reason)| *reason != RelationReason::DirectOwnerCall),
        "ByteSize::kb is not a call of the free kb: {labels:?}"
    );
    assert!(
        evidence.observed_values.is_empty(),
        "ByteSize::kb arguments are not the free kb's activation values: {:?}",
        evidence.observed_values
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert_ne!(
        class,
        crate::analysis::seams::SeamGripClass::StronglyGripped,
        "{evidence:?}"
    );
    Ok(())
}

/// #6713 control: a bare `kb(1)` call keeps the direct relation and its
/// activation value.
#[test]
fn given_free_fn_when_test_calls_it_bare_then_direct_owner_call_and_activated() -> Result<(), String>
{
    let (evidence, _class) = free_kb_return_evidence("assert_eq!(ByteSize::kb(1).0, kb(2));")?;
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|g| g.test_name == "units" && g.relation_reason == RelationReason::DirectOwnerCall),
        "bare kb(2u64) is a direct call: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "1")
            && evidence
                .observed_values
                .iter()
                .any(|fact| fact.value.starts_with('2')),
        "only the same-line bare call's argument is an activation value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

/// #6713 review: a helper that calls only the associated
/// `Widget::render_unit` is not a helper-owner edge of the free
/// `render_unit`, so a test calling only the helper neither relates nor
/// activates the free function. The control spells the free call in the
/// helper and keeps both.
#[test]
fn given_free_fn_when_helper_calls_only_same_named_associated_fn_then_no_helper_owner_credit()
-> Result<(), String> {
    let helper_evidence =
        |helper_body: &str| -> Result<(StageState, Vec<(String, RelationReason)>), String> {
            let prod_src = r#"
pub fn render_unit(size: u64) -> u64 {
    size * 2
}

pub struct Widget;

impl Widget {
    pub fn render_unit(size: u64) -> u64 {
        size + 1
    }
}
"#;
            let support = PathBuf::from("tests/support.rs");
            let support_src =
                format!("pub fn check_render_unit() -> u64 {{\n    {helper_body}\n}}\n");
            let tests = PathBuf::from("tests/widget_tests.rs");
            let tests_src = r#"
use support::check_render_unit;

#[test]
fn renders_through_helper() {
    assert_eq!(check_render_unit(), 11);
}
"#;
            let index = index_from_files(&[
                (PathBuf::from("src/widget.rs"), prod_src),
                (support, support_src.as_str()),
                (tests, tests_src),
            ])?;
            let seams = inventory_seams_from_index(&[PathBuf::from("src/widget.rs")], &index);
            let free_render = seams
                .iter()
                .find(|s| s.kind() == SeamKind::ReturnValue && s.expression() == "size * 2")
                .ok_or_else(|| "free render_unit return seam present".to_string())?;
            let evidence = evidence_for_seam(free_render, &index);
            let labels = evidence
                .related_tests
                .iter()
                .map(|g| (g.test_name.clone(), g.relation_reason))
                .collect::<Vec<_>>();
            Ok((evidence.activate.state, labels))
        };

    let (activation, labels) = helper_evidence("Widget::render_unit(10)")?;
    assert!(
        labels.iter().all(|(_, reason)| !matches!(
            reason,
            RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall
        )),
        "a helper calling only Widget::render_unit is not an owner edge of the free fn: {labels:?}"
    );
    assert_ne!(
        activation,
        StageState::Yes,
        "the associated call's arguments are not the free fn's activation values"
    );

    let (activation, labels) = helper_evidence("render_unit(10)")?;
    assert!(
        labels
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
        "a helper spelling the free call keeps the helper-owner relation: {labels:?}"
    );
    assert_eq!(activation, StageState::Yes);
    Ok(())
}

/// #6713 review, grip mode: a nested `fn kb(..)` declaration in the test
/// body defines the name, it does not call it, so it cannot restore the
/// direct relation or the activation the associated-only call lost.
#[test]
fn given_free_fn_when_test_declares_same_named_fn_then_not_strongly_gripped() -> Result<(), String>
{
    let (evidence, class) = free_kb_return_evidence(
        "fn kb(x: u64) -> u64 { x * 3 }\nassert_eq!(ByteSize::kb(1), ByteSize(1_000));",
    )?;
    assert!(
        evidence
            .related_tests
            .iter()
            .all(|g| g.relation_reason != RelationReason::DirectOwnerCall),
        "a nested fn declaration is not a call of the free kb: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert_ne!(
        class,
        crate::analysis::seams::SeamGripClass::StronglyGripped,
        "{evidence:?}"
    );
    Ok(())
}

/// #6713: a boundary test through a same-named associated function
/// (`Gate::over(100, 100)`) does not pin the free `over`'s equality
/// boundary; the control spells the free call.
#[test]
fn given_free_fn_boundary_when_only_same_named_associated_fn_hits_it_then_boundary_stays_missing()
-> Result<(), String> {
    let boundary_debt = |test_body: &str| -> Result<Vec<String>, String> {
        let prod_src = format!(
            r#"
pub fn over(amount: u64, limit: u64) -> bool {{
    amount >= limit
}}

pub struct Gate;

impl Gate {{
    pub fn over(amount: u64, limit: u64) -> bool {{
        amount > limit
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn gate() {{
        {test_body}
    }}
}}
"#
        );
        let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod_src.as_str())];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let boundary = seams
            .iter()
            .find(|s| {
                s.kind() == SeamKind::PredicateBoundary && s.expression() == "amount >= limit"
            })
            .ok_or_else(|| "free over boundary seam present".to_string())?;
        let evidence = evidence_for_seam(boundary, &index);
        Ok(evidence
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.clone())
            .collect())
    };

    let type_path_only = boundary_debt("assert!(!Gate::over(100, 100));")?;
    assert!(
        !type_path_only.is_empty(),
        "Gate::over(100, 100) must not close the free over's boundary"
    );
    let free_call = boundary_debt("assert!(over(100, 100));")?;
    assert!(
        free_call.is_empty(),
        "over(100, 100) closes the boundary: {free_call:?}"
    );
    Ok(())
}

/// #6732: compact grip relates a trait-path call (`Render::render(&-0.0f64)`)
/// to the impl its argument selects, and only to that impl.
#[test]
fn given_two_impls_when_compact_grip_sees_trait_path_call_then_argument_type_decides()
-> Result<(), String> {
    let prod_src = r#"
pub trait Render { fn render(&self) -> String; }
impl Render for f64 {
    fn render(&self) -> String {
        if *self == 0.0 && self.is_sign_negative() { return String::from("-0.0"); }
        format!("{self:?}")
    }
}
impl Render for u8 {
    fn render(&self) -> String { format!("{self}") }
}
"#;
    let test_src = r#"
#[test]
fn negative_zero_keeps_its_sign() {
    assert_eq!(Render::render(&-0.0f64), "-0.0");
}
"#;
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), prod_src),
        (PathBuf::from("tests/render.rs"), test_src),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let reason_for = |expression: &str| -> Result<Option<RelationReason>, String> {
        let seam = seams
            .iter()
            .find(|s| s.kind() == SeamKind::ReturnValue && s.expression().contains(expression))
            .ok_or_else(|| format!("return seam `{expression}` present; seams: {seams:?}"))?;
        Ok(evidence_for_seam(seam, &index)
            .related_tests
            .iter()
            .find(|g| g.test_name == "negative_zero_keeps_its_sign")
            .map(|g| g.relation_reason))
    };
    assert_eq!(
        reason_for("String::from(\"-0.0\")")?,
        Some(RelationReason::DirectOwnerCall),
        "the f64 impl is reached through the trait path"
    );
    assert_ne!(
        reason_for("format!(\"{self}\")")?,
        Some(RelationReason::DirectOwnerCall),
        "the u8 impl is not reached by an f64 argument"
    );
    Ok(())
}

#[test]
fn producer_records_real_rust_test_symbol_identity_for_inline_and_integration_tests()
-> Result<(), String> {
    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}

#[cfg(test)]
mod tests {
    #[test]
    fn discounted_total_boundary() {
        assert_eq!(super::discounted_total(100, 100), 90);
    }
}
"#;
    let inline_index = index_from_files(&[(prod.clone(), prod_src)])?;
    let inline_seam = inventory_seams_from_index(std::slice::from_ref(&prod), &inline_index)
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected inline predicate seam".to_string())?;
    let inline_evidence = evidence_for_seam(&inline_seam, &inline_index);
    let inline_test = inline_evidence
        .related_tests
        .iter()
        .find(|test| test.test_name == "discounted_total_boundary")
        .ok_or_else(|| "expected inline related test".to_string())?;
    let inline_target = inline_test
        .test_target
        .as_ref()
        .ok_or_else(|| "expected producer-owned inline test target".to_string())?;
    assert_eq!(inline_target.file, prod);
    assert_eq!(inline_target.test_kind, TestKind::InlineUnit);
    assert_eq!(inline_target.relation, RelationReason::DirectOwnerCall);
    assert_eq!(
        inline_target.provenance,
        TestTargetProvenance::RustIndexFunction
    );
    assert_eq!(
        inline_target.symbol_id,
        inline_index
            .files()
            .get(&prod)
            .and_then(|file| {
                file.functions
                    .iter()
                    .find(|function| function.name == "discounted_total_boundary")
            })
            .ok_or_else(|| "expected indexed inline test function".to_string())?
            .id
    );

    let integration_path = PathBuf::from("tests/pricing.rs");
    let integration_src = r#"
#[test]
fn discounted_total_integration_boundary() {
    assert_eq!(discounted_total(100, 100), 90);
}
"#;
    let integration_index = index_from_files(&[
        (
            prod.clone(),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }",
        ),
        (integration_path.clone(), integration_src),
    ])?;
    let integration_seam =
        inventory_seams_from_index(std::slice::from_ref(&prod), &integration_index)
            .into_iter()
            .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "expected integration predicate seam".to_string())?;
    let integration_evidence = evidence_for_seam(&integration_seam, &integration_index);
    let integration_test = integration_evidence
        .related_tests
        .iter()
        .find(|test| test.test_name == "discounted_total_integration_boundary")
        .ok_or_else(|| "expected integration related test".to_string())?;
    let integration_target = integration_test
        .test_target
        .as_ref()
        .ok_or_else(|| "expected producer-owned integration test target".to_string())?;
    assert_eq!(integration_target.file, integration_path);
    assert_eq!(integration_target.test_kind, TestKind::Integration);
    assert_eq!(integration_target.relation, RelationReason::DirectOwnerCall);
    assert_eq!(
        integration_target.provenance,
        TestTargetProvenance::RustIndexFunction
    );
    Ok(())
}

#[test]
fn producer_rejects_same_file_production_helper_as_test_target() -> Result<(), String> {
    let file = PathBuf::from("src/pricing.rs");
    let function = FunctionSummary {
        id: SymbolId("rust:src/pricing.rs::discounted_total_helper".to_string()),
        name: "discounted_total_helper".to_string(),
        file: file.clone(),
        start_line: 10,
        end_line: 12,
        body: "fn discounted_total_helper() {}".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let test = TestSummary {
        name: "discounted_total_helper".to_string(),
        file: file.clone(),
        start_line: 10,
        end_line: 12,
        body: function.body.clone(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let mut index = RustIndex::default();
    index.insert_file_only(
        file.clone(),
        crate::analysis::facts::FileFacts {
            path: file.clone(),
            functions: vec![function],
            tests: vec![test.clone()],
            returns: Vec::new(),
            literals: Vec::new(),
            probe_shapes: Vec::new(),
            used_lexical_fallback: false,
            module_declarations: Vec::new(),
            unresolved_property_macros: Vec::new(),
            verus_guard_facts: Vec::new(),
            role_provenance: Default::default(),
            source: "fn discounted_total_helper() {}".into(),
            item_scopes: None,
            macro_candidates: None,
            external_docs: None,
            constant_syntax: None,
        },
    );
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        9,
        10,
        "amount >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount == threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );

    assert!(target_for_index(&index, &seam, &test, RelationReason::DirectOwnerCall,).is_none());
    Ok(())
}

#[test]
fn given_owner_named_test_without_call_when_related_tests_are_ranked_then_confidence_is_medium()
-> Result<(), String> {
    // Test name embeds the owner name but does not call it and is
    // not in the same module / file. Should classify as
    // owner_named_test with medium confidence.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/billing.rs",
        "#[test] fn discounted_total_smoke() { assert_eq!(1, 1); }\n",
    );
    let grip = first_grip_for("src/pricing.rs", prod_src, &[test])?;
    assert_eq!(grip.relation_reason, RelationReason::OwnerNamedTest);
    assert_eq!(grip.relation_confidence, RelationConfidence::Medium);
    Ok(())
}

#[test]
fn given_fixture_only_affinity_when_related_tests_are_ranked_then_confidence_is_low()
-> Result<(), String> {
    // Test calls a fixture-named helper in the owner's source file
    // but never the owner itself, and the test name does not embed
    // the owner. Should classify as fixture_owner_affinity with
    // exactly Low confidence (Opaque is reserved for cases the
    // detector does not yet emit).
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n\
                        pub fn make_quote() -> i32 { 100 }\n";
    let test = (
        "tests/integration.rs",
        "#[test] fn quote_smoke() { let _ = make_quote(); assert!(true); }\n",
    );
    let grip = first_grip_for("src/pricing.rs", prod_src, &[test])?;
    assert_eq!(grip.relation_reason, RelationReason::FixtureOwnerAffinity);
    assert_eq!(grip.relation_confidence, RelationConfidence::Low);
    Ok(())
}

#[test]
fn given_assertion_target_affinity_uses_token_aware_match_not_substring() -> Result<(), String> {
    // The seam's required-discriminator description contains the
    // identifier `discount_threshold`. A test whose assertion uses
    // `discount_threshold_factor` (a longer identifier that contains
    // the discriminator string as a substring) must NOT be
    // classified as assertion_target_affinity — token-aware matching
    // requires whole-identifier hits, not substring contains.
    //
    // The test calls a different function (no direct_owner_call)
    // and lives in an unrelated file (no same_test_file/module),
    // and its name does not embed the owner.
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 \
                        { if amount >= discount_threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/billing.rs",
        "fn other() -> i32 { 0 }\n\
             #[test] fn smoke() { let discount_threshold_factor = 5; assert_eq!(other(), 0); let _ = discount_threshold_factor; }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    // The test must not appear as assertion_target_affinity. It is
    // OK for it to be excluded entirely (no reason fires) — the
    // contract is "do not falsely classify substring hits".
    for grip in &evidence.related_tests {
        assert_ne!(
            grip.relation_reason,
            RelationReason::AssertionTargetAffinity,
            "substring hit (`discount_threshold_factor`) must not match \
                 assertion_target_affinity; got {grip:?}"
        );
    }
    Ok(())
}

#[test]
fn given_call_presence_when_assertion_mentions_only_generic_argument_token_then_no_affinity()
-> Result<(), String> {
    // Live Lane 1 audit showed many call_presence limitations where
    // assertion-target affinity came from generic argument names
    // such as `path`, plus generic field/method targets such as
    // `description.clone()` and `is_empty()`, enum/match field
    // names such as `variant` and `arm`, and argument/context tokens
    // from full call expressions such as `source`, `current_owner`,
    // and `out`. That is not enough evidence that the test reaches
    // the owner or observes the call site.
    for token in [
        "arm",
        "path",
        "side_effect",
        "description",
        "field",
        "from",
        "is_empty",
        "byte",
        "bytes",
        "context",
        "probe",
        "sink",
        "u64",
        "variant",
    ] {
        assert!(
            !call_presence_assertion_affinity_token_is_specific_enough(token),
            "generic call-presence token must not create assertion-target affinity: {token}"
        );
    }
    assert!(call_presence_assertion_affinity_token_is_specific_enough(
        "zq_quote_target_token"
    ));
    let prod_src = "pub fn zq_call_presence_owner(path: &std::path::Path) -> String { \
                            zq_render_target_token(path); zq_quote_target_token(\"\") \
                        }\n\
                        fn zq_render_target_token(path: &std::path::Path) -> String { \
                            path.display().to_string() \
                        }\n\
                        fn zq_quote_target_token(input: &str) -> String { input.to_string() }\n\
                        pub fn zq_description_owner(description: &str) -> bool { \
                            description.is_empty(); false \
                        }\n\
                        pub fn zq_variant_owner(variant: &str, arm: &str) -> String { \
                            let _arm = arm.clone(); \
                            variant.to_string(); String::new() \
                        }\n\
                        pub fn zq_collect_source_owner(file: &str, source: &str, current_owner: &str, out: &mut Vec<String>) { \
                            collect_source_facts_from_expr(file, source, current_owner, out); \
                        }\n\
                        fn collect_source_facts_from_expr(_file: &str, _source: &str, _current_owner: &str, _out: &mut Vec<String>) { \
                        }\n\
                        pub fn zq_byte_owner(bytes: &[u8]) -> Vec<u64> { \
                            bytes.iter().map(|byte| u64::from(*byte)).collect() \
                        }\n\
                        pub struct ZqContext { \
                            pub probe: String, \
                            pub class: String, \
                            pub evidence: String, \
                        }\n\
                        pub fn zq_probe_owner(context: &ZqContext) -> String { \
                            zq_missing_evidence(&context.probe, &context.class, &context.evidence); String::new() \
                        }\n\
                        fn zq_missing_evidence(probe: &str, class: &str, evidence: &str) -> String { \
                            format!(\"{probe}:{class}:{evidence}\") \
                        }\n";
    let test = (
        "tests/unrelated.rs",
        "#[test] fn unrelated_path_assertion() { \
                let path = \"target/ripr\"; \
                assert_eq!(path, \"target/ripr\"); \
            }\n\
             #[test] fn unrelated_side_effect_assertion() { \
                 let side_effect = \"target/ripr\"; \
                 assert_eq!(side_effect, \"target/ripr\"); \
             }\n\
             #[test] fn unrelated_description_assertion() { \
                 let description = \"target/ripr\"; \
                 assert!(!description.is_empty()); \
             }\n\
             #[test] fn unrelated_variant_assertion() { \
                 let variant = \"NotFound\"; \
                 let arm = \"fallback\"; \
                 assert_eq!(variant, \"NotFound\"); \
                 assert_eq!(arm, \"fallback\"); \
             }\n\
             #[test] fn unrelated_call_argument_assertion() { \
                 let source = \"src/lib.rs\"; \
                 let current_owner = \"current_owner\"; \
                 let out = \"out\"; \
                 assert_eq!(source, \"src/lib.rs\"); \
                 assert_eq!(current_owner, \"current_owner\"); \
                 assert_eq!(out, \"out\"); \
             }\n\
             #[test] fn unrelated_byte_assertion() { \
                 let bytes = vec![1u8, 2u8]; \
                 let byte = bytes[0]; \
                 assert_eq!(u64::from(byte), 1); \
             }\n\
             #[test] fn unrelated_probe_context_assertion() { \
                 let context = \"probe\"; \
                 let probe = \"alpha\"; \
                 let evidence = \"beta\"; \
                 assert_eq!(context, \"probe\"); \
                 assert_eq!(probe, \"alpha\"); \
                 assert_eq!(evidence, \"beta\"); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/agent_paths.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/agent_paths.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence && s.expression().contains("zq_render_target_token")
        })
        .ok_or_else(|| "zq_render_target_token call_presence seam present".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        evidence.related_tests.is_empty(),
        "generic argument token `path` must not create assertion-target affinity; got {:?}",
        evidence.related_tests
    );

    let description_call_presence = seams
        .iter()
        .find(|s| s.kind() == SeamKind::CallPresence && s.expression().contains("is_empty"))
        .ok_or_else(|| "description is_empty call_presence seam present".to_string())?;
    let description_evidence = evidence_for_seam(description_call_presence, &index);
    assert!(
        description_evidence.related_tests.is_empty(),
        "generic field/method tokens `description` and `is_empty` must not create assertion-target affinity; got {:?}",
        description_evidence.related_tests
    );
    assert_eq!(description_evidence.reach.state, StageState::No);

    let variant_call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence && s.expression().contains("variant.to_string")
        })
        .ok_or_else(|| "variant to_string call_presence seam present".to_string())?;
    let variant_evidence = evidence_for_seam(variant_call_presence, &index);
    assert!(
        variant_evidence.related_tests.is_empty(),
        "generic enum/match tokens `variant` and `arm` must not create assertion-target affinity; got {:?}",
        variant_evidence.related_tests
    );
    assert_eq!(variant_evidence.reach.state, StageState::No);

    let arm_call_presence = seams
        .iter()
        .find(|s| s.kind() == SeamKind::CallPresence && s.expression().contains("arm.clone"))
        .ok_or_else(|| "arm clone call_presence seam present".to_string())?;
    let arm_evidence = evidence_for_seam(arm_call_presence, &index);
    assert!(
        arm_evidence.related_tests.is_empty(),
        "generic match-arm token `arm` must not create assertion-target affinity; got {:?}",
        arm_evidence.related_tests
    );
    assert_eq!(arm_evidence.reach.state, StageState::No);

    let collect_call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.expression().contains("collect_source_facts_from_expr")
        })
        .ok_or_else(|| "collect_source_facts_from_expr call_presence seam present".to_string())?;
    let collect_evidence = evidence_for_seam(collect_call_presence, &index);
    assert!(
        collect_evidence.related_tests.is_empty(),
        "call-presence assertion-target affinity must not match argument/context tokens from the full call expression; got {:?}",
        collect_evidence.related_tests
    );
    assert_eq!(collect_evidence.reach.state, StageState::No);
    let byte_call_presence = seams
        .iter()
        .find(|s| s.kind() == SeamKind::CallPresence && s.expression().contains("u64::from"))
        .ok_or_else(|| "byte conversion call_presence seam present".to_string())?;
    let byte_evidence = evidence_for_seam(byte_call_presence, &index);
    assert!(
        byte_evidence.related_tests.is_empty(),
        "generic conversion tokens `u64`, `from`, `byte`, and `bytes` must not create assertion-target affinity; got {:?}",
        byte_evidence.related_tests
    );
    assert_eq!(byte_evidence.reach.state, StageState::No);
    let probe_call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence && s.expression().contains("zq_missing_evidence")
        })
        .ok_or_else(|| "probe context call_presence seam present".to_string())?;
    let probe_evidence = evidence_for_seam(probe_call_presence, &index);
    assert!(
        probe_evidence.related_tests.is_empty(),
        "generic context tokens `context`, `probe`, and `evidence` must not create assertion-target affinity; got {:?}",
        probe_evidence.related_tests
    );
    assert_eq!(probe_evidence.reach.state, StageState::No);
    assert_eq!(evidence.reach.state, StageState::No);
    Ok(())
}

#[test]
fn given_call_presence_when_direct_owner_call_has_mock_expectation_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/receipt.rs");
    let prod_src = r#"
pub struct Recorder;

impl Recorder {
    pub fn send(&mut self, _value: &str) {}
}

pub fn emit_receipt(recorder: &mut Recorder, value: &str) {
    recorder.send(value);
}
"#;
    let tests = PathBuf::from("tests/receipt_tests.rs");
    let tests_src = r#"
fn receipt_payload() -> String { "sent".to_string() }

#[test]
fn emit_receipt_sends_value() {
    let mut recorder = Recorder;
    let value = receipt_payload();
    emit_receipt(&mut recorder, &value);
    mock_recorder.expect_send().times(1);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/receipt.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::emit_receipt")
                && s.expression().contains("send")
        })
        .ok_or_else(|| "expected send call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.related_tests.iter().any(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall
                && test.oracle_kind == OracleKind::MockExpectation
        }),
        "expected direct owner-call related mock expectation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "call_presence owner calls must not create boundary debt"
    );
    assert_eq!(evidence.propagate.state, StageState::Yes);
    assert_eq!(evidence.observe.state, StageState::Yes);
    assert_eq!(evidence.discriminate.state, StageState::Yes);
    Ok(())
}

#[test]
fn given_call_presence_when_direct_owner_call_uses_turbofish_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline<T: ToString>(input: T) -> String {
    format_output(input.to_string());
    Default::default()
}

fn format_output(input: String) -> String {
    input
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

#[test]
fn direct_generic_owner_call_observes_call_presence() {
    let rendered = render_pipeline::<String>("alpha".to_string());
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.related_tests.iter().any(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall
                && test.test_name == "direct_generic_owner_call_observes_call_presence"
        }),
        "expected turbofish direct owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence turbofish activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "call_presence turbofish owner calls must not create boundary debt"
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("Observed direct owner call for value-insensitive seam"),
        "activation summary should explain direct owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_direct_owner_call_has_space_before_paren_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: String) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: String) -> String {
    input
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

#[test]
fn direct_spaced_owner_call_observes_call_presence() {
    let rendered = render_pipeline ("alpha".to_string());
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.related_tests.iter().any(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall
                && test.test_name == "direct_spaced_owner_call_observes_call_presence"
        }),
        "expected spaced direct owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence spaced owner calls must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "call_presence spaced owner calls must not create boundary debt"
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("Observed direct owner call for value-insensitive seam"),
        "activation summary should explain direct owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_assertion_mentions_short_specific_call_target_then_affinity_remains()
-> Result<(), String> {
    let prod = PathBuf::from("src/agent_paths.rs");
    let prod_src = "pub fn zq_call_presence_owner(path: &std::path::Path) -> String { \
                            zq_render_target_token(path); zq_quote_target_token(\"\") \
                        }\n\
                        fn zq_render_target_token(path: &std::path::Path) -> String { \
                            path.display().to_string() \
                        }\n\
                        fn zq_quote_target_token(input: &str) -> String { input.to_string() }\n";
    let tests = PathBuf::from("tests/target_affinity.rs");
    let tests_src = "#[test] fn unrelated_specific_target_assertion() { \
                let observed = \"zq_render_target_token\"; \
                assert_eq!(observed, \"zq_render_target_token\"); \
            }\n";
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/agent_paths.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence && s.expression().contains("zq_render_target_token")
        })
        .ok_or_else(|| "zq_render_target_token call_presence seam present".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::No,
        "#5335: no related test is seen calling the owner"
    );
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::AssertionTargetAffinity),
        "specific target token should remain eligible for assertion-target affinity; got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.related_tests.iter().any(|test| {
            test.relation_reason == RelationReason::AssertionTargetAffinity
                && test.relation_confidence == RelationConfidence::Medium
        }),
        "assertion-target affinity should stay medium confidence because it does not prove owner execution; got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence
            .activate
            .summary
            .contains("No direct owner call observed for value-insensitive seam"),
        "specific target affinity alone should remain a named owner-call limitation: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence affinity-only activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_wrapper_directly_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_exercises_pipeline() {
        let output = exercise_pipeline();
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected same-file wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the wrapper owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_wrapper_calls_owner_method_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
struct Pipeline;

impl Pipeline {
    fn render_pipeline(&self, input: &str) -> String {
        input.trim().to_string();
        Default::default()
    }
}

fn exercise_pipeline(input: &str) -> String {
    let pipeline = Pipeline;
    pipeline.render_pipeline(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_exercises_pipeline_method() {
        let output = exercise_pipeline(" alpha ");
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::impl Pipeline::render_pipeline")
                && s.expression().contains("trim")
        })
        .ok_or_else(|| "expected render_pipeline method call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected same-file receiver-method wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "method wrapper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the method wrapper owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_wrapper_uses_dynamic_method_receiver_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
struct Pipeline;

impl Pipeline {
    fn render_pipeline(&self, input: &str) -> String {
        input.trim().to_string();
        Default::default()
    }
}

fn pipeline_factory() -> Pipeline {
    Pipeline
}

fn exercise_pipeline(input: &str) -> String {
    pipeline_factory().render_pipeline(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_uses_dynamic_receiver() {
        let output = exercise_pipeline(" alpha ");
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::impl Pipeline::render_pipeline")
                && s.expression().contains("trim")
        })
        .ok_or_else(|| "expected render_pipeline method call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "dynamic receiver method call must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "dynamic receiver method route must not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("No direct owner call observed for value-insensitive seam"),
        "activation summary should keep owner-call limitation, got {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_directly_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected test-local one-hop helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence test-local helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the test-local helper owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_helper_calls_owner_then_logs_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn note() {}

fn exercise_pipeline() -> String {
    let output = render_pipeline("alpha");
    note();
    output
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected helper owner-call relation through direct owner call statement, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "helper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_integration_test_calls_production_wrapper_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::exercise_pipeline;

#[test]
fn production_wrapper_exercises_pipeline() {
    let format_output = exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected production wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "production wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_integration_test_calls_two_hop_production_wrapper_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn build_pipeline(input: &str) -> String {
    render_pipeline(input)
}

pub fn exercise_pipeline(input: &str) -> String {
    build_pipeline(input)
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::exercise_pipeline;

#[test]
fn production_wrapper_chain_exercises_pipeline() {
    let format_output = exercise_pipeline("alpha");
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected bounded production wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "bounded production wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the bounded helper owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_two_hop_production_wrapper_reaches_multiple_owners_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/loop_commands.rs");
    let prod_src = r#"
pub fn quote_arg(value: &str) -> String {
    value.replace(' ', "\\ ");
    Default::default()
}

pub fn normalize_arg(value: &str) -> String {
    value.trim().to_string()
}

pub fn quote_root(root: &str) -> String {
    quote_arg(root)
}

pub fn format_command(root: &str, packet: &str) -> String {
    let root_arg = quote_root(root);
    let packet_arg = normalize_arg(packet);
    format!("ripr start --root {root_arg} --packet {packet_arg}")
}
"#;
    let tests = PathBuf::from("tests/loop_commands_tests.rs");
    let tests_src = r#"
use loop_commands::format_command;

#[test]
fn command_formats_dynamic_args() {
    let command = format_command("tmp root", "gap 1");
    assert_eq!(
        command,
        "ripr start --root tmp\\ root --packet gap 1"
    );
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/loop_commands.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::quote_arg")
                && s.expression().contains("replace")
        })
        .ok_or_else(|| "expected quote_arg call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "mixed-owner production graph must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "mixed-owner production graph must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_production_wrapper_calls_same_owner_multiple_times_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/loop_commands.rs");
    let prod_src = r#"
pub fn shell_arg(value: &str) -> String {
    value.replace(' ', "\\ ");
    Default::default()
}

pub fn agent_start_command(root: &str, packet: &str) -> String {
    let root_arg = shell_arg(root);
    let packet_arg = shell_arg(packet);
    format!("ripr agent start --root {root_arg} --packet {packet_arg}")
}
"#;
    let tests = PathBuf::from("tests/loop_commands_tests.rs");
    let tests_src = r#"
use loop_commands::agent_start_command;

#[test]
fn command_quotes_each_dynamic_arg() {
    let command = agent_start_command("tmp root", "gap 1");
    assert_eq!(
        command,
        "ripr agent start --root tmp\\ root --packet gap\\ 1"
    );
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/loop_commands.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::shell_arg")
                && s.expression().contains("replace")
        })
        .ok_or_else(|| "expected shell_arg call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected same-owner production wrapper relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "same-owner production wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_production_wrapper_calls_multiple_owners_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/loop_commands.rs");
    let prod_src = r#"
pub fn quote_arg(value: &str) -> String {
    value.replace(' ', "\\ ");
    Default::default()
}

pub fn normalize_arg(value: &str) -> String {
    value.trim().to_string()
}

pub fn agent_start_command(root: &str, packet: &str) -> String {
    let root_arg = quote_arg(root);
    let packet_arg = normalize_arg(packet);
    format!("ripr agent start --root {root_arg} --packet {packet_arg}")
}
"#;
    let tests = PathBuf::from("tests/loop_commands_tests.rs");
    let tests_src = r#"
use loop_commands::agent_start_command;

#[test]
fn command_formats_dynamic_args() {
    let command = agent_start_command("tmp root", "gap 1");
    assert_eq!(
        command,
        "ripr agent start --root tmp\\ root --packet gap 1"
    );
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/loop_commands.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::quote_arg")
                && s.expression().contains("replace")
        })
        .ok_or_else(|| "expected quote_arg call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "mixed-owner production wrapper must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "mixed-owner production wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_multi_owner_production_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_both(input: &str) -> String {
    let pipeline = render_pipeline(input);
    let report = render_report(input);
    format!("format_output={pipeline};format_report={report}")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::exercise_both;

#[test]
fn multi_owner_wrapper_observes_pipeline_call_target() {
    let rendered = exercise_both("alpha");
    assert!(rendered.contains("format_output"));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected target-affinity production wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "target-affinity call_presence wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_unit_test_calls_same_file_target_affinity_wrapper_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_both(input: &str) -> String {
    let pipeline = render_pipeline(input);
    let report = render_report(input);
    format!("format_output={pipeline};format_report={report}")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

fn format_report(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_wrapper_observes_pipeline_call_target() {
        let rendered = exercise_both("alpha");
        assert!(rendered.contains("format_output"));
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected same-file target-affinity wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "same-file target-affinity wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_multi_owner_wrapper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_both(input: &str) -> String {
    let pipeline = render_pipeline(input);
    let report = render_report(input);
    format!("format_output={pipeline};format_report={report}")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::exercise_both;

#[test]
fn multi_owner_wrapper_observes_report_call_target() {
    let rendered = exercise_both("alpha");
    assert!(rendered.contains("format_report"));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "other target token must not prove pipeline owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "other-target wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_fanout_helper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_output(input: &str) -> String {
    input.to_string()
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::{render_pipeline, render_report};

fn exercise_both(input: &str) -> String {
    let pipeline = render_pipeline(input);
    let report = render_report(input);
    format!("format_output={pipeline};format_report={report}")
}

#[test]
fn test_local_fanout_observes_report_call_target() {
    let rendered = exercise_both("alpha");
    assert!(rendered.contains("format_report"));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "test-local fanout helper must not bypass target affinity: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "test-local fanout helper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_production_wrapper_name_is_ambiguous_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::exercise_pipeline;

#[test]
fn ambiguous_production_wrapper_keeps_pipeline_limited() {
    let format_output = exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "ambiguous production wrapper name must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_call_presence_when_module_qualified_ambiguous_production_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    let tests_src = r#"
#[test]
fn qualified_wrapper_observes_pipeline_call_target() {
    let format_output = pipeline::exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected module-qualified target-affinity wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "qualified target-affinity wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_aliased_module_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    let tests_src = r#"
use crate::pipeline as pipe;

#[test]
fn aliased_wrapper_observes_pipeline_call_target() {
    let format_output = pipe::exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected aliased module target-affinity wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "aliased target-affinity wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_a_module_alias_is_ambiguous_then_no_relation_is_credited()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    // #3487 review: same-scope ambiguity was pinned at the resolver only. Two
    // `#[cfg]`-gated file-scope imports bind one alias to different owners —
    // the compiling case — and no static reading can choose between them.
    let ambiguous = PathBuf::from("tests/ambiguous_tests.rs");
    let ambiguous_src = r#"
#[cfg(unix)]
use crate::pipeline as pipe;
#[cfg(windows)]
use crate::report as pipe;

#[test]
fn ambiguous_alias_must_not_credit_an_owner() {
    let format_output = pipe::exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    // Positive control in the same index: without it, an absent relation could
    // mean the fixture never reached the production path at all.
    let unique = PathBuf::from("tests/unique_tests.rs");
    let unique_src = r#"
use crate::pipeline as clear;

#[test]
fn unique_alias_is_credited() {
    let format_output = clear::exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (ambiguous, ambiguous_src),
        (unique, unique_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);
    let credited = evidence
        .related_tests
        .iter()
        .filter(|test| test.relation_reason == RelationReason::HelperOwnerCall)
        .map(|test| test.test_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        credited,
        vec!["unique_alias_is_credited"],
        "an ambiguous same-scope alias must not credit an owner, while a unique \
         alias in the same index still does: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_call_presence_when_nested_test_module_rebinds_a_module_alias_then_each_relation_keeps_its_own_target()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    // #3413: the outer alias binds `pipe` to `report`; the nested test module
    // rebinds the same alias to `pipeline`. Neither binding may overwrite the
    // other, and neither test may be credited against the other's target.
    let tests_src = r#"
use crate::report as pipe;

#[test]
fn outer_module_test_observes_report_target() {
    let format_report = pipe::exercise_pipeline();
    assert_eq!(format_report, "beta");
}

mod nested {
    use crate::pipeline as pipe;

    #[test]
    fn nested_module_test_observes_pipeline_target() {
        let format_output = pipe::exercise_pipeline();
        assert_eq!(format_output, "alpha");
    }
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests.clone(), tests_src),
    ])?;

    let pipeline_seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let pipeline_call_presence = pipeline_seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;
    let pipeline_evidence = evidence_for_seam(pipeline_call_presence, &index);
    let pipeline_related = pipeline_evidence
        .related_tests
        .iter()
        .filter(|test| test.relation_reason == RelationReason::HelperOwnerCall)
        .collect::<Vec<_>>();
    assert_eq!(
        pipeline_related
            .iter()
            .map(|test| test.test_name.as_str())
            .collect::<Vec<_>>(),
        vec!["nested_module_test_observes_pipeline_target"],
        "only the nested rebinding may reach the pipeline owner: {:?}",
        pipeline_evidence.related_tests
    );
    let nested_related = pipeline_related
        .first()
        .ok_or_else(|| "expected nested pipeline helper owner-call relation".to_string())?;
    assert_eq!(nested_related.file, tests);
    let nested_target = nested_related
        .test_target
        .as_ref()
        .ok_or_else(|| "nested pipeline relation lost its indexed test target".to_string())?;
    let nested_function = index
        .tests()
        .iter()
        .find(|test| test.name == "nested_module_test_observes_pipeline_target")
        .ok_or_else(|| "nested test must be indexed".to_string())?;
    // Bind the claimed producer-owned symbol identity, not only a
    // reconstructable path/name/line tuple.
    assert_eq!(
        nested_target.symbol_id().to_string(),
        "tests/contract_tests.rs::nested::nested_module_test_observes_pipeline_target",
        "the indexed identity must retain the nested module path"
    );
    assert_eq!(nested_target.line(), nested_function.start_line);
    assert_eq!(nested_target.file(), nested_function.file);
    assert_eq!(
        pipeline_call_presence.owner(),
        "src/pipeline.rs::render_pipeline",
        "the credited relation must belong to the pipeline owner seam"
    );
    assert_eq!(pipeline_evidence.activate.state, StageState::Yes);

    let report_seams = inventory_seams_from_index(&[PathBuf::from("src/report.rs")], &index);
    let report_call_presence = report_seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_report")
                && s.expression().contains("format_report")
        })
        .ok_or_else(|| "expected render_report call_presence seam".to_string())?;
    let report_evidence = evidence_for_seam(report_call_presence, &index);
    assert_eq!(
        report_evidence
            .related_tests
            .iter()
            .filter(|test| test.relation_reason == RelationReason::HelperOwnerCall)
            .map(|test| test.test_name.as_str())
            .collect::<Vec<_>>(),
        vec!["outer_module_test_observes_report_target"],
        "the outer alias must stay bound to the report owner: {:?}",
        report_evidence.related_tests
    );
    assert_eq!(report_evidence.activate.state, StageState::Yes);
    Ok(())
}

#[test]
fn given_call_presence_when_bare_aliased_module_wrapper_has_target_affinity_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    let tests_src = r#"
use pipeline as pipe;

#[test]
fn bare_aliased_wrapper_observes_pipeline_call_target() {
    let format_output = pipe::exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "bare module alias must not prove a local wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "bare aliased wrapper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_imported_module_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let loop_commands = PathBuf::from("src/agent/loop_commands.rs");
    let loop_commands_src = r#"
use std::path::Path;

pub fn display_path(path: &Path) -> String {
    path.display().to_string()
}

pub fn shell_path(path: &Path) -> String {
    shell_arg(&display_path(path));
    Default::default()
}

pub fn shell_arg(value: &str) -> String {
    value.to_string()
}
"#;
    let pilot_commands = PathBuf::from("src/output/pilot/commands.rs");
    let pilot_commands_src = r#"
use crate::agent::loop_commands::{self, display_path};
use std::path::Path;

pub fn pilot_paths(root: &Path, after: &Path) -> String {
    let root = display_path(root);
    let after = loop_commands::shell_path(after);
    format!("display_path={root};shell_arg={after}")
}
"#;
    let tests = PathBuf::from("tests/pilot_commands_tests.rs");
    let tests_src = r#"
use output::pilot::commands::pilot_paths;
use std::path::Path;

#[test]
fn pilot_paths_preserve_shell_arg_route() {
    let rendered = pilot_paths(Path::new("."), Path::new("target/out file.json"));
    assert!(rendered.contains("shell_arg="));
}
"#;
    let index = index_from_files(&[
        (loop_commands, loop_commands_src),
        (pilot_commands, pilot_commands_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/agent/loop_commands.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::shell_path")
                && s.expression().contains("shell_arg")
        })
        .ok_or_else(|| "expected shell_path call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected imported-module wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "imported module call_presence wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_direct_imported_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

pub fn reveal_evidence(input: &str) -> String {
    reveal_marker(input)
}

fn format_marker(input: &str) -> String {
    input.to_string()
}

fn reveal_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
use crate::analysis::classify::{reach_evidence as reach, reveal_evidence};

pub fn gather(input: &str) -> String {
    let reach = reach(input);
    let reveal = reveal_evidence(input);
    format!("format_marker={reach};reveal_marker={reveal}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn direct_imported_wrapper_observes_format_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("format_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected direct imported target-affinity wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "direct imported target-affinity wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_crate_qualified_wrapper_has_target_affinity_then_activation_is_yes()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

pub fn reveal_evidence(input: &str) -> String {
    reveal_marker(input)
}

fn format_marker(input: &str) -> String {
    input.to_string()
}

fn reveal_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
pub fn gather(input: &str) -> String {
    let reach = crate::analysis::classify::reach_evidence(input);
    let reveal = crate::analysis::classify::reveal_evidence(input);
    format!("format_marker={reach};reveal_marker={reveal}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn crate_qualified_wrapper_observes_format_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("format_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected crate-qualified target-affinity wrapper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "crate-qualified target-affinity wrapper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_crate_qualified_wrapper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

pub fn reveal_evidence(input: &str) -> String {
    reveal_marker(input)
}

fn format_marker(input: &str) -> String {
    input.to_string()
}

fn reveal_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
pub fn gather(input: &str) -> String {
    let reach = crate::analysis::classify::reach_evidence(input);
    let reveal = crate::analysis::classify::reveal_evidence(input);
    format!("format_marker={reach};reveal_marker={reveal}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn crate_qualified_wrapper_observes_reveal_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("reveal_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "crate-qualified other target token must not prove wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "crate-qualified other-target wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_bare_qualified_wrapper_has_target_affinity_then_activation_stays_unknown()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

fn format_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
pub fn gather(input: &str) -> String {
    let reach = analysis::classify::reach_evidence(input);
    format!("format_marker={reach}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn bare_qualified_wrapper_mentions_format_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("format_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "bare qualified owner path must not prove a crate-local owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "bare qualified wrapper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_crate_qualified_owner_exists_only_in_other_package_then_activation_stays_unknown()
-> Result<(), String> {
    let alpha_owner = PathBuf::from("crates/alpha/src/analysis/other.rs");
    let alpha_owner_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

fn format_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let alpha_wrapper = PathBuf::from("crates/alpha/src/analysis/classifier/evidence.rs");
    let alpha_wrapper_src = r#"
pub fn gather(input: &str) -> String {
    let reach = crate::analysis::classify::reach_evidence(input);
    format!("format_marker={reach}")
}
"#;
    let beta_owner = PathBuf::from("crates/beta/src/analysis/classify.rs");
    let beta_owner_src = r#"
pub fn reach_evidence(input: &str) -> String {
    beta_marker(input)
}

fn beta_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("crates/alpha/tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use alpha::analysis::classifier::evidence::gather;

#[test]
fn crate_qualified_wrapper_mentions_format_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("format_marker"));
}
"#;
    let index = index_from_files(&[
        (alpha_owner, alpha_owner_src),
        (alpha_wrapper, alpha_wrapper_src),
        (beta_owner, beta_owner_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(
        &[PathBuf::from("crates/alpha/src/analysis/other.rs")],
        &index,
    );
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected alpha reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "crate-qualified call must not resolve through another package's owner map: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "cross-package crate-qualified miss must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_external_direct_import_matches_local_owner_name_then_activation_stays_unknown()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

fn format_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
use external_crate::{reach_evidence as reach};

pub fn gather(input: &str) -> String {
    let reach = reach(input);
    format!("format_marker={reach}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn external_direct_import_mentions_format_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("format_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "external direct import must not prove a local owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "external direct import activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_ambiguous_direct_import_owner_name_then_activation_stays_unknown()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

fn format_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let alternate = PathBuf::from("src/analysis/alternate.rs");
    let alternate_src = r#"
pub fn reach_evidence(input: &str) -> String {
    alternate_marker(input)
}

fn alternate_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
use crate::analysis::classify::reach_evidence as reach;

pub fn gather(input: &str) -> String {
    let reach = reach(input);
    format!("format_marker={reach}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn ambiguous_direct_import_mentions_format_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("format_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (alternate, alternate_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "ambiguous direct import owner name must not prove wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "ambiguous direct import activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_module_qualified_wrapper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    let tests_src = r#"
#[test]
fn qualified_wrapper_observes_report_call_target() {
    let rendered = pipeline::exercise_pipeline();
    assert!(rendered.contains("format_report"));
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "other target token must not prove qualified wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "other-target qualified wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_aliased_module_wrapper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_pipeline() -> String {
    render_report("beta")
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/contract_tests.rs");
    let tests_src = r#"
use crate::pipeline as pipe;

#[test]
fn aliased_wrapper_observes_report_call_target() {
    let rendered = pipe::exercise_pipeline();
    assert!(rendered.contains("format_report"));
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "aliased other target token must not prove wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "aliased other-target wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_direct_imported_wrapper_asserts_other_target_then_activation_stays_unknown()
-> Result<(), String> {
    let classify = PathBuf::from("src/analysis/classify.rs");
    let classify_src = r#"
pub fn reach_evidence(input: &str) -> String {
    format_marker(input);
    Default::default()
}

pub fn reveal_evidence(input: &str) -> String {
    reveal_marker(input)
}

fn format_marker(input: &str) -> String {
    input.to_string()
}

fn reveal_marker(input: &str) -> String {
    input.to_string()
}
"#;
    let evidence = PathBuf::from("src/analysis/classifier/evidence.rs");
    let evidence_src = r#"
use crate::analysis::classify::{reach_evidence as reach, reveal_evidence};

pub fn gather(input: &str) -> String {
    let reach = reach(input);
    let reveal = reveal_evidence(input);
    format!("format_marker={reach};reveal_marker={reveal}")
}
"#;
    let tests = PathBuf::from("tests/classifier_evidence_tests.rs");
    let tests_src = r#"
use analysis::classifier::evidence::gather;

#[test]
fn direct_imported_wrapper_observes_reveal_marker_target() {
    let rendered = gather("alpha");
    assert!(rendered.contains("reveal_marker"));
}
"#;
    let index = index_from_files(&[
        (classify, classify_src),
        (evidence, evidence_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/analysis/classify.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::reach_evidence")
                && s.expression().contains("format_marker")
        })
        .ok_or_else(|| "expected reach_evidence call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "direct imported other target token must not prove wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "direct imported other-target wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_shadows_production_wrapper_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
fn exercise_pipeline() -> String {
    "alpha".to_string()
}

#[test]
fn local_shadow_keeps_pipeline_limited() {
    let format_output = exercise_pipeline();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "test-local shadow must not inherit production wrapper relation: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_shadows_target_affinity_wrapper_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

pub fn render_report(input: &str) -> String {
    format_report(input)
}

pub fn exercise_both(input: &str) -> String {
    let pipeline = render_pipeline(input);
    let report = render_report(input);
    format!("format_output={pipeline};format_report={report}")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

fn format_report(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    fn exercise_both(_: &str) -> String {
        "format_output".to_string()
    }

    #[test]
    fn local_shadow_only_mentions_target() {
        let rendered = exercise_both("alpha");
        assert!(rendered.contains("format_output"));
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "test-local target-affinity shadow must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.observed_values.is_empty(),
        "test-local target-affinity shadow must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_unique_test_support_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let support = PathBuf::from("tests/support.rs");
    let support_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use support::exercise_pipeline;

#[test]
fn pipeline_from_support_helper() {
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (support, support_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected unique test-support helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence support helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the unique support helper owner-call route: {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_duplicate_test_support_helpers_share_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use support_a::exercise_pipeline;

#[test]
fn pipeline_from_support_helper() {
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[
        (prod, prod_src),
        (support_a, support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected duplicate same-owner support helpers to prove helper-owner relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "call_presence duplicate support helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}
#[test]
fn given_call_presence_when_test_support_helper_name_is_ambiguous_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("alpha")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
#[test]
fn ambiguous_support_helper_smoke() {
    let rendered = exercise_pipeline();
    assert!(!rendered.is_empty());
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a, support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "ambiguous test-support helper name must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_call_presence_when_direct_imported_ambiguous_support_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use support_a::exercise_pipeline;

#[test]
fn direct_imported_support_helper_reaches_pipeline() {
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a, support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected direct imported support helper to disambiguate owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "direct imported support helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_aliased_direct_imported_support_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn calculate(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn summarize(input: &str) -> String {
    format_report(input);
    Default::default()
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
pub fn exercise_support() -> String {
    run("alpha")
}

use crate::pipeline::calculate as run;

#[cfg(test)]
mod nested_shadow {
use crate::report::summarize as run;

    pub fn nested_exercise() -> String {
        run("beta")
    }
}

pub fn exercise_after() -> String {
    run("gamma")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::summarize;

pub fn exercise() -> String {
    summarize("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use support_a::{
    exercise_support as exercise,
    exercise_after as after,
};

#[test]
fn aliased_direct_imported_support_helper_reaches_pipeline() {
    let rendered = exercise();
    assert_eq!(rendered, "alpha");
    assert_eq!(support_a::exercise_support(), "alpha");
    assert_eq!(after(), "gamma");
    assert_eq!(support_a::nested_shadow::nested_exercise(), "beta");
}
"#;
    let scoped_aliases = direct_function_import_aliases(support_a_src);
    let run = scoped_aliases
        .get("run")
        .ok_or_else(|| "support alias run should be indexed".to_string())?;
    let binding_for = |needle: &str| -> Result<(&str, &str), String> {
        let line = support_a_src
            .lines()
            .position(|line| line.contains(needle))
            .map(|line| line + 1)
            .ok_or_else(|| format!("missing support call {needle}"))?;
        let binding = run
            .binding_at(line)
            .ok_or_else(|| format!("unresolved support alias at {needle}"))?;
        Ok((binding.module_path.as_str(), binding.name.as_str()))
    };
    assert_eq!(binding_for("run(\"alpha\")")?, ("pipeline", "calculate"));
    assert_eq!(binding_for("run(\"beta\")")?, ("report", "summarize"));
    assert_eq!(binding_for("run(\"gamma\")")?, ("pipeline", "calculate"));
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a.clone(), support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    for (helper, argument) in [
        ("exercise_support", "alpha"),
        ("nested_exercise", "beta"),
        ("exercise_after", "gamma"),
    ] {
        let function = index
            .functions()
            .iter()
            .find(|function| {
                function.name == helper
                    && function.file.as_path() == Path::new("tests/support_a.rs")
            })
            .ok_or_else(|| format!("missing helper identity {helper}"))?;
        assert!(
            function
                .calls
                .iter()
                .any(|call| call.name == "run" && call.text.contains(argument)),
            "helper {helper} must retain its direct aliased call to {argument}"
        );
    }
    let aliases_by_file = direct_function_import_aliases_by_file(&index);
    let owner_names_by_module_path = production_owner_names_by_module_path(&index);
    let owner_names = owner_names_by_module_path
        .values()
        .flat_map(|names| names.iter().cloned())
        .collect::<std::collections::BTreeSet<_>>();
    let unambiguous_owner_names = unambiguous_production_owner_names_by_package(&index)
        .values()
        .flat_map(|names| names.iter().cloned())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(unambiguous_owner_names.contains("calculate"));
    assert!(unambiguous_owner_names.contains("summarize"));
    assert!(
        owner_names_by_module_path
            .get("pipeline")
            .is_some_and(|names| names.contains("calculate"))
            && owner_names_by_module_path
                .get("report")
                .is_some_and(|names| names.contains("summarize")),
        "pipeline/report fixture must expose distinct indexed owners"
    );
    assert_ne!(
        owner_names_by_module_path.get("pipeline"),
        owner_names_by_module_path.get("report")
    );
    for (helper, expected_owner, expected_module) in [
        ("exercise_support", "calculate", "pipeline"),
        ("nested_exercise", "summarize", "report"),
        ("exercise_after", "calculate", "pipeline"),
    ] {
        let function = index
            .functions()
            .iter()
            .find(|function| {
                function.name == helper
                    && function.file.as_path() == Path::new("tests/support_a.rs")
            })
            .ok_or_else(|| format!("missing helper identity {helper}"))?;
        let owners = direct_imported_owner_calls_for_function(
            function,
            aliases_by_file.get(&support_a),
            Some(&owner_names),
            &owner_names_by_module_path,
        );
        assert_eq!(
            owners,
            std::collections::BTreeSet::from([expected_owner.to_string()]),
            "helper {helper} must resolve exactly to {expected_owner}"
        );
        let call = function
            .calls
            .iter()
            .find(|call| call.name == "run")
            .ok_or_else(|| format!("missing aliased call for {helper}"))?;
        let binding = aliases_by_file
            .get(&support_a)
            .and_then(|aliases| aliases.get("run"))
            .and_then(|alias| alias.binding_at(call.line))
            .ok_or_else(|| format!("missing binding for {helper}"))?;
        assert_eq!(
            binding.module_path, expected_module,
            "helper {helper} must resolve through the expected owner module"
        );
    }
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::calculate")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected calculate call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    let pipeline_related = evidence
        .related_tests
        .iter()
        .find(|test| test.relation_reason == RelationReason::HelperOwnerCall)
        .ok_or_else(|| "expected pipeline helper owner-call relation".to_string())?;
    assert_eq!(
        pipeline_related.test_name,
        "aliased_direct_imported_support_helper_reaches_pipeline"
    );
    assert_eq!(
        pipeline_related.file,
        PathBuf::from("tests/pipeline_tests.rs")
    );
    assert!(
        pipeline_related.test_target.is_some(),
        "pipeline helper relation must retain exact indexed test identity"
    );
    let pipeline_target = pipeline_related.test_target.as_ref().ok_or_else(|| {
        "pipeline helper relation lost its indexed test target after presence check".to_string()
    })?;
    let pipeline_function = index
        .functions()
        .iter()
        .find(|function| {
            function.source_role.is_evidence_role()
                && function.name == pipeline_related.test_name
                && function.file == pipeline_related.file
        })
        .ok_or_else(|| "missing indexed pipeline test target".to_string())?;
    assert_eq!(
        pipeline_target.symbol_id().0,
        pipeline_function.id.0,
        "pipeline evidence must retain the exact indexed test symbol"
    );
    assert_eq!(pipeline_target.file(), pipeline_function.file.as_path());
    assert_eq!(pipeline_target.line(), pipeline_function.start_line);
    assert!(
        evidence.observed_values.is_empty(),
        "aliased direct imported support helper activation must not invent values: {:?}",
        evidence.observed_values
    );

    let report_seams = inventory_seams_from_index(&[PathBuf::from("src/report.rs")], &index);
    let report_call_presence = report_seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::summarize")
                && s.expression().contains("format_report")
        })
        .ok_or_else(|| "expected report summarize call_presence seam".to_string())?;
    let report_evidence = evidence_for_seam(report_call_presence, &index);
    let report_related = report_evidence
        .related_tests
        .iter()
        .find(|test| test.relation_reason == RelationReason::HelperOwnerCall)
        .ok_or_else(|| "expected report helper owner-call relation".to_string())?;
    assert_eq!(
        report_related.test_name,
        "aliased_direct_imported_support_helper_reaches_pipeline"
    );
    assert_eq!(
        report_related.file,
        PathBuf::from("tests/pipeline_tests.rs")
    );
    assert!(
        report_related.test_target.is_some(),
        "report helper relation must retain exact indexed test identity"
    );
    let report_target = report_related.test_target.as_ref().ok_or_else(|| {
        "report helper relation lost its indexed test target after presence check".to_string()
    })?;
    let report_function = index
        .functions()
        .iter()
        .find(|function| {
            function.source_role.is_evidence_role()
                && function.name == report_related.test_name
                && function.file == report_related.file
        })
        .ok_or_else(|| "missing indexed report test target".to_string())?;
    assert_eq!(
        report_target.symbol_id().0,
        report_function.id.0,
        "report evidence must retain the exact indexed test symbol"
    );
    assert_eq!(report_target.file(), report_function.file.as_path());
    assert_eq!(report_target.line(), report_function.start_line);
    Ok(())
}

#[test]
fn same_name_production_owner_is_excluded_from_unambiguous_candidates() -> Result<(), String> {
    let index = index_from_files(&[
        (
            PathBuf::from("src/one.rs"),
            "pub fn calculate(input: &str) -> String { input.to_string() }",
        ),
        (
            PathBuf::from("src/two.rs"),
            "pub fn calculate(input: &str) -> String { input.to_string() }",
        ),
    ])?;
    let unambiguous = unambiguous_production_owner_names_by_package(&index);
    assert!(
        !unambiguous
            .values()
            .any(|names| names.contains("calculate"))
    );
    Ok(())
}

#[test]
fn wrong_binding_mutation_is_exposed_by_full_production_evidence_path() -> Result<(), String> {
    let index = index_from_files(&[
        (
            PathBuf::from("src/pipeline.rs"),
            "pub fn calculate(input: &str) -> String { input.to_string(); Default::default() }",
        ),
        (
            PathBuf::from("src/report.rs"),
            "pub fn summarize(input: &str) -> String { input.to_string() }",
        ),
        (
            PathBuf::from("tests/support_a.rs"),
            "pub fn exercise() -> String { run(\"mutated\") }\nuse crate::report::summarize as run;",
        ),
        (
            PathBuf::from("tests/pipeline_tests.rs"),
            "use support_a::exercise;\n#[test] fn mutated_binding_is_not_pipeline_evidence() { assert_eq!(exercise(), \"mutated\"); }",
        ),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::CallPresence && seam.expression().contains("input"))
        .ok_or_else(|| "missing mutated pipeline call seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall)
    );
    Ok(())
}

#[test]
fn given_call_presence_when_direct_imported_support_helper_targets_other_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use support_b::exercise_pipeline;

#[test]
fn direct_imported_support_helper_reaches_report() {
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "beta");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::No,
        "#5335: no related test is seen calling the owner"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "direct imported support helper for another owner must not prove this owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "other-owner support helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_direct_imported_external_helper_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use external_support::exercise_pipeline;

#[test]
fn external_direct_import_mentions_pipeline() {
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[(pipeline, pipeline_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::No,
        "#5335: no related test is seen calling the owner"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "external direct imported helper must not prove a local owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "external direct imported helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_block_local_direct_imported_helper_is_not_file_scoped_then_activation_stays_unknown()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
#[test]
fn block_local_import_reaches_pipeline() {
    use support_a::exercise_pipeline;
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "alpha");
}

#[test]
fn sibling_without_import_mentions_pipeline() {
    let rendered = exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a.clone(), support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_ne!(evidence.activate.state, StageState::Yes);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "block-local direct helper import must not leak to sibling tests: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "block-local direct helper import must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_ambiguous_support_helper_is_module_qualified_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
#[test]
fn qualified_support_helper_reaches_pipeline() {
    let rendered = support_a::exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a.clone(), support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected qualified support helper to disambiguate helper-owner relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "qualified call_presence helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_qualified_support_helper_targets_other_owner_then_no_helper_relation()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
#[test]
fn qualified_support_helper_reaches_report() {
    let rendered = support_b::exercise_pipeline();
    assert_eq!(rendered, "beta");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a.clone(), support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "qualified helper for another owner must not prove pipeline owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "other-owner qualified helper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_crate_qualified_support_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
#[test]
fn crate_qualified_support_helper_reaches_pipeline() {
    let rendered = crate::support_a::exercise_pipeline();
    assert_eq!(rendered, "alpha");
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a.clone(), support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected crate-qualified support helper to prove helper-owner relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "crate-qualified call_presence helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_super_qualified_support_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let pipeline = PathBuf::from("src/pipeline.rs");
    let pipeline_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let report = PathBuf::from("src/report.rs");
    let report_src = r#"
pub fn render_report(input: &str) -> String {
    format_report(input)
}

fn format_report(input: &str) -> String {
    input.to_string()
}
"#;
    let support_a = PathBuf::from("tests/support_a.rs");
    let support_a_src = r#"
use pipeline::render_pipeline;

pub fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}
"#;
    let support_b = PathBuf::from("tests/support_b.rs");
    let support_b_src = r#"
use report::render_report;

pub fn exercise_pipeline() -> String {
    render_report("beta")
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
mod nested {
    #[test]
    fn super_qualified_support_helper_reaches_pipeline() {
        let rendered = super::support_a::exercise_pipeline();
        assert_eq!(rendered, "alpha");
    }
}
"#;
    let index = index_from_files(&[
        (pipeline, pipeline_src),
        (report, report_src),
        (support_a.clone(), support_a_src),
        (support_b, support_b_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected super-qualified support helper to prove helper-owner relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "super-qualified call_presence helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_qualified_support_helper_only_in_comment_or_string_then_call_match_is_ignored() {
    let cleaned = strip_comments_and_strings(
        "let doc = \"support_a::exercise_pipeline()\"; // support_a::exercise_pipeline()",
    );
    assert!(!code_contains_qualified_helper_call(
        &cleaned,
        "support_a",
        "exercise_pipeline"
    ));
    assert!(code_contains_qualified_helper_call(
        "let rendered = support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
    assert!(code_contains_qualified_helper_call(
        "let rendered = crate::support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
    assert!(code_contains_qualified_helper_call(
        "let rendered = self::support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
    assert!(code_contains_qualified_helper_call(
        "let rendered = super::support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
    assert!(!code_contains_qualified_helper_call(
        "let rendered = other_support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
    assert!(!code_contains_qualified_helper_call(
        "let rendered = my_super::support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
    assert!(!code_contains_qualified_helper_call(
        "let rendered = other::support_a::exercise_pipeline();",
        "support_a",
        "exercise_pipeline"
    ));
}

#[test]
fn direct_delegate_wrapper_name_preserves_turbofish_constructor() {
    assert_eq!(direct_delegate_wrapper_name("Ok::<String, ()>"), "Ok");
    assert_eq!(
        direct_delegate_wrapper_name("decorate::<String>"),
        "decorate"
    );
    assert_eq!(direct_delegate_wrapper_name("Box::<String>::new"), "new");
}

#[test]
fn direct_delegate_condition_prefix_accepts_only_leading_condition_owner_call() {
    assert!(direct_delegate_condition_prefix_is_allowed("if"));
    assert!(direct_delegate_condition_prefix_is_allowed("if !"));
    assert!(!direct_delegate_condition_prefix_is_allowed("} else if"));
    assert!(!direct_delegate_condition_prefix_is_allowed(
        "    } else if"
    ));
    assert!(!direct_delegate_condition_prefix_is_allowed("} else if !"));
    assert!(!direct_delegate_condition_prefix_is_allowed("if ready &&"));
    assert!(!direct_delegate_condition_prefix_is_allowed("while"));
    assert!(!direct_delegate_condition_prefix_is_allowed("match"));
}

#[test]
fn direct_receiver_method_prefix_accepts_only_leading_condition_receiver_call() {
    assert!(direct_receiver_method_prefix_is_allowed("pipeline."));
    assert!(direct_receiver_method_prefix_is_allowed("if pipeline."));
    assert!(direct_receiver_method_prefix_is_allowed("if !pipeline."));
    assert!(direct_receiver_method_prefix_is_allowed("if ! pipeline."));
    assert!(!direct_receiver_method_prefix_is_allowed(
        "} else if pipeline."
    ));
    assert!(!direct_receiver_method_prefix_is_allowed(
        "if pipeline.ready && other."
    ));
    assert!(!direct_receiver_method_prefix_is_allowed(
        "pipeline_factory()."
    ));
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_option_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> Option<String> {
    Some(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline().unwrap();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected option-wrapped helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "option-wrapped call_presence helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "option-wrapped call_presence helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_result_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> Result<String, ()> {
    Ok(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline().unwrap();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected result-wrapped helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "result-wrapped call_presence helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "result-wrapped call_presence helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_result_turbofish_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> Result<String, ()> {
    Ok::<String, ()>(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline().unwrap();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected result turbofish helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "result turbofish helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "result turbofish helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_err_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> Result<(), String> {
    Err(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let format_output = exercise_pipeline().unwrap_err();
    assert_eq!(format_output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected Err-wrapped helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "Err-wrapped call_presence helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "Err-wrapped call_presence helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_unwraps_owner_call_result_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> Result<String, ()> {
    Ok(format_output(input));
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline("alpha").unwrap()
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected unwrap helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "unwrap helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "unwrap helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_expects_owner_call_result_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> Result<String, ()> {
    Ok(format_output(input));
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline("alpha").expect("pipeline should render")
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected expect helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "expect helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "expect helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_borrows_owner_call_result_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> Result<String, ()> {
    Ok(format_output(input));
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline("alpha").as_ref().unwrap().clone()
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected as_ref borrow-chain helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "as_ref borrow-chain helper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "as_ref borrow-chain helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_trims_owner_call_result_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline(" alpha ").trim().to_string()
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected trim-chain helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "trim-chain helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_uses_unknown_owner_call_chain_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline("alpha").normalize()
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "unknown post-owner method chain must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "unknown post-owner method-chain activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_assertion_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn assert_pipeline_output() {
    assert_eq!(render_pipeline("alpha"), "alpha");
}

#[test]
fn helper_asserts_pipeline_output() {
    assert_pipeline_output();
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected assertion helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "assertion helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "assertion helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_equality_helper_calls_owner_as_later_arg_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn assert_pipeline_output(expected: &str) {
    assert_eq!(expected, render_pipeline("alpha"));
}

#[test]
fn helper_asserts_pipeline_output() {
    assert_pipeline_output("alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected equality helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "equality helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "equality helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_assert_message_arg_calls_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn assert_pipeline_output() {
    assert!(true, "{}", render_pipeline("alpha"));
}

#[test]
fn helper_asserts_pipeline_output() {
    assert_pipeline_output();
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "assert message argument must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "assert message argument must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_assert_macro_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn assert_pipeline_output() {
    assert!(render_pipeline("alpha") == "alpha");
}

#[test]
fn helper_asserts_pipeline_output() {
    assert_pipeline_output();
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected assert macro helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "assert macro helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "assert macro helper activation must not create boundary debt"
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_assert_macro_short_circuits_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn assert_pipeline_output(enabled: bool) {
    assert!(enabled && render_pipeline("alpha") == "alpha");
}

#[test]
fn helper_asserts_pipeline_output() {
    assert_pipeline_output(true);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "short-circuiting assert macro must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "short-circuiting assert macro activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_matches_macro_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> bool {
    is_alpha(input);
    Default::default()
}

fn is_alpha(input: &str) -> bool {
    input == "alpha"
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> bool {
    matches!(render_pipeline("alpha"), true)
}

#[test]
fn helper_exercises_pipeline() {
    assert!(exercise_pipeline());
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("is_alpha")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected matches macro helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "matches macro helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_matches_macro_short_circuits_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> bool {
    is_alpha(input);
    Default::default()
}

fn is_alpha(input: &str) -> bool {
    input == "alpha"
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline(enabled: bool) -> bool {
    matches!(enabled && render_pipeline("alpha"), true)
}

#[test]
fn helper_exercises_pipeline() {
    assert!(exercise_pipeline(true));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("is_alpha")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "short-circuiting matches macro must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "short-circuiting matches macro activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_dbg_macro_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    dbg!(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected dbg macro helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "dbg macro helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_dbg_macro_short_circuits_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> bool {
    is_alpha(input);
    Default::default()
}

fn is_alpha(input: &str) -> bool {
    input == "alpha"
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline(enabled: bool) -> bool {
    dbg!(enabled && render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    assert!(exercise_pipeline(true));
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("is_alpha")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "short-circuiting dbg macro must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "short-circuiting dbg macro activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_format_macro_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    format!("pipeline={}", render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "pipeline=alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected format macro helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "format macro helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_format_args_macro_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    std::fmt::format(format_args!("pipeline={}", render_pipeline("alpha")))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "pipeline=alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected format_args macro helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "format_args macro helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_format_args_macro_short_circuits_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline(enabled: bool) -> String {
    std::fmt::format(format_args!("pipeline={}", enabled && render_pipeline("alpha").is_empty()))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline(true);
    assert_eq!(output, "pipeline=false");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "short-circuiting format_args macro must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "short-circuiting format_args macro activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_block_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    { render_pipeline("alpha") }
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected block helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "block helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_conditionally_calls_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline(enabled: bool) -> String {
    if enabled { render_pipeline("alpha") } else { "beta".to_string() }
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline(true);
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "conditional block helper must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "conditional helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_vec_macro_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> Vec<String> {
    vec![render_pipeline("alpha")]
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output[0], "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected vec macro helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "vec macro helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_array_literal_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> [String; 1] {
    [render_pipeline("alpha")]
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output[0], "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected array literal helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "array literal helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_tuple_literal_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> (String, bool) {
    (render_pipeline("alpha"), true)
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output.0, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected tuple literal helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "tuple literal helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_unknown_macro_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

macro_rules! trace_value {
    ($value:expr) => {
        $value
    };
}

fn exercise_pipeline() -> String {
    trace_value!(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "unknown macro wrapper must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.observed_values.is_empty(),
        "unknown macro wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_helper_wraps_owner_call_with_non_container_call_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn decorate(input: String) -> String {
    input
}

fn exercise_pipeline() -> String {
    decorate(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "non-container wrapper must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.observed_values.is_empty(),
        "non-container wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_std_identity_then_activation_is_yes()
-> Result<(), String> {
    for identity_path in [
        "std::convert::identity",
        "::std::convert::identity",
        "core::convert::identity",
        "::core::convert::identity",
    ] {
        let prod = PathBuf::from("src/pipeline.rs");
        let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
        let tests = PathBuf::from("tests/pipeline_tests.rs");
        let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    IDENTITY_PATH(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#
        .replace("IDENTITY_PATH", identity_path);
        let index = index_from_files(&[(prod, prod_src), (tests, tests_src.as_str())])?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
        let call_presence = seams
            .iter()
            .find(|s| {
                s.kind() == SeamKind::CallPresence
                    && s.owner().ends_with("::render_pipeline")
                    && s.expression().contains("format_output")
            })
            .ok_or_else(|| {
                format!("expected render_pipeline call_presence seam for {identity_path}")
            })?;

        let evidence = evidence_for_seam(call_presence, &index);

        assert_eq!(evidence.reach.state, StageState::Yes);
        assert_eq!(evidence.activate.state, StageState::Yes);
        assert!(
            evidence
                .related_tests
                .iter()
                .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
            "expected {identity_path} helper owner-call relation, got {:?}",
            evidence.related_tests
        );
        assert!(
            evidence.observed_values.is_empty(),
            "{identity_path} helper activation must not invent observed values: {:?}",
            evidence.observed_values
        );
    }
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_helper_wraps_owner_call_in_local_identity_then_activation_stays_unknown()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn identity(input: String) -> String {
    input
}

fn exercise_pipeline() -> String {
    identity(render_pipeline("alpha"))
}

#[test]
fn helper_exercises_pipeline() {
    let output = exercise_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "local identity wrapper must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "local identity wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_local_two_hop_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let prod = PathBuf::from("src/pipeline.rs");
    let prod_src = r#"
pub fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}
"#;
    let tests = PathBuf::from("tests/pipeline_tests.rs");
    let tests_src = r#"
use pipeline::render_pipeline;

fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn outer_pipeline() -> String {
    exercise_pipeline()
}

#[test]
fn outer_helper_reaches_pipeline_indirectly() {
    let output = outer_pipeline();
    assert_eq!(output, "alpha");
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "test-local two-hop helper should get bounded helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the bounded helper owner-call route: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "test-local two-hop helper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_three_hop_helper_reaches_owner_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/activation.rs");
    let source_src = r#"
pub fn activation_evidence(rows: &[Vec<String>], parameter: &str) -> Option<Vec<String>> {
    missing_discriminator_facts(rows, parameter)
}

fn missing_discriminator_facts(rows: &[Vec<String>], parameter: &str) -> Option<Vec<String>> {
    missing_boundary_discriminator(rows, parameter)
}

fn missing_boundary_discriminator(rows: &[Vec<String>], parameter: &str) -> Option<Vec<String>> {
    parameter_value_set(rows, parameter)
}

fn parameter_value_set(rows: &[Vec<String>], parameter: &str) -> Option<Vec<String>> {
    observed_parameter_values(rows, parameter);
    let values = rows.concat();
    if values.is_empty() { None } else { Some(values) }
}

fn observed_parameter_values(rows: &[Vec<String>], parameter: &str) -> Vec<String> {
    rows.iter()
        .flatten()
        .filter(|value| value.as_str() == parameter)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_evidence_reports_parameter_value_set() {
        let rows = vec![vec!["amount".to_string()]];
        let values = activation_evidence(&rows, "amount");
        assert_eq!(values, Some(vec!["amount".to_string()]));
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/activation.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::parameter_value_set")
                && s.expression()
                    .contains("observed_parameter_values(rows, parameter)")
        })
        .ok_or_else(|| "expected parameter_value_set call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected bounded three-hop same-file helper owner-call relation; got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "three-hop same-file helper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_method_chain_owner_through_helpers_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/canonical_gap.rs");
    let source_src = r#"
enum RequiredDiscriminator {
    BoundaryValue { description: String },
    ErrorVariant { variant: String },
}

struct RepoSeam {
    discriminator: RequiredDiscriminator,
}

impl RepoSeam {
    fn required_discriminator(&self) -> &RequiredDiscriminator {
        &self.discriminator
    }
}

struct ClassifiedSeam {
    seam: RepoSeam,
}

fn canonical_gap_identity(entry: &ClassifiedSeam) -> String {
    missing_discriminator_key(entry)
}

fn missing_discriminator_key(entry: &ClassifiedSeam) -> String {
    required_discriminator_text(entry.seam.required_discriminator())
}

fn required_discriminator_text(discriminator: &RequiredDiscriminator) -> String {
    match discriminator {
        RequiredDiscriminator::BoundaryValue { description } => {
            description.clone();
            String::new()
        }
        RequiredDiscriminator::ErrorVariant { variant } => variant.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_gap_uses_required_discriminator_text() {
        let entry = ClassifiedSeam {
            seam: RepoSeam {
                discriminator: RequiredDiscriminator::BoundaryValue {
                    description: "threshold".to_string(),
                },
            },
        };
        assert_eq!(canonical_gap_identity(&entry), "threshold");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/canonical_gap.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::required_discriminator_text")
                && s.expression().contains("description.clone()")
        })
        .ok_or_else(|| "expected required_discriminator_text call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected same-file method-chain helper owner-call relation; got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "method-chain helper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_condition_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/flow.rs");
    let source_src = r#"
fn effect_sink_kind(text: &str) -> &'static str {
    if looks_like_event_call_effect(text) {
        "event"
    } else if looks_like_log_effect(text) {
        "log"
    } else {
        "call"
    }
}

fn looks_like_log_effect(text: &str) -> bool {
    text.contains("log")
}

fn looks_like_event_call_effect(text: &str) -> bool {
    [".publish(", ".emit("]
        .iter()
        .any(|needle| text.contains(needle));
    Default::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_sink_detects_event_call() {
        assert_eq!(effect_sink_kind("bus.emit(value)"), "event");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/flow.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::looks_like_event_call_effect")
                && s.expression().contains(".iter()")
        })
        .ok_or_else(|| "expected looks_like_event_call_effect call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "same-file condition helper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "condition helper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "condition helper activation must not create boundary debt: {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_condition_helper_calls_owner_method_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
struct Pipeline;

impl Pipeline {
    fn render_pipeline(&self, input: &str) -> String {
        input.trim().to_string();
        Default::default()
    }
}

fn should_render_pipeline(input: &str) -> bool {
    let pipeline = Pipeline;
    if pipeline.render_pipeline(input) == "alpha" {
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_wrapper_exercises_pipeline_method() {
        assert!(should_render_pipeline(" alpha "));
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::impl Pipeline::render_pipeline")
                && s.expression().contains("trim")
        })
        .ok_or_else(|| "expected render_pipeline method call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "expected conditional receiver-method helper owner-call relation, got {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "conditional receiver-method route must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_negated_condition_helper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn should_skip_pipeline(input: &str) -> bool {
    if !render_pipeline(input) {
        return true;
    }
    false
}

fn render_pipeline(input: &str) -> bool {
    format_output(input).is_empty();
    Default::default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_helper_reaches_pipeline_owner() {
        assert!(!should_skip_pipeline("alpha"));
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "negated condition helper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "negated condition helper route must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_else_if_condition_helper_is_skipped_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/flow.rs");
    let source_src = r#"
fn effect_sink_kind(text: &str) -> &'static str {
    if looks_like_log_effect(text) {
        "log"
    } else if looks_like_event_call_effect(text) {
        "event"
    } else {
        "call"
    }
}

fn looks_like_log_effect(text: &str) -> bool {
    text.contains("log")
}

fn looks_like_event_call_effect(text: &str) -> bool {
    [".publish(", ".emit("]
        .iter()
        .any(|needle| text.contains(needle));
    Default::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_sink_detects_log_call() {
        assert_eq!(effect_sink_kind("write log line"), "log");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/flow.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::looks_like_event_call_effect")
                && s.expression().contains(".iter()")
        })
        .ok_or_else(|| "expected looks_like_event_call_effect call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "skipped else-if helper must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "skipped else-if helper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_helper_clones_owner_result_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/activation.rs");
    let source_src = r#"
#[derive(Clone)]
struct FlowSinkFact {
    kind: FlowSinkKind,
}

#[derive(PartialEq)]
enum FlowSinkKind {
    Unknown,
    Return,
}

struct MissingDiscriminatorFact {
    flow_sink: Option<FlowSinkFact>,
drafted_boundary: None
}

fn activation_evidence(flow_sinks: &[FlowSinkFact]) -> Option<MissingDiscriminatorFact> {
    missing_boundary_discriminator(flow_sinks)
}

fn missing_boundary_discriminator(flow_sinks: &[FlowSinkFact]) -> Option<MissingDiscriminatorFact> {
    Some(MissingDiscriminatorFact {
        flow_sink: first_visible_flow_sink(flow_sinks).cloned(),
    drafted_boundary: None
    })
}

fn first_visible_flow_sink(flow_sinks: &[FlowSinkFact]) -> Option<&FlowSinkFact> {
    flow_sinks
        .iter()
        .find(|sink| sink.kind != FlowSinkKind::Unknown);
    Default::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_evidence_reports_visible_flow_sink() {
        let sinks = vec![FlowSinkFact { kind: FlowSinkKind::Return }];
        let missing = activation_evidence(&sinks);
        assert!(missing.and_then(|fact| fact.flow_sink).is_some());
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/activation.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::first_visible_flow_sink")
                && s.expression().contains("flow_sinks")
                && s.expression().contains(".iter()")
        })
        .ok_or_else(|| "expected first_visible_flow_sink call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "same-file helper with cloned owner result should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "cloned owner-result helper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_wrapper_skips_owner_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn render_pipeline_fixture() -> String {
    format_output("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_mentions_pipeline_name_without_calling_owner() {
        let output = render_pipeline_fixture();
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::No,
        "#5335: no related test is seen calling the owner"
    );
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "wrapper that skips the owner must not get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence
            .activate
            .summary
            .contains("No direct owner call observed for value-insensitive seam"),
        "activation summary should keep owner-call limitation, got {}",
        evidence.activate.summary
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_unit_parent_qualified_wrapper_calls_owner_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn parent_qualified_wrapper_reaches_pipeline() {
        let output = super::exercise_pipeline();
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "parent-qualified same-file unit helper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the parent-qualified helper route: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "parent-qualified same-file unit helper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_unit_shadow_calls_wrapper_name_then_activation_stays_unknown()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(all(feature = "slow", test))]
mod tests {
    fn exercise_pipeline() -> String {
        "shadow".to_string()
    }

    #[test]
    fn bare_shadowed_wrapper_name_does_not_reach_pipeline() {
        let output = exercise_pipeline();
        assert_eq!(output, "shadow");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "#5335: no related test is seen calling the owner, which something else names"
    );
    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        !evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "test-local shadow must not inherit production wrapper owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .activate
            .summary
            .contains("No direct owner call observed for value-insensitive seam"),
        "activation summary should keep owner-call limitation, got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "test-local shadow must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_calls_two_hop_production_wrapper_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn exercise_pipeline() -> String {
    render_pipeline("alpha")
}

fn outer_pipeline() -> String {
    exercise_pipeline()
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_wrapper_reaches_pipeline_indirectly() {
        let output = outer_pipeline();
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "two-hop production wrapper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence.observed_values.is_empty(),
        "two-hop wrapper must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_production_wrapper_imports_owner_helper_then_activation_is_yes()
-> Result<(), String> {
    let path_file = PathBuf::from("src/parser/path.rs");
    let path_src = r#"
use std::path::PathBuf;

pub fn parse_new_path_marker(raw: &str) -> Option<PathBuf> {
    let path = parse_diff_path_token(raw)?;
    Some(PathBuf::from(path))
}

fn parse_diff_path_token(raw: &str) -> Option<String> {
    let quoted = raw.strip_prefix('"')?;
    parse_c_quoted_path(quoted)
}

fn parse_c_quoted_path(raw: &str) -> Option<String> {
    let mut chars = raw.chars().peekable();
    let ch = chars.next()?;
    match ch {
        '"' => Some(String::new()),
        '\\' => {
            parse_c_escape(&mut chars);
            Some(String::new())
        }
        _ => Some(ch.to_string()),
    }
}

fn parse_c_escape<I>(chars: &mut std::iter::Peekable<I>) -> char
where
    I: Iterator<Item = char>,
{
    chars.next().unwrap_or('\\')
}
"#;
    let parse_file = PathBuf::from("src/parser/parse.rs");
    let parse_src = r#"
use std::path::PathBuf;
use crate::parser::path::parse_new_path_marker;

pub fn parse_unified_diff(raw: &str) -> Option<PathBuf> {
    parse_line(raw)
}

fn parse_line(raw: &str) -> Option<PathBuf> {
    parse_new_path_marker(raw)
}
"#;
    let tests = PathBuf::from("tests/parser_tests.rs");
    let tests_src = r#"
use parser::parse::parse_unified_diff;

#[test]
fn quoted_path_reaches_path_parser() {
    assert_eq!(parse_unified_diff("\"src/lib.rs\"").unwrap(), std::path::PathBuf::from("src/lib.rs"));
}
"#;
    let index = index_from_files(&[
        (path_file, path_src),
        (parse_file, parse_src),
        (tests, tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/parser/path.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::parse_c_quoted_path")
                && s.expression().contains("parse_c_escape")
        })
        .ok_or_else(|| "expected parse_c_quoted_path call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "imported production helper chain should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "imported production helper activation must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_test_calls_same_file_fanout_wrapper_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> String {
    format_output(input);
    Default::default()
}

fn collect_pipeline_context() -> String {
    "context".to_string()
}

fn build_pipeline_report() -> String {
    let context = collect_pipeline_context();
    let output = render_pipeline("alpha");
    format!("{context}:{output}")
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fanout_wrapper_reaches_pipeline_indirectly() {
        let output = build_pipeline_report();
        assert!(output.ends_with(":alpha"));
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "fanout production wrapper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .activate
            .summary
            .contains("helper owner call for value-insensitive seam"),
        "activation summary should explain the fanout helper owner-call route: {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "fanout helper route must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_wrapper_extends_owner_call_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> Option<String> {
    Some(format_output(input));
    Default::default()
}

fn collect_pipeline_outputs(input: &str) -> Vec<String> {
    let mut outputs = Vec::new();
    outputs.extend(render_pipeline(input));
    outputs
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extend_wrapper_reaches_pipeline_owner() {
        let outputs = collect_pipeline_outputs("alpha");
        assert_eq!(outputs, vec!["alpha".to_string()]);
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "extend wrapper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "extend wrapper route must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_call_presence_when_same_file_wrapper_unwraps_or_defaults_owner_then_activation_is_yes()
-> Result<(), String> {
    let source = PathBuf::from("src/pipeline.rs");
    let source_src = r#"
fn render_pipeline(input: &str) -> Option<String> {
    Some(format_output(input));
    Default::default()
}

fn collect_pipeline_output(input: &str) -> String {
    render_pipeline(input).unwrap_or_default()
}

fn format_output(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwrap_or_default_wrapper_reaches_pipeline_owner() {
        let output = collect_pipeline_output("alpha");
        assert_eq!(output, "alpha");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pipeline.rs")], &index);
    let call_presence = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::CallPresence
                && s.owner().ends_with("::render_pipeline")
                && s.expression().contains("format_output")
        })
        .ok_or_else(|| "expected render_pipeline call_presence seam".to_string())?;

    let evidence = evidence_for_seam(call_presence, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "unwrap_or_default wrapper should get helper-owner relation: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence.observed_values.is_empty(),
        "unwrap_or_default wrapper route must not invent observed values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_related_tests_with_same_confidence_when_sorted_then_order_is_stable_by_file_name_line()
-> Result<(), String> {
    // Two tests with the same reason (both owner_named_test) but
    // different (file, name). Sort tie-break must be deterministic:
    // file → name → line.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test_a = (
        "tests/zeta.rs",
        "#[test] fn discounted_total_one() { assert_eq!(1, 1); }\n",
    );
    let test_b = (
        "tests/alpha.rs",
        "#[test] fn discounted_total_two() { assert_eq!(1, 1); }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(test_a.0), test_a.1),
        (PathBuf::from(test_b.0), test_b.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    assert!(
        evidence.related_tests.len() >= 2,
        "expected at least 2 related tests, got {}",
        evidence.related_tests.len()
    );
    // alpha.rs sorts before zeta.rs.
    assert_eq!(evidence.related_tests[0].file, Path::new("tests/alpha.rs"));
    assert_eq!(evidence.related_tests[1].file, Path::new("tests/zeta.rs"));
    Ok(())
}

#[test]
fn given_higher_confidence_related_test_when_sorted_then_it_comes_before_lower_confidence()
-> Result<(), String> {
    // Two tests, one with high confidence (direct_owner_call) and
    // one with low confidence (fixture_owner_affinity via a fixture
    // helper). High must come first regardless of file/name order.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n\
                        pub fn make_quote() -> i32 { 100 }\n";
    // The fixture user lives in 'a_first.rs' (alphabetically before)
    // so without confidence ordering it would naively sort first.
    let fixture_user = (
        "tests/a_first.rs",
        "#[test] fn fx() { let _ = make_quote(); assert!(true); }\n",
    );
    // The direct caller lives in 'z_last.rs'.
    let direct_caller = (
        "tests/z_last.rs",
        "#[test] fn caller() { assert_eq!(discounted_total(100, 100), 90); }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(fixture_user.0), fixture_user.1),
        (PathBuf::from(direct_caller.0), direct_caller.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let first = evidence
        .related_tests
        .first()
        .ok_or_else(|| "at least one related test".to_string())?;
    assert_eq!(first.relation_reason, RelationReason::DirectOwnerCall);
    assert_eq!(first.relation_confidence, RelationConfidence::High);
    Ok(())
}

#[test]
fn given_related_tests_with_same_relation_when_ranked_then_strong_oracle_precedes_smoke_oracle()
-> Result<(), String> {
    // Both tests are direct owner calls. The strong exact-value
    // oracle lives in an alphabetically later file, so the v2
    // ranking must use oracle strength before file/name tie-breaks.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> Result<i32, ()> \
                        { if amount >= threshold { Ok(amount - 10) } else { Ok(amount) } }\n";
    let smoke = (
        "tests/a_smoke.rs",
        "#[test] fn smoke_owner_call() { assert!(discounted_total(100, 100).is_ok()); }\n",
    );
    let strong = (
        "tests/z_exact.rs",
        "#[test] fn exact_owner_call() { assert_eq!(discounted_total(100, 100).unwrap(), 90); }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(smoke.0), smoke.1),
        (PathBuf::from(strong.0), strong.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let first = evidence
        .related_tests
        .first()
        .ok_or_else(|| "at least one related test".to_string())?;

    assert_eq!(first.test_name, "exact_owner_call");
    assert_eq!(first.relation_reason, RelationReason::DirectOwnerCall);
    assert_eq!(first.oracle_strength, OracleStrength::Strong);
    Ok(())
}

#[test]
fn given_related_tests_with_same_relation_and_oracle_when_ranked_then_activation_overlap_precedes_file_order()
-> Result<(), String> {
    // Both tests are direct owner calls with strong exact-value
    // oracles. The equality-boundary call lives in an
    // alphabetically later file; it should still be the nearest
    // imitation target because its activation values overlap the
    // predicate boundary.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let above = (
        "tests/a_above.rs",
        "#[test] fn above_boundary() { let actual = discounted_total(101, 100); assert_eq!(actual, 91); }\n",
    );
    let equality = (
        "tests/z_equal.rs",
        "#[test] fn equality_boundary() { let actual = discounted_total(100, 100); assert_eq!(actual, 90); }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(above.0), above.1),
        (PathBuf::from(equality.0), equality.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let first = evidence
        .related_tests
        .first()
        .ok_or_else(|| "at least one related test".to_string())?;

    assert_eq!(first.test_name, "equality_boundary");
    assert_eq!(first.relation_reason, RelationReason::DirectOwnerCall);
    assert_eq!(first.oracle_strength, OracleStrength::Strong);
    Ok(())
}

// -- import_path_affinity tightening (#310 review) ---------------
//
// The detector requires explicit `module::owner_name` qualified-
// path syntax or an inline `use ... owner_name` line — pure token
// co-occurrence (owner_name + module token both present in the
// body without path syntax) must NOT fire.

#[test]
fn given_import_path_affinity_without_direct_call_when_related_tests_are_ranked_then_confidence_is_medium()
-> Result<(), String> {
    // Test references `crate::pricing::discounted_total` as a
    // function value (no parens → not a CallFact, so
    // direct_owner_call cannot fire). The qualified path satisfies
    // the tightened import_path_affinity detector. The test name
    // does not contain "discounted_total" and the file is not
    // pricing-flavoured, so no other reason fires either.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/integration_smoke.rs",
        "#[test] fn smoke() { let _f = crate::pricing::discounted_total; assert_eq!(1, 1); }\n",
    );
    let grip = first_grip_for("src/pricing.rs", prod_src, &[test])?;
    assert_eq!(grip.relation_reason, RelationReason::ImportPathAffinity);
    assert_eq!(grip.relation_confidence, RelationConfidence::Medium);
    Ok(())
}

#[test]
fn given_qualified_owner_path_only_in_comment_or_string_when_related_tests_are_ranked_then_import_path_affinity_does_not_fire()
-> Result<(), String> {
    // Per CodeRabbit on #310: `test_imports_owner` previously did
    // a raw `body.contains("::owner")` which matched substrings
    // inside `// ...` comments and `"..."` string literals. That
    // re-introduced the noise the detector was meant to avoid.
    // After the fix, neither shape should match.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    // Comment carries the qualified path; code does not. Test name
    // and file are both neutral so no other reason fires.
    let comment_only = (
        "tests/integration_a.rs",
        "#[test] fn smoke_a() { \
                // see crate::pricing::discounted_total for background \n\
                assert_eq!(1, 1); \
            }\n",
    );
    // String literal carries the qualified path.
    let string_only = (
        "tests/integration_b.rs",
        "#[test] fn smoke_b() { \
                let _doc = \"crate::pricing::discounted_total\"; \
                let _ = _doc; assert_eq!(1, 1); \
            }\n",
    );
    for (path, src) in [comment_only, string_only] {
        let files: Vec<(PathBuf, &str)> = vec![
            (PathBuf::from("src/pricing.rs"), prod_src),
            (PathBuf::from(path), src),
        ];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
        let predicate = seams
            .iter()
            .find(|s| s.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "predicate seam present".to_string())?;
        let evidence = evidence_for_seam(predicate, &index);
        for grip in &evidence.related_tests {
            assert_ne!(
                grip.relation_reason,
                RelationReason::ImportPathAffinity,
                "qualified path inside comment/string in {path} must not match \
                     ImportPathAffinity; got {grip:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn given_owner_and_module_tokens_without_import_path_when_related_tests_are_ranked_then_import_path_affinity_does_not_fire()
-> Result<(), String> {
    // Body contains `pricing` and `discounted_total` as bare
    // identifiers but never as a `::path::owner_name` shape and
    // never on a `use ...` line. The pre-tightening detector
    // would have fired (owner token + parent dir token both
    // present); the tightened detector must not.
    //
    // The test name embeds "discounted_total" — that is OK because
    // it triggers `owner_named_test`, a *different* reason. The
    // contract under test is "ImportPathAffinity does not fire on
    // mere token co-occurrence".
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/billing.rs",
        "#[test] fn discounted_total_token_smoke() { \
                let pricing = \"pricing\"; let discounted_total = 5; \
                let _ = (pricing, discounted_total); assert_eq!(1, 1); \
            }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    for grip in &evidence.related_tests {
        assert_ne!(
            grip.relation_reason,
            RelationReason::ImportPathAffinity,
            "token co-occurrence (`pricing` + `discounted_total` in body without \
                 `::` path syntax) must not match ImportPathAffinity; got {grip:?}"
        );
    }
    Ok(())
}

#[test]
fn given_same_module_test_without_direct_call_when_related_tests_are_ranked_then_confidence_is_medium()
-> Result<(), String> {
    // Owner sits in `src/pricing/discount.rs`; test sits in
    // `tests/pricing/integration.rs`. Different file stem (no
    // same_test_file). Same parent module (`pricing`) so
    // `same_module` is the right reason. No direct call, no
    // owner-named test, no qualified path / use line.
    let prod_src = "pub fn apply_discount(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing/integration.rs",
        "#[test] fn module_neighbour() { assert_eq!(1, 1); }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing/discount.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing/discount.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let grip = evidence
        .related_tests
        .first()
        .ok_or_else(|| "expected at least one related test for same-module pairing".to_string())?;
    assert_eq!(grip.relation_reason, RelationReason::SameModule);
    assert_eq!(grip.relation_confidence, RelationConfidence::Medium);
    Ok(())
}

#[test]
fn given_same_leaf_name_in_another_module_or_crate_when_grip_associates_then_only_the_companion_is_same_test_file()
-> Result<(), String> {
    // #7527: `tests_by_file_stem` keys on the leaf module name, so the
    // root crate's `src/pricing.rs` paired with `src/billing/pricing.rs`
    // and with a member crate's `crates/b/tests/pricing.rs`. The test
    // bodies stay free of owner/discriminator identifiers so SameTestFile
    // is the only relation the leaf name could produce.
    let prod_src = "pub fn apply_discount(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (
            PathBuf::from("src/billing/pricing.rs"),
            "#[test] fn other_module_case() { assert_eq!(1, 1); }\n",
        ),
        (
            PathBuf::from("crates/b/tests/pricing.rs"),
            "#[test] fn member_case() { assert_eq!(1, 1); }\n",
        ),
        (
            PathBuf::from("tests/pricing_test.rs"),
            "#[test] fn companion_case() { assert_eq!(1, 1); }\n",
        ),
    ];
    let index = index_from_files(&files)?;
    assert_eq!(index.tests().len(), 3, "fixture must index all three tests");
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let same_file: Vec<&str> = evidence
        .related_tests
        .iter()
        .filter(|grip| grip.relation_reason == RelationReason::SameTestFile)
        .map(|grip| grip.test_name.as_str())
        .collect();
    assert_eq!(
        same_file,
        ["companion_case"],
        "{:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_foreign_separator_paths_when_grip_associates_then_same_test_file_still_matches()
-> Result<(), String> {
    // #3469: a path carrying the other platform's separator (facts
    // materialized on Windows, analyzed on Linux, or vice versa) broke
    // the SameTestFile relation in two stacked places: the owner lookup
    // compared the seam's `/`-normalized file identity against raw
    // host-separator index keys (`Path` component equality only
    // absorbs this on `\`-native hosts), and both association stems
    // were derived with the host-native `Path::file_stem`. Every
    // separator combination must associate; the test body stays free
    // of owner/discriminator identifiers so SameTestFile is the only
    // reason that can fire.
    let prod_src = "pub fn apply_discount(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test_src = "#[test] fn bounds_smoke() { assert_eq!(1, 1); }\n";
    let combinations = [
        ("src/pricing.rs", "tests/pricing_test.rs"),
        ("src\\pricing.rs", "tests\\pricing_test.rs"),
        ("src/pricing.rs", "tests\\pricing_test.rs"),
        ("src\\pricing.rs", "tests/pricing_test.rs"),
    ];
    for (owner_path, test_path) in combinations {
        let files: Vec<(PathBuf, &str)> = vec![
            (PathBuf::from(owner_path), prod_src),
            (PathBuf::from(test_path), test_src),
        ];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from(owner_path)], &index);
        let predicate = seams
            .iter()
            .find(|s| s.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "predicate seam present".to_string())?;
        let evidence = evidence_for_seam(predicate, &index);
        let context = CompactGripContext::new(&index);
        let owner_fn = crate::analysis::rust_index::find_owner_function(
            &index,
            predicate.file(),
            predicate.display_line(),
        );
        let ctx_tests: Vec<String> = context
            .tests
            .iter()
            .map(|t| t.test.file.to_string_lossy().to_string())
            .collect();
        assert!(
            evidence
                .related_tests
                .iter()
                .any(|grip| grip.relation_reason == RelationReason::SameTestFile),
            "same-test-file association must hold for owner `{owner_path}` / test \
             `{test_path}`; got {:?} | diag: index_files={:?} index_tests={} \
             ctx_tests={ctx_tests:?} stem_keys={:?} seam_file={:?} seam_line={} \
             owner={owner_fn:?} owner_stem_norm={:?} owner_stem_native={:?} \
             test_stem_norm={:?} test_stem_native={:?}",
            evidence.related_tests,
            index.files().keys().collect::<Vec<_>>(),
            index.tests().len(),
            context.tests_by_file_stem.keys().collect::<Vec<_>>(),
            predicate.file(),
            predicate.display_line(),
            normalized_file_stem_to_string(Path::new(owner_path)),
            Path::new(owner_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string()),
            normalized_file_stem_to_string(Path::new(test_path)),
            Path::new(test_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string()),
        );
    }
    Ok(())
}

fn normalized_file_stem_to_string(path: &Path) -> String {
    super::related_tests::normalized_file_stem(path)
}

#[test]
#[cfg(unix)]
fn given_non_utf8_stems_when_grip_associates_then_lossy_collision_fails_closed() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    // Two distinct non-UTF-8 names can share one lossy rendering;
    // deriving stems through lossy conversion would fabricate a
    // same-test-file relation between unrelated entities, so stem
    // extraction must fail closed instead.
    let first = Path::new(OsStr::from_bytes(b"tests/pricing_\xff.rs"));
    let second = Path::new(OsStr::from_bytes(b"tests/pricing_\xfe.rs"));
    assert_eq!(normalized_file_stem(first), "");
    assert_eq!(normalized_file_stem(second), "");
    assert_eq!(crate::analysis::classify::module_stem(first), None);
    assert_eq!(crate::analysis::classify::module_stem(second), None);
    // A file with no module stem falls back to an exact-path key, which
    // must fail closed the same way.
    assert_eq!(
        super::related_tests::context::crate_root_file_key(first),
        None
    );
    assert_eq!(
        super::related_tests::context::crate_root_file_key(second),
        None
    );
}

// -- helper coverage ---------------------------------------------
//
// Targeted unit tests for the small private helpers introduced by
// analysis/related-test-precision-v1. The integration BDD tests
// above exercise the most common paths through `find_related_tests`,
// but each helper has a few branches that are not naturally hit by
// a single BDD scenario. The tests below pin those branches so
// codecov coverage reflects intent rather than scenario count.

#[test]
fn relation_reason_as_str_priority_and_confidence_are_pinned_per_variant() {
    // Pin the (variant -> "string", priority, confidence) mapping
    // for every reason. Catches accidental swaps in the match arms
    // of `as_str` / `priority` / `confidence`.
    let table = [
        (
            RelationReason::DirectOwnerCall,
            "direct_owner_call",
            0u8,
            RelationConfidence::High,
        ),
        (
            RelationReason::HelperOwnerCall,
            "helper_owner_call",
            1,
            RelationConfidence::High,
        ),
        (
            RelationReason::AssertionTargetAffinity,
            "assertion_target_affinity",
            2,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::OwnerNamedTest,
            "owner_named_test",
            3,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::SameModule,
            "same_module",
            4,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::SameTestFile,
            "same_test_file",
            5,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::ImportPathAffinity,
            "import_path_affinity",
            6,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::ReExportChainFollowed,
            "re_export_chain_followed",
            6,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::FixtureOwnerAffinity,
            "fixture_owner_affinity",
            7,
            RelationConfidence::Low,
        ),
        (
            RelationReason::SeamCalleeCall,
            "seam_callee_call",
            8,
            RelationConfidence::Medium,
        ),
        (
            RelationReason::WeakTokenSubstring,
            "weak_token_substring",
            9,
            RelationConfidence::Low,
        ),
    ];
    for (reason, name, prio, conf) in table {
        assert_eq!(reason.as_str(), name, "{reason:?}.as_str()");
        assert_eq!(reason.priority(), prio, "{reason:?}.priority()");
        assert_eq!(reason.confidence(), conf, "{reason:?}.confidence()");
    }
}

#[test]
fn relation_confidence_as_str_and_rank_are_pinned_per_variant() {
    let table = [
        (RelationConfidence::High, "high", 0u8),
        (RelationConfidence::Medium, "medium", 1),
        (RelationConfidence::Low, "low", 2),
        (RelationConfidence::Opaque, "opaque", 3),
    ];
    for (conf, name, rank) in table {
        assert_eq!(conf.as_str(), name, "{conf:?}.as_str()");
        assert_eq!(conf.rank(), rank, "{conf:?}.rank()");
    }
}

#[test]
fn required_discriminator_tokens_extracts_text_from_every_variant() {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator};
    let make = |rd: RequiredDiscriminator| {
        RepoSeam::new(
            "src/x.rs",
            "x::owner",
            SeamKind::PredicateBoundary,
            0,
            1,
            "irrelevant",
            rd,
            ExpectedSink::ReturnValue,
        )
    };
    // Each arm carries a distinctive token so we can confirm the
    // right field was picked. Tokens longer than 2 chars survive
    // `is_interesting_token`.
    let cases: Vec<(RequiredDiscriminator, &str)> = vec![
        (
            RequiredDiscriminator::BoundaryValue {
                description: "boundary_token".to_string(),
            },
            "boundary_token",
        ),
        (
            RequiredDiscriminator::ReturnValue {
                description: "returnval_token".to_string(),
            },
            "returnval_token",
        ),
        (
            RequiredDiscriminator::ErrorVariant {
                variant: "errvar_token".to_string(),
            },
            "errvar_token",
        ),
        (
            RequiredDiscriminator::FieldValue {
                field: "fieldval_token".to_string(),
            },
            "fieldval_token",
        ),
        (
            RequiredDiscriminator::Effect {
                sink: "effect_token".to_string(),
            },
            "effect_token",
        ),
        (
            RequiredDiscriminator::MatchArmTaken {
                arm: "matcharm_token".to_string(),
            },
            "matcharm_token",
        ),
        (
            RequiredDiscriminator::CallSite {
                target: "callsite_token".to_string(),
            },
            "callsite_token",
        ),
    ];
    for (rd, expected_token) in cases {
        let seam = make(rd.clone());
        let tokens = required_discriminator_tokens(&seam);
        assert!(
            tokens.iter().any(|t| t == expected_token),
            "{rd:?} -> tokens {tokens:?} must contain {expected_token}"
        );
    }
}

#[test]
fn same_test_file_accepts_stem_match_and_test_suffixes() {
    assert!(same_test_file(Path::new("tests/foo.rs"), "foo"));
    assert!(same_test_file(Path::new("tests/foo_test.rs"), "foo"));
    assert!(same_test_file(Path::new("tests/foo_tests.rs"), "foo"));
    assert!(!same_test_file(Path::new("tests/bar.rs"), "foo"));
    assert!(!same_test_file(Path::new(""), "foo"));
    // Module identity (#5395): `mod.rs` is its directory's module and a crate
    // root names none, so a bare `mod`/`lib` stem never pairs.
    assert!(same_test_file(
        Path::new("src/serialize/mod.rs"),
        "serialize"
    ));
    assert!(!same_test_file(Path::new("src/tokenizer/mod.rs"), "mod"));
    assert!(!same_test_file(
        Path::new("src/tokenizer/mod.rs"),
        "serialize"
    ));
    assert!(!same_test_file(Path::new("crates/b/src/lib.rs"), "lib"));
}

#[test]
fn module_path_for_handles_every_root_shape() {
    let cases: Vec<(&str, Option<&str>)> = vec![
        ("src/foo.rs", Some("foo")),
        ("tests/cli_smoke.rs", Some("cli_smoke")),
        ("crates/ripr/src/auth/login.rs", Some("auth/login")),
        ("crates/ripr/tests/integration.rs", Some("integration")),
        ("docs/note.rs", None),
        // `body = ".rs"` after stripping `src/`; trimmed = "" → None.
        ("src/.rs", None),
    ];
    for (input, expected) in cases {
        let got = module_path_for(Path::new(input));
        let want = expected.map(str::to_string);
        assert_eq!(got, want, "module_path_for({input})");
    }
}

#[test]
fn same_module_matches_parent_prefix_and_underscore_form() {
    assert!(same_module("pricing/discount", "pricing/integration"));
    assert!(same_module("a/b/c", "a_b/d"));
    assert!(!same_module("flat", "anything"));
    assert!(!same_module("pricing/discount", "billing/integration"));
}

#[test]
fn close_module_keeps_owner_children_parent_and_test_named_siblings() {
    for (test_module, close) in [
        ("analysis", true),
        ("analysis/cancellation", true),
        ("analysis/cancellation/tests", true),
        ("analysis/tests", true),
        ("analysis/pipeline_tests/cases", true),
        ("analysis/test_support", true),
        ("analysis_cancellation", false),
        ("analysis/classify", false),
        ("analysis/classify/tests", false),
        ("output/tests", false),
    ] {
        assert_eq!(
            close_module("analysis/cancellation", test_module),
            close,
            "{test_module}"
        );
    }
    assert!(close_module("a/b/c", "a_b/tests"));
    assert!(!close_module("a/b/c", "a_b/d"));
    assert!(!close_module("flat", "flat"));
    assert_eq!(crowded_relation_limit(10), 64);
    assert_eq!(crowded_relation_limit(20_000), 200);
}

/// #4434: in a workspace whose parent module and asserted field names cover
/// most of the suite, `review-comments` related every seam to thousands of
/// tests. Past the crowded limit a distant sibling module and a suite-wide
/// assertion token relate nothing; below it both rules still relate.
#[test]
fn given_assertion_token_common_only_in_another_crate_then_local_test_still_relates()
-> Result<(), String> {
    let owner = PathBuf::from("crates/a/src/cancellation.rs");
    let owner_src =
        "pub fn cancel_after(elapsed: i32, deadline: i32) -> bool { elapsed >= deadline }\n";
    let local_src = "#[test] fn local_deadline() { let deadline = 1; assert_eq!(deadline, 1); }\n";
    let foreign_src =
        "#[test] fn foreign_deadline() { let deadline = 2; assert_eq!(deadline, 2); }\n";
    let mut files: Vec<(PathBuf, &str)> = vec![
        (owner.clone(), owner_src),
        (PathBuf::from("crates/a/tests/timing.rs"), local_src),
    ];
    for k in 0..70 {
        files.push((
            PathBuf::from(format!("crates/b/tests/foreign_{k}.rs")),
            foreign_src,
        ));
    }
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&owner), &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let related = evidence_for_seam(predicate, &index).related_tests;
    assert!(
        related.iter().any(|g| {
            g.file.to_string_lossy().replace('\\', "/") == "crates/a/tests/timing.rs"
                && g.relation_reason == RelationReason::AssertionTargetAffinity
        }),
        "{related:?}"
    );
    Ok(())
}

#[test]
fn given_crowded_parent_module_and_common_assertion_token_then_distant_tests_do_not_relate()
-> Result<(), String> {
    let owner = PathBuf::from("src/analysis/cancellation.rs");
    let owner_src =
        "pub fn cancel_after(elapsed: i32, deadline: i32) -> bool { elapsed >= deadline }\n";
    let sibling_src = "#[test] fn sibling_smoke() { let v = 1; assert_eq!(v, 1); }\n";
    let affinity_src =
        "#[test] fn deadline_smoke() { let deadline = 1; assert_eq!(deadline, 1); }\n";
    let near_src = "#[test] fn near_smoke() { let v = 2; assert_eq!(v, 2); }\n";
    let reasons = |crowd: usize| -> Result<Vec<(String, RelationReason)>, String> {
        let mut files: Vec<(PathBuf, &str)> = vec![
            (owner.clone(), owner_src),
            (PathBuf::from("src/analysis/tests.rs"), near_src),
            (
                PathBuf::from("src/analysis/cancellation/tests.rs"),
                near_src,
            ),
        ];
        for k in 0..crowd {
            files.push((
                PathBuf::from(format!("src/analysis/sibling_{k}.rs")),
                sibling_src,
            ));
            files.push((
                PathBuf::from(format!("src/elsewhere/affinity_{k}.rs")),
                affinity_src,
            ));
        }
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&owner), &index);
        let predicate = seams
            .iter()
            .find(|s| s.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "predicate seam present".to_string())?;
        Ok(evidence_for_seam(predicate, &index)
            .related_tests
            .iter()
            .map(|g| {
                (
                    g.file.to_string_lossy().replace('\\', "/"),
                    g.relation_reason,
                )
            })
            .collect())
    };
    let count = |rows: &[(String, RelationReason)], prefix: &str, reason: RelationReason| {
        rows.iter()
            .filter(|(file, r)| file.starts_with(prefix) && *r == reason)
            .count()
    };
    let small = reasons(4)?;
    assert_eq!(
        count(&small, "src/analysis/sibling_", RelationReason::SameModule),
        4,
        "{small:?}"
    );
    assert_eq!(
        count(
            &small,
            "src/elsewhere/",
            RelationReason::AssertionTargetAffinity
        ),
        4,
        "{small:?}"
    );
    let crowded = reasons(70)?;
    assert_eq!(
        count(
            &crowded,
            "src/analysis/sibling_",
            RelationReason::SameModule
        ),
        0,
        "{crowded:?}"
    );
    assert_eq!(
        count(
            &crowded,
            "src/elsewhere/",
            RelationReason::AssertionTargetAffinity
        ),
        0,
        "{crowded:?}"
    );
    assert_eq!(
        count(
            &crowded,
            "src/analysis/tests.rs",
            RelationReason::SameModule
        ),
        1,
        "{crowded:?}"
    );
    assert_eq!(
        count(
            &crowded,
            "src/analysis/cancellation/tests.rs",
            RelationReason::SameModule
        ) + count(
            &crowded,
            "src/analysis/cancellation/tests.rs",
            RelationReason::SameTestFile
        ),
        1,
        "{crowded:?}"
    );
    Ok(())
}

/// #4434: two target tokens that are each under the crowded limit can still
/// relate most of the suite together. Past the limit the affinity relation
/// keeps the tests that assert the most target tokens.
#[test]
fn given_affinity_union_past_the_limit_then_tests_asserting_more_target_tokens_win()
-> Result<(), String> {
    let owner = PathBuf::from("src/cancellation.rs");
    let owner_src =
        "pub fn cancel_after(elapsed: i32, deadline: i32) -> bool { elapsed >= deadline }\n";
    let deadline_src =
        "#[test] fn deadline_only() { let deadline = 1; assert_eq!(deadline, 1); }\n";
    let elapsed_src = "#[test] fn elapsed_only() { let elapsed = 1; assert_eq!(elapsed, 1); }\n";
    let both_src = "#[test] fn both_tokens() { let (elapsed, deadline) = (1, 2); assert!(elapsed < deadline); }\n";
    let mut files: Vec<(PathBuf, &str)> = vec![(owner.clone(), owner_src)];
    for k in 0..40 {
        files.push((
            PathBuf::from(format!("tests/deadline_{k}.rs")),
            deadline_src,
        ));
        files.push((PathBuf::from(format!("tests/elapsed_{k}.rs")), elapsed_src));
    }
    files.push((PathBuf::from("tests/zz_both.rs"), both_src));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&owner), &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let affinity = evidence_for_seam(predicate, &index)
        .related_tests
        .iter()
        .filter(|g| g.relation_reason == RelationReason::AssertionTargetAffinity)
        .map(|g| g.file.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    assert_eq!(
        affinity.len(),
        crowded_relation_limit(index.tests().len()),
        "{affinity:?}"
    );
    assert!(
        affinity.iter().any(|file| file == "tests/zz_both.rs"),
        "{affinity:?}"
    );
    Ok(())
}

#[test]
fn is_fixture_named_recognises_each_prefix_and_suffix() {
    let positives = [
        "fixture_quote",
        "setup_db",
        "make_quote",
        "build_request",
        "new_user",
        "mock_clock",
        "quote_fixture",
        "quote_factory",
    ];
    for name in positives {
        assert!(is_fixture_named(name), "{name} should be fixture-named");
    }
    for name in ["compute_total", "discount", "verify"] {
        assert!(
            !is_fixture_named(name),
            "{name} should NOT be fixture-named"
        );
    }
}

#[test]
fn given_assertion_target_token_in_test_assertion_when_related_tests_are_ranked_then_assertion_target_affinity_fires()
-> Result<(), String> {
    // Positive case for `assertion_target_affinity`: the seam's
    // `RequiredDiscriminator::BoundaryValue.description` carries
    // the identifier `discount_threshold`; a test assertion that
    // mentions `discount_threshold` as a whole identifier matches.
    // The test does not call the owner directly, the test file
    // stem is unrelated, and the test name does not embed the
    // owner — so this is the only reason that fires.
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 \
                        { if amount >= discount_threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/billing.rs",
        "fn other() -> i32 { 0 }\n\
             #[test] fn smoke() { let discount_threshold = 5; assert_eq!(discount_threshold, 5); }\n",
    );
    let grip = first_grip_for("src/pricing.rs", prod_src, &[test])?;
    assert_eq!(
        grip.relation_reason,
        RelationReason::AssertionTargetAffinity
    );
    if grip.assertion_targets_non_function != Some(false) {
        return Err(format!(
            "function affinity acquired module authority: {grip:?}"
        ));
    }
    // Exercise the same full producer on a supplied non-function seam. The
    // Rust inventory does not currently emit predicate seams for const items.
    let path = PathBuf::from("src/pricing.rs");
    let expression = "6 >= discount_threshold";
    let source = "const discount_threshold: i32 = 5;
pub const DISCOUNTED: bool = 6 >= discount_threshold;";
    let index = index_from_files(&[(path.clone(), source), (PathBuf::from(test.0), test.1)])?;
    let seam = RepoSeam::new(
        path,
        "DISCOUNTED",
        SeamKind::PredicateBoundary,
        source.find(expression).ok_or("missing const expression")?,
        2,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: expression.into(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = evidence_for_seam(&seam, &index);
    let module = evidence
        .related_tests
        .first()
        .ok_or("missing module assertion-target row")?;
    if module.relation_reason != RelationReason::AssertionTargetAffinity
        || module.assertion_targets_non_function != Some(true)
    {
        return Err(format!(
            "indexed module assertion target lost owner authority: {module:?}"
        ));
    }
    assert_eq!(grip.relation_confidence, RelationConfidence::Medium);
    Ok(())
}

#[test]
fn given_generic_option_match_arm_binding_when_related_tests_are_ranked_then_assertion_target_affinity_does_not_fire()
-> Result<(), String> {
    let prod_src = r#"
pub fn outcome_command(out_path: Option<&str>) -> &'static str {
    match out_path {
        Some(path) => path,
        None => "missing",
    }
}
"#;
    let test = (
        "tests/status_contract.rs",
        r#"
#[test]
fn path_word_is_not_owner_evidence() {
    let path = "target/ripr/outcome.json";
    assert_eq!(path, "target/ripr/outcome.json");
}
"#,
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/commands.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/commands.rs")], &index);
    let some_arm = seams
        .iter()
        .find(|s| s.kind() == SeamKind::MatchArm && s.expression().contains("Some(path)"))
        .ok_or_else(|| "expected Some(path) match-arm seam".to_string())?;
    let evidence = evidence_for_seam(some_arm, &index);

    assert!(
        evidence
            .related_tests
            .iter()
            .all(|test| { test.relation_reason != RelationReason::AssertionTargetAffinity }),
        "generic match-arm binding token should not create assertion-target affinity: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_specific_match_arm_variant_when_related_tests_are_ranked_then_assertion_target_affinity_still_fires()
-> Result<(), String> {
    let prod_src = r#"
pub enum Mode {
    Json,
    Text,
}

pub fn render_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Json => "json",
        Mode::Text => "text",
    }
}
"#;
    let test = (
        "tests/render_contract.rs",
        r#"
#[test]
fn mentions_json_variant() {
    let rendered = "Json";
    assert_eq!(rendered, "Json");
}
"#,
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/render.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/render.rs")], &index);
    let json_arm = seams
        .iter()
        .find(|s| s.kind() == SeamKind::MatchArm && s.expression().contains("Mode::Json"))
        .ok_or_else(|| "expected Mode::Json match-arm seam".to_string())?;
    let evidence = evidence_for_seam(json_arm, &index);

    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::AssertionTargetAffinity),
        "specific enum variant should still support assertion-target affinity: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_match_arm_expected_sink_token_when_related_tests_are_ranked_then_assertion_target_affinity_does_not_fire()
-> Result<(), String> {
    let prod_src = r#"
pub fn parse_c_escape(ch: char) -> char {
    match ch {
        '"' => '"',
        '\\' => '\\',
        _ => ch,
    }
}
"#;
    let test = (
        "tests/path_contract.rs",
        r#"
#[test]
fn return_value_word_is_not_match_arm_evidence() {
    let return_value = '"';
    assert_eq!(return_value, '"');
}
"#,
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/diff_path.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/diff_path.rs")], &index);
    let quote_arm = seams
        .iter()
        .find(|s| s.kind() == SeamKind::MatchArm && s.expression().contains("'\"'"))
        .ok_or_else(|| "expected quote match-arm seam".to_string())?;
    let evidence = evidence_for_seam(quote_arm, &index);

    assert!(
        evidence
            .related_tests
            .iter()
            .all(|test| { test.relation_reason != RelationReason::AssertionTargetAffinity }),
        "generic expected-sink token should not create match-arm assertion-target affinity: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn assertion_targets_seam_returns_false_for_empty_token_list() {
    // The `tokens.is_empty()` early-return is the cheap escape
    // hatch when a seam's `RequiredDiscriminator` carries no
    // interesting tokens (e.g. a one-character variable name).
    use crate::analysis::rust_index::TestFact;
    let test = TestFact {
        name: "synth".to_string(),
        file: PathBuf::from("tests/x.rs"),
        start_line: 1,
        end_line: 5,
        body: "assert_eq!(1, 1);".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    assert!(!assertion_targets_seam(&test, &[]));
}

#[test]
fn package_prefix_resolves_crates_and_nested_src_tests_layouts() {
    // `crates/<name>/src/...` form returns the `crates/<name>/` prefix.
    assert_eq!(
        package_prefix(Path::new("crates/ripr/src/auth/login.rs")).as_deref(),
        Some("crates/ripr/")
    );
    // `crates/<name>/tests/...` form (the second branch of the
    // strip_prefix-and-or guard) also returns the package prefix.
    assert_eq!(
        package_prefix(Path::new("crates/ripr/tests/integration.rs")).as_deref(),
        Some("crates/ripr/")
    );
    // Nested workspace path (rfind branch): the marker scan falls
    // through to the `/src/` rfind path.
    assert_eq!(
        package_prefix(Path::new("workspaces/foo/src/auth/login.rs")).as_deref(),
        Some("workspaces/foo/")
    );
    // Bare `src/...` returns None (prefix would be empty).
    assert_eq!(package_prefix(Path::new("src/foo.rs")), None);
    // Path under neither root.
    assert_eq!(package_prefix(Path::new("docs/note.rs")), None);
}

#[test]
fn given_owner_in_workspace_crate_when_test_is_in_other_crate_then_it_is_filtered_out()
-> Result<(), String> {
    // Owner lives in `crates/ripr_pricing/src/discount.rs`; a test
    // in a different package (`crates/ripr_other/tests/x.rs`)
    // must not appear as a related test, even if it would
    // otherwise satisfy a reason. Exercises the package-prefix
    // skip branch in `find_related_tests`.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let other_pkg_test = (
        "crates/ripr_other/tests/x.rs",
        "#[test] fn discounted_total_other_pkg() { assert_eq!(1, 1); }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (
            PathBuf::from("crates/ripr_pricing/src/discount.rs"),
            prod_src,
        ),
        (PathBuf::from(other_pkg_test.0), other_pkg_test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(
        &[PathBuf::from("crates/ripr_pricing/src/discount.rs")],
        &index,
    );
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    for grip in &evidence.related_tests {
        assert_ne!(
            grip.file,
            Path::new("crates/ripr_other/tests/x.rs"),
            "test in unrelated package should be filtered by package_prefix; \
                 got {grip:?}"
        );
    }
    Ok(())
}

#[test]
fn given_test_calls_helper_with_fixture_attribute_then_fixture_owner_affinity_fires()
-> Result<(), String> {
    // `test_uses_owner_fixture` accepts EITHER a fixture-named
    // helper OR a helper whose body contains `#[fixture]`. The
    // earlier `given_fixture_only_affinity_…` test exercises the
    // name-based branch (`make_quote`); this one exercises the
    // body-marker branch by using a non-fixture helper name but
    // placing the `#[fixture]` marker as an inline comment inside
    // the body. `FunctionFact.body` slices from the `fn` keyword
    // to the end of the function, so attributes ABOVE the `fn`
    // line are not captured — the marker must live inside the
    // body block.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n\
                        pub fn provide_quote() -> i32 {\n    // #[fixture]\n    100\n}\n";
    let test = (
        "tests/integration.rs",
        "#[test] fn quote_smoke() { let _ = provide_quote(); assert!(true); }\n",
    );
    let grip = first_grip_for("src/pricing.rs", prod_src, &[test])?;
    assert_eq!(grip.relation_reason, RelationReason::FixtureOwnerAffinity);
    Ok(())
}

// -- value-extraction-v2 ------------------------------------------
//
// Each test exercises one resolution path through `activate_evidence`:
// a related test calls the seam owner, the call arg is something
// `scalar_values` would reject (bare identifier, builder method,
// table row, rstest case, Some/Err wrapper), and the resolver in
// `analysis::value_resolution` should turn it into observed values
// - which `evidence_for_seam` then exposes via
// `TestGripEvidence.observed_values`. The negative tests pin the
// false-positive guards for comment/string shadows and unrelated
// identifiers.

fn observed_values_for(prod_src: &str, tests: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    for (path, src) in tests {
        files.push((PathBuf::from(*path), *src));
    }
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    Ok(evidence
        .observed_values
        .into_iter()
        .map(|v| v.value)
        .collect())
}

#[test]
fn given_boundary_owner_call_when_argument_is_path_constructor_then_observed_values_are_resolved()
-> Result<(), String> {
    let source = PathBuf::from("src/agent/loop_commands.rs");
    let source_src = r#"
use std::path::Path;

pub fn workflow_artifact_path(out_dir: &Path, file_name: &str) -> String {
    let out_dir = display_path(out_dir);
    if out_dir == "." {
        file_name.to_string()
    } else {
        format!("{}/{}", out_dir.trim_end_matches('/'), file_name)
    }
}

pub fn display_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_artifact_path_uses_output_directory() {
        let path = workflow_artifact_path(Path::new("target/ripr/workflow"), "workflow.json");
        assert_eq!(path, "target/ripr/workflow/workflow.json");
    }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/agent/loop_commands.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary && s.expression().contains("=="))
        .ok_or_else(|| "out_dir predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let values: Vec<String> = evidence
        .observed_values
        .iter()
        .map(|value| value.value.clone())
        .collect();

    assert!(
        values
            .iter()
            .any(|value| value == "\"target/ripr/workflow\""),
        "Path::new literal should become a concrete observed activation value; got {values:?}"
    );
    assert_eq!(evidence.activate.state, StageState::Yes);
    Ok(())
}

#[test]
fn given_let_binding_values_when_owner_call_uses_identifiers_then_observed_values_are_resolved()
-> Result<(), String> {
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_threshold() { let amount = 100; let threshold = 100; \
             assert_eq!(discounted_total(amount, threshold), 90); }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "100"),
        "let-resolved 100 must appear in observed values; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_shared_borrowed_let_binding_when_owner_call_uses_reference_then_observed_value_is_resolved()
-> Result<(), String> {
    let prod_src = "pub fn amount_matches(amount: &i32) -> bool { amount == &100 }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn borrowed_amount_reference() { \
                 let amount = 100; \
                 let actual = amount_matches(&amount); \
                 assert!(actual); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let values: Vec<String> = evidence
        .observed_values
        .iter()
        .map(|value| value.value.clone())
        .collect();
    assert!(
        values.iter().any(|value| value == "100"),
        "borrowed let binding literal must appear in observed values; got {values:?}; activation: {}; related: {:?}",
        evidence.activate.summary,
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_threshold_is_parameter_then_observed_values_stay_on_input_operand()
-> Result<(), String> {
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 \
                        { if amount >= discount_threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn below_threshold() { \
                 assert_eq!(discounted_total(50, 100), 50); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert_eq!(
        values,
        vec!["50".to_string()],
        "observed values should describe the tested input operand, not the boundary parameter"
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_input_operand_is_direct_parameter_alias_then_observed_values_are_resolved()
-> Result<(), String> {
    let prod_src = r#"
pub fn discounted_total(raw_amount: i32, threshold: i32) -> i32 {
    let amount = raw_amount;
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn below_threshold() { \
                 assert_eq!(discounted_total(50, 100), 50); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert_eq!(
        values,
        vec!["50".to_string()],
        "direct local aliases of owner parameters should resolve to the original owner-call argument"
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_if_let_alias_parameter_name_has_prefix_then_exact_parameter_is_used()
-> Result<(), String> {
    let prod_src = r#"
pub fn discounted_total(raw_amount: Option<i32>, raw_amount_extra: Option<i32>, threshold: i32) -> i32 {
    if let Some(amount) = raw_amount_extra {
        if amount >= threshold { amount - 10 } else { amount }
    } else {
        0
    }
}
"#;
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn below_threshold() { \
                 assert_eq!(discounted_total(Some(50), Some(60), 50), 60); \
             }\n",
    );
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    files.push((PathBuf::from(test.0), test.1));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary
                && s.expression().contains("amount >= threshold")
        })
        .ok_or_else(|| "amount predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let values: Vec<String> = evidence
        .observed_values
        .iter()
        .map(|v| v.value.clone())
        .collect();
    assert_eq!(
        values,
        vec!["60".to_string()],
        "prefix parameter matches must resolve amount from raw_amount_extra, not raw_amount"
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_match_alias_is_comment_then_local_boundary_stays_open()
-> Result<(), String> {
    let prod_src = r#"
pub fn discounted_total(raw_amount: Option<i32>, threshold: i32) -> i32 {
    // match raw_amount { Some(amount) => if amount >= threshold { amount - 10 } else { amount }, _ => 0 }
    let amount = 1;
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_threshold() { \
                 assert_eq!(discounted_total(Some(50), 50), 1); \
             }\n",
    );
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    files.push((PathBuf::from(test.0), test.1));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary
                && s.expression().contains("amount >= threshold")
        })
        .ok_or_else(|| "amount predicate seam present".to_string())?;
    assert_commented_alias_leaves_local_boundary_open(predicate, &index)
}

#[test]
fn given_boundary_owner_call_when_inline_match_alias_is_comment_then_local_boundary_stays_open()
-> Result<(), String> {
    let prod_src = r#"
pub fn discounted_total(raw_amount: Option<i32>, threshold: i32) -> i32 {
    let _note = 0; // match raw_amount { Some(amount) => if amount >= threshold { amount - 10 } else { amount }, _ => 0 }
    let amount = 1;
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_threshold() { \
                 assert_eq!(discounted_total(Some(50), 50), 1); \
             }\n",
    );
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    files.push((PathBuf::from(test.0), test.1));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary
                && s.expression().contains("amount >= threshold")
        })
        .ok_or_else(|| "amount predicate seam present".to_string())?;
    assert_commented_alias_leaves_local_boundary_open(predicate, &index)
}

#[test]
fn given_boundary_owner_call_when_match_wrapper_is_comment_then_local_boundary_stays_open()
-> Result<(), String> {
    let prod_src = r#"
pub fn discounted_total(raw_amount: Option<i32>, threshold: i32) -> i32 {
    let _seen = match raw_amount { _ => false };
    // Some(amount)
    let amount = 1;
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_threshold() { \
                 assert_eq!(discounted_total(Some(50), 50), 1); \
             }\n",
    );
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    files.push((PathBuf::from(test.0), test.1));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary
                && s.expression().contains("amount >= threshold")
        })
        .ok_or_else(|| "amount predicate seam present".to_string())?;
    assert_commented_alias_leaves_local_boundary_open(predicate, &index)
}

#[test]
fn given_boundary_owner_call_when_inline_match_wrapper_is_comment_then_local_boundary_stays_open()
-> Result<(), String> {
    let prod_src = r#"
pub fn discounted_total(raw_amount: Option<i32>, threshold: i32) -> i32 {
    let _seen = match raw_amount { _ => false }; // Some(amount)
    let amount = 1;
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_threshold() { \
                 assert_eq!(discounted_total(Some(50), 50), 1); \
             }\n",
    );
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    files.push((PathBuf::from(test.0), test.1));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary
                && s.expression().contains("amount >= threshold")
        })
        .ok_or_else(|| "amount predicate seam present".to_string())?;
    assert_commented_alias_leaves_local_boundary_open(predicate, &index)
}

/// #4270: with the commented alias ignored, `amount` is the local
/// `let amount = 1;`, so both owners compare `threshold` against 1. The
/// test passes `threshold = 50` while `raw_amount` is also 50: reading the
/// commented alias would make `amount` equal `threshold` and close the
/// boundary. The local reading leaves `amount == threshold` open, as
/// `check` reports it (`classify::activation` commented-alias test).
fn assert_commented_alias_leaves_local_boundary_open(
    predicate: &RepoSeam,
    index: &RustIndex,
) -> Result<(), String> {
    let evidence = evidence_for_seam(predicate, index);
    let observed: Vec<&str> = evidence
        .observed_values
        .iter()
        .map(|fact| fact.value.as_str())
        .collect();
    let missing: Vec<&str> = evidence
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.as_str())
        .collect();
    let class = crate::analysis::seam_classification::classify_seam(predicate, &evidence);
    if observed != ["50"]
        || missing != ["amount (equality boundary)"]
        || class == SeamGripClass::StronglyGripped
    {
        return Err(format!(
            "a commented alias must not close `amount >= threshold`; expected the local boundary open, got {} observed {observed:?} missing {missing:?}",
            class.as_str()
        ));
    }
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_input_operand_is_iterator_local_then_activation_is_static_limitation()
-> Result<(), String> {
    let prod_src = "pub fn sum_from_offset(values: &[i32], offset: usize) -> i32 { \
                            let mut total = 0; \
                            for (idx, value) in values.iter().enumerate() { \
                                if idx >= offset { total += *value; } \
                            } \
                            total \
                        }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn sums_after_offset() { \
                 assert_eq!(sum_from_offset(&[1, 2, 3], 1), 5); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.activate.summary.contains("iterator-derived"),
        "unresolved iterator-local boundary must explain why it is limited; got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "iterator-local activation values must not be invented from owner-call args; got {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "unresolved iterator-local boundary must not emit exact candidate discriminator; got {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_input_operand_is_computed_local_then_activation_stays_static_limitation()
-> Result<(), String> {
    let prod_src = "pub fn discounted_total(raw_amount: i32, threshold: i32) -> i32 { \
                            let amount = raw_amount + 1; \
                            if amount >= threshold { amount - 10 } else { amount } \
                        }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn below_threshold() { \
                 assert_eq!(discounted_total(50, 100), 51); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/pricing.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.activate.summary.contains("local or computed"),
        "computed local boundary operands must remain a named limitation; got {}",
        evidence.activate.summary
    );
    assert!(
        !evidence.activate.summary.contains("iterator-derived"),
        "computed local boundary operands must not be routed as iterator-derived; got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "computed local activation values must not be invented from owner-call args; got {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "computed local boundary operands must not emit exact candidate discriminator; got {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_non_comparison_predicate_when_direct_owner_call_exists_then_activation_is_value_insensitive()
-> Result<(), String> {
    let prod_src = "pub fn has_missing(missing: &[String]) -> bool { \
                            if missing.is_empty() { true } else { false } \
                        }\n";
    let test = (
        "tests/missing_tests.rs",
        "#[test] fn empty_missing_is_true() { \
                 assert!(has_missing(&[])); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/missing.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/missing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary && s.expression().contains("missing.is_empty()")
        })
        .ok_or_else(|| "non-comparison predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .activate
            .summary
            .contains("direct owner call for value-insensitive seam"),
        "non-comparison predicates should not require scalar activation values; got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "non-comparison predicate activation must not invent collection literal values; got {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "non-comparison predicates must not emit exact boundary candidates; got {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_input_operand_is_closure_local_then_activation_is_static_limitation()
-> Result<(), String> {
    let prod_src = "pub struct FunctionSummary { pub id: &'static str } \
                        pub fn has_owner(functions: &[FunctionSummary], owner: &str) -> bool { \
                            functions.iter().any(|function| function.id == owner) \
                        }\n";
    let test = (
        "tests/owner_tests.rs",
        "#[test] fn finds_owner() { \
                 let functions = [FunctionSummary { id: \"score\" }]; \
                 assert!(has_owner(&functions, \"score\")); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/owner.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/owner.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary
                && s.expression().contains("function.id == owner")
        })
        .ok_or_else(|| "closure predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.activate.summary.contains("closure-derived"),
        "closure boundary operands must be routed precisely; got {}",
        evidence.activate.summary
    );
    assert!(
        !evidence.activate.summary.contains("iterator-derived"),
        "closure boundary operands must not be routed as iterator-derived; got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "closure-local activation values must not be invented from owner-call args; got {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "closure-local boundary operands must not emit exact candidate discriminator; got {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

/// #12060: a test related to a match arm's owner only by proximity cannot
/// raise the arm's grip through an assertion that pins another indexed
/// function (`assert_eq!(reduce(..), Reduction::Over(..))`), while the same
/// assertion in a test that also calls the owner still counts. Pinned through
/// both the full and the compact entry points, which must agree.
#[test]
fn proximity_test_pinning_another_function_cannot_grade_a_match_arm_up() -> Result<(), String> {
    type Stages = (StageState, StageState, StageState);
    let stages_for = |extra_test: &str| -> Result<(Stages, Stages, Vec<OracleStrength>), String> {
        let prod = format!(
            "#[derive(Debug, PartialEq)]\npub enum Reduction {{ Failure, Over(u64) }}\n\
             pub fn reduce(tokens: u64) -> Reduction {{\n    if tokens > 9 {{ Reduction::Failure }} else {{ Reduction::Over(tokens) }}\n}}\n\
             pub fn consume(tokens: u64) -> bool {{\n    match reduce(tokens) {{\n        Reduction::Failure => false,\n        Reduction::Over(wait) => wait < 5,\n    }}\n}}\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n    {extra_test}\n}}\n"
        );
        let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let arm = seams
            .iter()
            .find(|s| s.kind() == SeamKind::MatchArm && s.expression().contains("Over"))
            .ok_or_else(|| "Over arm seam present".to_string())?;
        let full = evidence_for_seam(arm, &index);
        let context = CompactGripContext::new(&index);
        let compact = compact_evidence_for_seam(arm, &context);
        let published: Vec<OracleStrength> = full
            .related_tests
            .iter()
            .map(|grip| grip.oracle_strength.clone())
            .collect();
        Ok((
            (
                full.propagate.state,
                full.observe.state,
                full.discriminate.state,
            ),
            (
                compact.propagate.state,
                compact.observe.state,
                compact.discriminate.state,
            ),
            published,
        ))
    };
    let other_function =
        stages_for("#[test] fn reduce_over() { assert_eq!(reduce(3), Reduction::Over(3)); }")?;
    let owner_and_other = stages_for(
        "#[test] fn consume_and_reduce() { let _ = consume(3); assert_eq!(reduce(3), Reduction::Over(3)); }",
    )?;
    assert_eq!(other_function.0, other_function.1, "full and compact agree");
    assert_eq!(
        owner_and_other.0, owner_and_other.1,
        "full and compact agree"
    );
    assert_eq!(
        other_function.0,
        (StageState::Unknown, StageState::No, StageState::No),
        "other-function"
    );
    assert_eq!(
        owner_and_other.0,
        (StageState::Yes, StageState::Yes, StageState::Yes),
        "owner+other"
    );
    // The related-test record and the agent's strong-test pick read the same
    // credited view: an excluded assertion is not published as an oracle.
    assert_eq!(
        other_function.2,
        vec![OracleStrength::None],
        "published other-function"
    );
    assert_eq!(
        owner_and_other.2,
        vec![OracleStrength::Strong],
        "published owner+other"
    );
    Ok(())
}

/// #12434: the same refusal for a predicate boundary. `wait < 5` in `consume`
/// is read through `reduce`, so a proximity test that pins `reduce` lends it no
/// oracle once a test that runs `consume` is related, while a test that also
/// calls `consume` still does. With no test tied to `consume` by a relation
/// that establishes reach, the seam is `activation_unknown` and keeps the
/// lent oracle: refusing it would read the seam `reachable_unrevealed` and
/// claim a test runs code nothing is seen calling. Full and compact entry
/// points must agree on the stage they credit.
#[test]
fn proximity_test_pinning_another_function_lends_a_predicate_boundary_no_oracle()
-> Result<(), String> {
    let published_for = |extra_tests: &str| -> Result<(Vec<OracleStrength>, bool), String> {
        let prod = format!(
            "#[derive(Debug, PartialEq)]\npub enum Reduction {{ Failure, Over(u64) }}\n\
             pub fn reduce(tokens: u64) -> Reduction {{\n    if tokens > 9 {{ Reduction::Failure }} else {{ Reduction::Over(tokens) }}\n}}\n\
             pub fn consume(tokens: u64) -> bool {{\n    match reduce(tokens) {{\n        Reduction::Failure => false,\n        Reduction::Over(wait) => wait < 5,\n    }}\n}}\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n    {extra_tests}\n}}\n"
        );
        let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let boundary = seams
            .iter()
            .find(|s| {
                s.kind() == SeamKind::PredicateBoundary && s.expression().contains("wait < 5")
            })
            .ok_or_else(|| "wait < 5 boundary seam present".to_string())?;
        let full = evidence_for_seam(boundary, &index);
        let context = CompactGripContext::new(&index);
        let compact = compact_evidence_for_seam(boundary, &context);
        let published = full
            .related_tests
            .iter()
            .map(|grip| grip.oracle_strength.clone())
            .collect();
        let agree = full.observe.state == compact.observe.state
            && full.discriminate.state == compact.discriminate.state;
        Ok((published, agree))
    };
    let other = "#[test] fn reduce_over() { assert_eq!(reduce(3), Reduction::Over(3)); }";
    let (alone, alone_agree) = published_for(other)?;
    let (with_runner, runner_agree) = published_for(&format!(
        "{other} #[test] fn consume_runs() {{ let _ = consume(3); }}"
    ))?;
    let (owner_and_other, both_agree) = published_for(
        "#[test] fn consume_and_reduce() { let _ = consume(3); assert_eq!(reduce(3), Reduction::Over(3)); }",
    )?;
    assert!(
        alone_agree && runner_agree && both_agree,
        "full and compact agree"
    );
    assert_eq!(
        alone,
        vec![OracleStrength::Strong],
        "no runner keeps credit"
    );
    assert_eq!(
        with_runner,
        vec![OracleStrength::None, OracleStrength::None],
        "runner without assertion: other-function lends none"
    );
    assert_eq!(owner_and_other, vec![OracleStrength::Strong], "owner+other");
    Ok(())
}

/// #12264: an assertion that reads a local bound to another function pins that
/// function, the same attribution `ripr check` makes. The repo-seam gate reads
/// the local's initializer, so `let r = reduce(3); assert_eq!(r, ..)` lends the
/// owner's predicate boundary no oracle, while a local bound to the owner's own
/// call keeps its credit.
#[test]
fn proximity_assertion_on_a_local_bound_to_another_function_lends_no_oracle() -> Result<(), String>
{
    let published_for = |extra_tests: &str| -> Result<Vec<OracleStrength>, String> {
        let prod = format!(
            "#[derive(Debug, PartialEq)]\npub enum Reduction {{ Failure, Over(u64) }}\n\
             pub fn reduce(tokens: u64) -> Reduction {{\n    if tokens > 9 {{ Reduction::Failure }} else {{ Reduction::Over(tokens) }}\n}}\n\
             pub fn consume(tokens: u64) -> bool {{\n    match reduce(tokens) {{\n        Reduction::Failure => false,\n        Reduction::Over(wait) => wait < 5,\n    }}\n}}\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n    {extra_tests}\n}}\n"
        );
        let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let boundary = seams
            .iter()
            .find(|s| {
                s.kind() == SeamKind::PredicateBoundary && s.expression().contains("wait < 5")
            })
            .ok_or_else(|| "wait < 5 boundary seam present".to_string())?;
        let context = CompactGripContext::new(&index);
        let full = evidence_for_seam(boundary, &index);
        let compact = compact_evidence_for_seam(boundary, &context);
        assert_eq!(
            full.observe.state, compact.observe.state,
            "full and compact agree on observe"
        );
        assert_eq!(
            full.discriminate.state, compact.discriminate.state,
            "full and compact agree on discriminate"
        );
        Ok(full
            .related_tests
            .iter()
            .map(|grip| grip.oracle_strength.clone())
            .collect())
    };
    let runner = "#[test] fn consume_runs() { let _ = consume(3); }";
    let direct = "#[test] fn reduce_over() { assert_eq!(reduce(3), Reduction::Over(3)); }";
    let bound =
        "#[test] fn reduce_over() { let r = reduce(3); assert_eq!(r, Reduction::Over(3)); }";
    let owner_bound = "#[test] fn consume_pinned() { let c = consume(3); assert_eq!(c, true); }";
    assert_eq!(
        published_for(&format!("{direct} {runner}"))?,
        vec![OracleStrength::None, OracleStrength::None],
        "direct spelling: the other function lends none"
    );
    assert_eq!(
        published_for(&format!("{bound} {runner}"))?,
        vec![OracleStrength::None, OracleStrength::None],
        "a local bound to the other function lends none"
    );
    assert!(
        published_for(&format!("{owner_bound} {runner}"))?.contains(&OracleStrength::Strong),
        "a local bound to the owner's own call keeps the oracle"
    );
    Ok(())
}

/// #12600/#12671: the same refusal for a returned value. `Ok(n)` in
/// `parse_masked` is a value `parse_pinned` also returns, so a same-file test
/// that pins `parse_pinned` lends it no oracle once a test that runs
/// `parse_masked` is related. With no such test every related test is
/// proximity-only and keeps the lent oracle, so the seam stays
/// `activation_unknown` rather than reading `reachable_unrevealed`.
#[test]
fn proximity_test_pinning_another_function_lends_a_return_value_no_oracle() -> Result<(), String> {
    let published_for = |extra_tests: &str| -> Result<Vec<OracleStrength>, String> {
        let prod = format!(
            "pub fn parse_masked(n: u8) -> Result<u8, u8> {{\n    if n % 2 == 1 {{ Err(1) }} else {{ Ok(n) }}\n}}\n\
             pub fn parse_pinned(n: u8) -> Result<u8, u8> {{\n    if n % 2 == 0 {{ Err(2) }} else {{ Ok(n) }}\n}}\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n    {extra_tests}\n}}\n"
        );
        let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let value = seams
            .iter()
            .find(|s| {
                s.kind() == SeamKind::ReturnValue
                    && s.expression() == "Ok(n)"
                    && s.display_line() == 2
            })
            .ok_or_else(|| "parse_masked Ok(n) return_value seam present".to_string())?;
        let full = evidence_for_seam(value, &index);
        let context = CompactGripContext::new(&index);
        let compact = compact_evidence_for_seam(value, &context);
        assert!(
            full.observe.state == compact.observe.state
                && full.discriminate.state == compact.discriminate.state,
            "full and compact agree"
        );
        Ok(full
            .related_tests
            .iter()
            .map(|grip| grip.oracle_strength.clone())
            .collect())
    };
    let other = "#[test] fn pinned_even() { assert_eq!(parse_pinned(2).unwrap_err(), 2); }";
    let alone = published_for(other)?;
    let with_runner = published_for(&format!(
        "{other} #[test] fn masked_runs() {{ let _ = parse_masked(1); }}"
    ))?;
    assert!(
        alone.iter().all(|o| *o != OracleStrength::None),
        "no runner keeps credit: {alone:?}"
    );
    assert!(
        with_runner.iter().all(|o| *o == OracleStrength::None),
        "runner without assertion: other-function lends none: {with_runner:?}"
    );
    Ok(())
}

/// #12722: an exact error-variant pin reads the owner's `Err` arm, so it is
/// published as no oracle on the owner's returned-value `Ok(n)` seam, while an
/// exact value assertion on that value keeps its strong credit. The same pin
/// still credits the `Err(..)` seam it names.
#[test]
fn exact_error_pin_is_not_published_as_an_oracle_on_the_ok_value_seam() -> Result<(), String> {
    let prod = "#[derive(Debug, PartialEq)]\npub enum Fault {\n    Even,\n}\n\
         pub fn parse_pinned(n: u8) -> Result<u8, Fault> {\n    if n % 2 == 0 { Err(Fault::Even) } else { Ok(n) }\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    \
         #[test] fn pinned_even() { assert_eq!(parse_pinned(2).unwrap_err(), Fault::Even); }\n}\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let published = |expression: &str| -> Result<Vec<OracleStrength>, String> {
        let seam = seams
            .iter()
            .find(|s| s.expression() == expression)
            .ok_or_else(|| format!("{expression} seam present"))?;
        Ok(evidence_for_seam(seam, &index)
            .related_tests
            .iter()
            .map(|grip| grip.oracle_strength.clone())
            .collect())
    };
    assert_eq!(
        published("Ok(n)")?,
        vec![OracleStrength::None],
        "the error pin cannot see the Ok value"
    );
    assert_eq!(
        published("Err(Fault::Even)")?,
        vec![OracleStrength::Strong],
        "the same pin still credits the Err value it names"
    );
    Ok(())
}

/// #12757: the mirror of the error-pin rule. An exact assertion on the `Ok` /
/// `Some` payload passes only when the call took the success exit, so it is
/// published as no oracle on the owner's `Err(..)` / `None` seam, while it
/// keeps its strong credit on the success seam. The pin that names the failure
/// arm keeps the failure seam, and an assertion that turns the failure into a
/// value (`unwrap_or`) is left at its existing grade.
#[test]
fn exact_ok_assertion_is_not_published_as_an_oracle_on_the_failure_seam() -> Result<(), String> {
    let prod = "#[derive(Debug, PartialEq)]\npub enum Fault {\n    Even,\n}\n\
         pub fn parse_pinned(n: u8) -> Result<u8, Fault> {\n    if n % 2 == 0 { Err(Fault::Even) } else { Ok(n) }\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    \
         #[test] fn pinned_even() { assert_eq!(parse_pinned(2).unwrap_err(), Fault::Even); }\n    \
         #[test] fn exact_odd() { assert_eq!(parse_pinned(1).unwrap(), 1); }\n    \
         #[test] fn ok_wrapper_odd() { assert_eq!(parse_pinned(3), Ok(3)); }\n    \
         #[test] fn whole_err() { assert_eq!(parse_pinned(2), Err(Fault::Even)); }\n    \
         }\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let published =
        |owner: &str, expression: &str, test: &str| -> Result<Option<OracleStrength>, String> {
            let seam = seams
                .iter()
                .find(|s| s.expression() == expression && s.owner().ends_with(owner))
                .ok_or_else(|| format!("{owner}: {expression} seam present"))?;
            Ok(evidence_for_seam(seam, &index)
                .related_tests
                .iter()
                .find(|grip| grip.test_name == test)
                .map(|grip| grip.oracle_strength.clone()))
        };
    let strong = Some(OracleStrength::Strong);
    // Result: the failure seam, then the success seam.
    assert_ne!(
        published("parse_pinned", "Err(Fault::Even)", "exact_odd")?,
        strong,
        "unwrap on the Ok exit"
    );
    assert_ne!(
        published("parse_pinned", "Err(Fault::Even)", "ok_wrapper_odd")?,
        strong,
        "Ok(..) wrapper"
    );
    assert_eq!(
        published("parse_pinned", "Err(Fault::Even)", "pinned_even")?,
        strong,
        "the named pin"
    );
    assert_eq!(
        published("parse_pinned", "Err(Fault::Even)", "whole_err")?,
        strong,
        "the whole Err pin"
    );
    assert_eq!(
        published("parse_pinned", "Ok(n)", "exact_odd")?,
        strong,
        "the Ok value stays credited"
    );
    assert_eq!(
        published("parse_pinned", "Ok(n)", "ok_wrapper_odd")?,
        strong,
        "the Ok wrapper stays credited"
    );
    Ok(())
}

/// #12757: with only success-payload assertions, the failure seam's
/// discriminate stage agrees with the related-test record: no oracle reaches
/// the `Err(..)` arm, so the stage is `No` rather than `Weak`, while the
/// success seam stays `Yes`.
#[test]
fn success_only_assertions_leave_the_failure_seam_undiscriminated() -> Result<(), String> {
    let prod = "#[derive(Debug, PartialEq)]\npub enum Fault {\n    Even,\n}\n\
         pub fn parse_pinned(n: u8) -> Result<u8, Fault> {\n    if n % 2 == 0 { Err(Fault::Even) } else { Ok(n) }\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    \
         #[test] fn exact_odd() { assert_eq!(parse_pinned(1).unwrap(), 1); }\n    \
         #[test] fn ok_wrapper_odd() { assert_eq!(parse_pinned(3), Ok(3)); }\n    \
         }\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let stage = |expression: &str| -> Result<StageState, String> {
        let seam = seams
            .iter()
            .find(|s| s.expression() == expression)
            .ok_or_else(|| format!("{expression} seam present"))?;
        Ok(evidence_for_seam(seam, &index).discriminate.state)
    };
    assert_eq!(stage("Err(Fault::Even)")?, StageState::No, "failure arm");
    assert_eq!(stage("Ok(n)")?, StageState::Yes, "success arm");
    Ok(())
}

/// #12836: on an `error_variant` seam, an exact error-variant pin that names a
/// sibling variant is not a discriminator for this seam. The classify stage
/// already grades it weak (`kind-match false`); the related-test record must
/// not publish the same assertion at strong, so both views agree. The seam the
/// pin does name keeps its strong credit.
#[test]
fn sibling_variant_pin_reads_weak_in_the_stage_and_the_related_test_record() -> Result<(), String> {
    let prod = "#[derive(Debug, PartialEq)]\npub enum Fault {\n    Zero,\n    One,\n}\n\
         pub fn classify(n: u8) -> Result<u8, Fault> {\n    \
         if n == 0 { return Err(Fault::Zero); }\n    \
         if n == 1 { return Err(Fault::One); }\n    Ok(n)\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    \
         #[test] fn zero_is_fault_zero() { assert_eq!(classify(0).unwrap_err(), Fault::Zero); }\n}\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let evidence = |expression: &str| -> Result<TestGripEvidence, String> {
        let seam = seams
            .iter()
            .find(|s| s.kind() == SeamKind::ErrorVariant && s.expression() == expression)
            .ok_or_else(|| format!("error_variant seam {expression} present"))?;
        Ok(evidence_for_seam(seam, &index))
    };

    let one = evidence("Err(Fault::One)")?;
    let [grip] = one.related_tests.as_slice() else {
        return Err(format!(
            "one related test expected: {:?}",
            one.related_tests
        ));
    };
    assert_eq!(grip.oracle_kind, OracleKind::ExactErrorVariant);
    assert_eq!(
        grip.oracle_strength,
        OracleStrength::Weak,
        "a sibling-variant pin must not read strong on this seam"
    );
    assert_eq!(
        one.discriminate.state,
        StageState::Weak,
        "stage and record agree: {}",
        one.discriminate.summary
    );

    let zero = evidence("Err(Fault::Zero)")?;
    assert_eq!(
        zero.related_tests[0].oracle_strength,
        OracleStrength::Strong,
        "the pin still credits the variant it names"
    );
    assert_eq!(zero.discriminate.state, StageState::Yes);
    Ok(())
}

/// #12897: a guarded `Result` match that names a sibling variant is the same
/// shape as the exact pin above, so the related-test record grades it weak as
/// the classify stage does, and the seam it does name keeps its grade.
#[test]
fn sibling_variant_guarded_match_reads_weak_in_the_stage_and_the_related_test_record()
-> Result<(), String> {
    let prod = "#[derive(Debug, PartialEq)]\npub enum Fault {\n    Zero,\n    One,\n}\n\
         pub fn classify(n: u8) -> Result<u8, Fault> {\n    \
         if n == 0 { return Err(Fault::Zero); }\n    \
         if n == 1 { return Err(Fault::One); }\n    Ok(n)\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    \
         #[test] fn zero_is_fault_zero() {\n        \
         match classify(0) { Err(Fault::Zero) => {} other => panic!(\"unexpected {other:?}\") }\n    }\n}\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let evidence = |expression: &str| -> Result<TestGripEvidence, String> {
        let seam = seams
            .iter()
            .find(|s| s.kind() == SeamKind::ErrorVariant && s.expression() == expression)
            .ok_or_else(|| format!("error_variant seam {expression} present"))?;
        Ok(evidence_for_seam(seam, &index))
    };

    let zero = evidence("Err(Fault::Zero)")?;
    let [zero_grip] = zero.related_tests.as_slice() else {
        return Err(format!(
            "one related test expected: {:?}",
            zero.related_tests
        ));
    };
    assert_eq!(
        zero_grip.oracle_kind,
        OracleKind::GuardedResultMatch,
        "fixture shape: the test must extract a guarded Result match"
    );
    assert_eq!(
        zero_grip.oracle_strength,
        OracleStrength::Strong,
        "the match still credits the variant it names"
    );
    assert_eq!(zero.discriminate.state, StageState::Yes);

    let one = evidence("Err(Fault::One)")?;
    let [grip] = one.related_tests.as_slice() else {
        return Err(format!(
            "one related test expected: {:?}",
            one.related_tests
        ));
    };
    assert_eq!(grip.oracle_kind, OracleKind::GuardedResultMatch);
    assert_eq!(
        grip.oracle_strength,
        OracleStrength::Weak,
        "a sibling-variant guarded match must not read strong on this seam"
    );
    assert_eq!(
        one.discriminate.state,
        StageState::Weak,
        "stage and record agree: {}",
        one.discriminate.summary
    );
    Ok(())
}

/// #12757: the text rules behind the failure-seam withhold, including the
/// `Option` / `None` spelling the seam inventory does not surface here.
#[test]
fn success_payload_assertion_rules_read_the_failure_arm_by_text() {
    assert!(constructs_failure_arm("Err(Fault::Even)"));
    assert!(constructs_failure_arm("None"));
    assert!(constructs_failure_arm("return Err(Fault::Even);"));
    assert!(!constructs_failure_arm("Ok(n)"));
    assert!(!constructs_failure_arm("Some(n / 2)"));
    assert!(!constructs_failure_arm("Errand(x)"));
    for success_only in [
        "assert_eq!(parse_pinned(1).unwrap(), 1);",
        "assert_eq!(parse_pinned(1).expect(\"odd\"), 1);",
        "assert_eq!(parse_pinned(3), Ok(3));",
        "assert_eq!(half(6), Some(3));",
        "assert_ok_eq!(parse_pinned(1), 1);",
        "assert_some_eq!(half(6), 3);",
    ] {
        assert!(pins_success_payload_only(success_only), "{success_only}");
    }
    for failure_or_mixed in [
        "assert_eq!(parse_pinned(2).unwrap_err(), Fault::Even);",
        "assert_eq!(parse_pinned(2), Err(Fault::Even));",
        "assert_eq!(half(7), None);",
        "assert_eq!(parse_pinned(2).unwrap_or(9), 9);",
        "assert_eq!(parse_pinned(1).ok(), Some(1));",
        "assert_eq!(parse_pinned(1).map_err(|e| e).unwrap(), 1);",
        "assert_eq!(parse_pinned(1), 1); // Ok(1) in a comment",
        "assert_eq!(parse_pinned(1).len(), 1);",
    ] {
        assert!(
            !pins_success_payload_only(failure_or_mixed),
            "{failure_or_mixed}"
        );
    }
}

/// #12733 / #12734: the skipped error-variant pin must read the same in every
/// view of the `Ok(n)` seam. The classify stage's discriminate evidence agrees
/// with the related-test record (no oracle credited), and the record says the
/// assertion pins a different arm instead of claiming the test has no oracle.
#[test]
fn skipped_error_pin_reads_the_same_in_the_stage_and_the_related_test_record() -> Result<(), String>
{
    let prod = "#[derive(Debug, PartialEq)]\npub enum Fault {\n    Even,\n}\n\
         pub fn parse_pinned(n: u8) -> Result<u8, Fault> {\n    if n % 2 == 0 { Err(Fault::Even) } else { Ok(n) }\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n    \
         #[test] fn pinned_even() { assert_eq!(parse_pinned(2).unwrap_err(), Fault::Even); }\n}\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let evidence = |expression: &str| -> Result<TestGripEvidence, String> {
        let seam = seams
            .iter()
            .find(|s| s.expression() == expression)
            .ok_or_else(|| format!("{expression} seam present"))?;
        Ok(evidence_for_seam(seam, &index))
    };

    let ok_seam = evidence("Ok(n)")?;
    let [grip] = ok_seam.related_tests.as_slice() else {
        return Err(format!(
            "one related test expected: {:?}",
            ok_seam.related_tests
        ));
    };
    assert_eq!(grip.oracle_strength, OracleStrength::None);
    assert_eq!(grip.oracle_kind, OracleKind::ExactErrorVariant);
    assert_eq!(
        grip.evidence_summary,
        "exact error-variant assertion on a different arm than this seam's returned value"
    );
    assert!(
        super::pins_other_arm(&grip.oracle_kind, &grip.oracle_strength),
        "the record is the typed marker for a pin on a different arm"
    );
    assert_eq!(
        ok_seam.discriminate.state,
        StageState::No,
        "stage must agree with the record: {}",
        ok_seam.discriminate.summary
    );
    assert!(
        ok_seam
            .discriminate
            .summary
            .contains("is `none` (kind-match false)"),
        "stage summary must not read strong: {}",
        ok_seam.discriminate.summary
    );

    // The same pin still credits the `Err(..)` seam it names, in every view.
    let err_seam = evidence("Err(Fault::Even)")?;
    assert_eq!(
        err_seam.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    assert!(
        !super::pins_other_arm(
            &err_seam.related_tests[0].oracle_kind,
            &err_seam.related_tests[0].oracle_strength
        ),
        "a pin that names the seam's own Err is not a different-arm pin"
    );
    assert_eq!(err_seam.discriminate.state, StageState::Yes);
    Ok(())
}

/// #14011: whether an assertion pins another function is decided once per
/// (owner, test, oracle) for the whole context, not once per ranking. The
/// owner (`consume`) has proximity-only related tests whose assertions read a
/// local, so the decision runs, and a second sweep over the same seam reads
/// the memo instead of rebuilding the assertion text for every oracle.
#[test]
fn other_function_pin_decisions_are_computed_once_per_context() -> Result<(), String> {
    const SWEEPS: usize = 25;
    let mut extras = String::new();
    let mut tests = String::from(
        "#[test] fn consume_and_reduce() { let _ = consume(3); let r = reduce(3); assert_eq!(r, Reduction::Over(3)); }\n",
    );
    for i in 0..6 {
        extras.push_str(&format!("pub fn extra_{i}() -> u64 {{ {i} }}\n"));
        tests.push_str(&format!(
            "#[test] fn extra_{i}_pin() {{ let v = extra_{i}(); assert_eq!(v, {i}); }}\n"
        ));
    }
    let prod = format!(
        "#[derive(Debug, PartialEq)]\npub enum Reduction {{ Failure, Over(u64) }}\n\
         pub fn reduce(tokens: u64) -> Reduction {{\n    if tokens > 9 {{ Reduction::Failure }} else {{ Reduction::Over(tokens) }}\n}}\n\
         pub fn consume(tokens: u64) -> bool {{\n    match reduce(tokens) {{\n        Reduction::Failure => false,\n        Reduction::Over(wait) => wait < 5,\n    }}\n}}\n\
         {extras}\
         #[cfg(test)]\nmod tests {{\n    use super::*;\n    {tests}\n}}\n"
    );
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let arm = seams
        .iter()
        .find(|s| s.kind() == SeamKind::MatchArm && s.expression().contains("Over"))
        .ok_or_else(|| "Over arm seam present".to_string())?;
    let context = CompactGripContext::new(&index);
    let owner_fn = context.owner_function(arm.file(), arm.display_line());
    let related = find_related_tests_with_context(arm, &context);

    PIN_DECISIONS_COMPUTED.with(|count| count.set(0));
    let mut first = related.clone();
    let first_oracles = sort_related_tests_for_seam(arm, &context, owner_fn, &mut first);
    let computed = PIN_DECISIONS_COMPUTED.with(|count| count.get());
    if computed == 0 {
        return Err("fixture must reach the other-function pin decision".to_string());
    }
    for _ in 0..SWEEPS {
        let mut again = related.clone();
        let again_oracles = sort_related_tests_for_seam(arm, &context, owner_fn, &mut again);
        if again_oracles != first_oracles {
            return Err("a memoized sweep changed the ranked oracles".to_string());
        }
    }
    let after = PIN_DECISIONS_COMPUTED.with(|count| count.get());
    if after != computed {
        return Err(format!(
            "expected {computed} decisions across {SWEEPS} more sweeps, saw {after}"
        ));
    }
    Ok(())
}

/// #12478: ranking a match-arm seam with many related tests builds owner
/// reach once, not once per test, and still publishes the #12060 credited
/// view (other-function `None`, owner+other `Strong`).
#[test]
fn match_arm_owner_reach_is_computed_once_for_many_related_tests() -> Result<(), String> {
    const EXTRA_TESTS: usize = 48;
    const SORT_REPEATS: usize = 200;
    let mut extras = String::new();
    let mut tests = String::from(
        "#[test] fn reduce_over() { assert_eq!(reduce(3), Reduction::Over(3)); }\n\
         #[test] fn consume_and_reduce() { let _ = consume(3); assert_eq!(reduce(3), Reduction::Over(3)); }\n",
    );
    for i in 0..EXTRA_TESTS {
        extras.push_str(&format!("pub fn extra_{i}() -> u64 {{ {i} }}\n"));
        tests.push_str(&format!(
            "#[test] fn extra_{i}_pin() {{ assert_eq!(extra_{i}(), {i}); }}\n"
        ));
    }
    let prod = format!(
        "#[derive(Debug, PartialEq)]\npub enum Reduction {{ Failure, Over(u64) }}\n\
         pub fn reduce(tokens: u64) -> Reduction {{\n    if tokens > 9 {{ Reduction::Failure }} else {{ Reduction::Over(tokens) }}\n}}\n\
         pub fn consume(tokens: u64) -> bool {{\n    match reduce(tokens) {{\n        Reduction::Failure => false,\n        Reduction::Over(wait) => wait < 5,\n    }}\n}}\n\
         {extras}\
         #[cfg(test)]\nmod tests {{\n    use super::*;\n    {tests}\n}}\n"
    );
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let arm = seams
        .iter()
        .find(|s| s.kind() == SeamKind::MatchArm && s.expression().contains("Over"))
        .ok_or_else(|| "Over arm seam present".to_string())?;
    let context = CompactGripContext::new(&index);
    let owner_fn = context.owner_function(arm.file(), arm.display_line());
    let related = find_related_tests_with_context(arm, &context);
    if related.len() < EXTRA_TESTS + 2 {
        return Err(format!(
            "expected at least {} related tests, found {}",
            EXTRA_TESTS + 2,
            related.len()
        ));
    }

    let mut warmup = related.clone();
    let _ = sort_related_tests_for_seam(arm, &context, owner_fn, &mut warmup);

    CREDITED_OWNER_REACH_BUILDS.with(|count| count.set(0));
    let started = Instant::now();
    for _ in 0..SORT_REPEATS {
        let mut ranked = related.clone();
        let _ = sort_related_tests_for_seam(arm, &context, owner_fn, &mut ranked);
    }
    let elapsed = started.elapsed();
    let builds = CREDITED_OWNER_REACH_BUILDS.with(|count| count.get());
    eprintln!(
        "sort_related_tests_for_seam: related={} repeats={} owner_reach_builds={} elapsed={elapsed:?}",
        related.len(),
        SORT_REPEATS,
        builds
    );
    if builds != SORT_REPEATS {
        return Err(format!(
            "expected one owner_reach per sort ({SORT_REPEATS} sorts, {} related tests), saw {builds}; elapsed {elapsed:?}",
            related.len()
        ));
    }

    let mut ranked = related.clone();
    let ranked_oracles = sort_related_tests_for_seam(arm, &context, owner_fn, &mut ranked);
    let published: Vec<(String, OracleStrength)> = ranked
        .iter()
        .zip(ranked_oracles)
        .map(|((indexed, _reason), oracle)| (indexed.test.name.clone(), oracle.1))
        .collect();
    let strength = |name: &str| {
        published
            .iter()
            .find(|(test, _)| test == name)
            .map(|(_, strength)| strength.clone())
            .ok_or_else(|| format!("{name} related"))
    };
    assert_eq!(
        strength("reduce_over")?,
        OracleStrength::None,
        "other-function"
    );
    assert_eq!(
        strength("consume_and_reduce")?,
        OracleStrength::Strong,
        "owner+other"
    );
    for i in 0..EXTRA_TESTS {
        let name = format!("extra_{i}_pin");
        if let Ok(found) = strength(&name) {
            assert_eq!(found, OracleStrength::None, "{name}");
        }
    }

    let full = evidence_for_seam(arm, &index);
    let compact = compact_evidence_for_seam(arm, &context);
    assert_eq!(
        full.propagate.state, compact.propagate.state,
        "full and compact propagate"
    );
    let full_by_name: Vec<(String, OracleStrength)> = full
        .related_tests
        .iter()
        .map(|grip| (grip.test_name.clone(), grip.oracle_strength.clone()))
        .collect();
    assert_eq!(
        full_by_name
            .iter()
            .find(|(name, _)| name == "reduce_over")
            .map(|(_, strength)| strength),
        Some(&OracleStrength::None),
        "published other-function"
    );
    assert_eq!(
        full_by_name
            .iter()
            .find(|(name, _)| name == "consume_and_reduce")
            .map(|(_, strength)| strength),
        Some(&OracleStrength::Strong),
        "published owner+other"
    );
    Ok(())
}

/// #12053: a repo seam whose one-line arms all hold the same statement
/// decides nothing an exact assertion can see, so it must not read propagated
/// (and so not strongly gripped). Differing arms keep the propagated read.
#[test]
fn identical_inline_arm_predicate_seam_does_not_propagate_but_differing_arms_do()
-> Result<(), String> {
    let propagate_for =
        |ret: &str, expected: &str, branch: &str, tail: &str| -> Result<StageState, String> {
            let prod_src = format!(
                "pub fn pick(x: i32) -> {ret} {{\n    let r;\n    {branch}\n    {tail}\n}}\n"
            );
            let test_src =
                format!("#[test] fn pins_boundary() {{ assert_eq!(pick(5), {expected}); }}\n");
            let files: Vec<(PathBuf, &str)> = vec![
                (PathBuf::from("src/lib.rs"), prod_src.as_str()),
                (PathBuf::from("tests/pick_tests.rs"), test_src.as_str()),
            ];
            let index = index_from_files(&files)?;
            let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
            let predicate = seams
                .iter()
                .find(|s| s.kind() == SeamKind::PredicateBoundary)
                .ok_or_else(|| "predicate seam present".to_string())?;
            Ok(evidence_for_seam(predicate, &index).propagate.state)
        };
    // Identical int arms decide nothing; differing arms do.
    assert_eq!(
        propagate_for("i32", "1", "if x >= 5 { r = 1; } else { r = 1; }", "r + 0")?,
        StageState::Unknown
    );
    assert_eq!(
        propagate_for("i32", "1", "if x >= 5 { r = 1; } else { r = 2; }", "r + 0")?,
        StageState::Yes
    );
    // Equal-length but different string literals still differ (masking must not equate them).
    assert_eq!(
        propagate_for(
            "&'static str",
            "\"yes\"",
            "if x >= 5 { r = \"yes\"; } else { r = \"low\"; }",
            "r"
        )?,
        StageState::Yes
    );
    assert_eq!(
        propagate_for(
            "&'static str",
            "\"yes\"",
            "if x >= 5 { r = \"yes\"; } else { r = \"yes\"; }",
            "r"
        )?,
        StageState::Unknown
    );
    // A nested predicate inside identical outer arms is not decided by the outer one.
    assert_eq!(
        propagate_for(
            "i32",
            "1",
            "if x >= 5 { if x > 7 { r = 1; } else { r = 2; } } else { if x > 7 { r = 1; } else { r = 2; } }",
            "r + 0"
        )?,
        StageState::Yes
    );
    Ok(())
}

/// #5384: a predicate whose arms only run unit-returning calls must not read
/// `strongly_gripped` from unrelated return-value assertions.
#[test]
fn side_effect_only_branch_predicate_seam_is_not_strongly_gripped() -> Result<(), String> {
    let prod_src = "pub fn configure(exrescode: bool) -> i32 {\n    if !exrescode {\n        side_only(1);\n    }\n    42\n}\n";
    let test_src = "#[test] fn pins_result() { assert_eq!(configure(true), 42); }\n";
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), prod_src),
        (PathBuf::from("tests/configure_tests.rs"), test_src),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    assert_eq!(
        predicate.expected_sink(),
        ExpectedSink::SideEffect,
        "side-effect-only branch must bind to the side-effect sink"
    );
    let evidence = evidence_for_seam(predicate, &index);
    assert_eq!(
        evidence.propagate.state,
        StageState::Unknown,
        "return-value propagation must not be credited"
    );
    let class = classify_seam(predicate, &evidence);
    assert_ne!(
        class,
        SeamGripClass::StronglyGripped,
        "unobserved branch side effect must not read strongly_gripped"
    );
    Ok(())
}

#[test]
fn closure_boundary_operand_route_ignores_comment_only_closure_pattern() {
    let owner = FunctionSummary {
            id: crate::domain::SymbolId("src/lib.rs::score".to_string()),
            name: "score".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 5,
            body: "pub fn score(raw_amount: i32, threshold: i32) -> bool {\n    // values.iter().any(|amount| amount >= threshold)\n    let amount = raw_amount + 1;\n    amount >= threshold\n}".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };

    assert!(!boundary_operand_is_closure_derived(&owner, "amount"));
}

#[test]
fn given_boundary_owner_call_when_parameter_field_operands_resolve_then_activation_is_yes()
-> Result<(), String> {
    let prod_src = "pub struct BoundarySide { pub value: i32 } \
                        pub fn equal_boundary(left: BoundarySide, right: BoundarySide) -> bool { \
                            left.value == right.value \
                        }\n";
    let test = (
        "tests/boundary_tests.rs",
        "#[test] fn equal_field_boundary() { \
                 let left = BoundarySide { value: 10 }; \
                 let right = BoundarySide { value: 10 }; \
                 assert!(equal_boundary(left, right)); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/boundary.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/boundary.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    assert_eq!(evidence.activate.state, StageState::Yes);
    assert!(
        evidence
            .activate
            .summary
            .contains("Observed 1 concrete activation value(s)"),
        "parameter field operands must resolve through same-test struct field bindings; got {}",
        evidence.activate.summary
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "10" && fact.context == ValueContext::FunctionArgument),
        "expected resolved struct-field activation value; got {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "field operands with equal observed values must not emit boundary repair debt; got {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

#[test]
fn given_boundary_owner_call_when_parameter_field_operands_are_opaque_then_activation_stays_static_limitation()
-> Result<(), String> {
    let prod_src = "pub struct BoundarySide { pub value: i32 } \
                        pub fn equal_boundary(left: BoundarySide, right: BoundarySide) -> bool { \
                            left.value == right.value \
                        }\n";
    let test = (
        "tests/boundary_tests.rs",
        "#[test] fn equal_field_boundary() { \
                 let left = make_side(10); \
                 let right = make_side(10); \
                 assert!(equal_boundary(left, right)); \
             }\n",
    );
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/boundary.rs"), prod_src),
        (PathBuf::from(test.0), test.1),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/boundary.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    assert_eq!(evidence.activate.state, StageState::Unknown);
    assert!(
        evidence.activate.summary.contains("local or computed"),
        "opaque parameter field operands must remain a named limitation; got {}",
        evidence.activate.summary
    );
    assert!(
        evidence.observed_values.is_empty(),
        "opaque parameter field operands must not invent activation values; got {:?}",
        evidence.observed_values
    );
    assert!(
        evidence.missing_discriminators.is_empty(),
        "opaque parameter field operands must not emit exact candidate discriminator; got {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

fn field_constant_evidence(test_module: &str) -> Result<TestGripEvidence, String> {
    let source = format!(
        r#"
const SUPPORTED_VERSION: u32 = 1;
const SUPPORTED_VERSION_COPY: u32 = 1;

pub struct File {{
    pub body_model_version: u32,
    pub other_version: u32,
}}

pub fn lower(file: &File) -> bool {{
    file.body_model_version == SUPPORTED_VERSION
}}

{test_module}
"#,
    );
    let path = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[(path.clone(), source.as_str())])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let predicate = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::PredicateBoundary
                && seam
                    .expression()
                    .contains("body_model_version == SUPPORTED_VERSION")
        })
        .ok_or_else(|| "field-constant predicate seam present".to_string())?;
    Ok(evidence_for_seam(predicate, &index))
}

#[test]
fn given_direct_field_assignments_from_named_constant_boundaries_then_values_are_observed()
-> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn build_file() -> File {
        File { body_model_version: 99, other_version: 99 }
    }

    #[test]
    fn boundary_versions() {
        let mut equal = build_file();
        equal.body_model_version = SUPPORTED_VERSION;
        assert!(lower(&equal));

        let mut below = build_file();
        below.body_model_version = SUPPORTED_VERSION - 1;
        assert!(!lower(&below));

        let mut above = build_file();
        above.body_model_version = SUPPORTED_VERSION + 1;
        assert!(!lower(&above));
    }
}
"#,
    )?;
    let values: BTreeSet<&str> = evidence
        .observed_values
        .iter()
        .map(|fact| fact.value.as_str())
        .collect();
    for expected in ["SUPPORTED_VERSION", "0", "2"] {
        if !values.contains(expected) {
            return Err(format!(
                "expected direct field-assignment value {expected}; got {:?}",
                evidence.observed_values
            ));
        }
    }
    if !evidence.missing_discriminators.is_empty() {
        return Err(format!(
            "the exact named-constant boundary must close; got {:?}",
            evidence.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn given_other_object_or_field_assignments_then_boundary_value_is_not_credited()
-> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_targets() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        let mut other = File { body_model_version: 0, other_version: 0 };
        other.body_model_version = SUPPORTED_VERSION;
        file.other_version = SUPPORTED_VERSION;
        assert!(!lower(&file));
    }
}
"#,
    )?;
    if evidence
        .observed_values
        .iter()
        .any(|fact| fact.value == "SUPPORTED_VERSION")
    {
        return Err(format!(
            "other objects or fields must not satisfy this seam: {:?}",
            evidence.observed_values
        ));
    }
    Ok(())
}

#[test]
fn given_similarly_named_constant_then_equality_boundary_stays_missing() -> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_constant() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        file.body_model_version = SUPPORTED_VERSION_COPY;
        assert!(lower(&file));
    }
}
"#,
    )?;
    if !evidence
        .observed_values
        .iter()
        .any(|fact| fact.value == "SUPPORTED_VERSION_COPY")
    {
        return Err(format!(
            "the exact assigned constant should remain visible: {:?}",
            evidence.observed_values
        ));
    }
    if evidence.missing_discriminators.is_empty() {
        return Err("a similarly named constant must not satisfy SUPPORTED_VERSION".to_string());
    }
    Ok(())
}

#[test]
fn given_assignment_only_in_unrelated_helper_or_test_then_value_is_not_credited()
-> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn assign_supported(file: &mut File) {
        file.body_model_version = SUPPORTED_VERSION;
    }

    #[test]
    fn unrelated_assignment() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        assign_supported(&mut file);
    }

    #[test]
    fn related_without_direct_assignment() {
        let file = File { body_model_version: 0, other_version: 0 };
        assert!(!lower(&file));
    }
}
"#,
    )?;
    if evidence
        .observed_values
        .iter()
        .any(|fact| fact.value == "SUPPORTED_VERSION")
    {
        return Err(format!(
            "helper or unrelated-test assignments must not cross test scope: {:?}",
            evidence.observed_values
        ));
    }
    Ok(())
}

#[test]
fn given_direct_field_assignment_with_opaque_rhs_then_names_field_assignment_limitation()
-> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn unknown_version() -> u32 { 1 }

    #[test]
    fn opaque_assignment() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        file.body_model_version = unknown_version();
        assert!(lower(&file));
    }
}
"#,
    )?;
    if !evidence
        .activate
        .summary
        .contains("Field assignment value is unresolved")
    {
        return Err(format!(
            "opaque direct assignment must name its limitation: {}",
            evidence.activate.summary
        ));
    }
    if !evidence.missing_discriminators.is_empty() {
        return Err(format!(
            "unsupported field assignment must not emit an ineffective repair: {:?}",
            evidence.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn given_control_flow_nested_field_assignment_then_boundary_value_is_not_credited()
-> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn runtime_flag() -> bool { true }

    #[test]
    fn conditional_assignment() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        if runtime_flag() {
            file.body_model_version = SUPPORTED_VERSION;
        }
        assert!(lower(&file));
    }
}
"#,
    )?;
    if evidence
        .observed_values
        .iter()
        .any(|fact| fact.value == "SUPPORTED_VERSION")
    {
        return Err(format!(
            "control-flow-nested field assignment must not be unconditional evidence: {:?}",
            evidence.observed_values
        ));
    }
    if !evidence
        .activate
        .summary
        .contains("Field assignment value is unresolved")
    {
        return Err(format!(
            "conditional direct assignment must name its limitation: {}",
            evidence.activate.summary
        ));
    }
    Ok(())
}

#[test]
fn given_mutable_borrow_after_field_assignment_then_stale_value_is_not_credited()
-> Result<(), String> {
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn mutate(file: &mut File) {
        file.body_model_version = 0;
    }

    #[test]
    fn assignment_then_mutation() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        file.body_model_version = SUPPORTED_VERSION;
        mutate(&mut file);
        assert!(lower(&file));
    }
}
"#,
    )?;
    if evidence
        .observed_values
        .iter()
        .any(|fact| fact.value == "SUPPORTED_VERSION")
    {
        return Err(format!(
            "field value must be invalidated by a later mutable borrow: {:?}",
            evidence.observed_values
        ));
    }
    if !evidence
        .activate
        .summary
        .contains("Field assignment value is unresolved")
    {
        return Err(format!(
            "mutable-alias invalidation must name its limitation: {}",
            evidence.activate.summary
        ));
    }
    Ok(())
}

#[test]
fn given_mutable_borrow_before_field_assignment_then_later_value_is_credited() -> Result<(), String>
{
    let evidence = field_constant_evidence(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn mutate(file: &mut File) {
        file.body_model_version = 0;
    }

    #[test]
    fn mutation_then_assignment() {
        let mut file = File { body_model_version: 0, other_version: 0 };
        mutate(&mut file);
        file.body_model_version = SUPPORTED_VERSION;
        assert!(lower(&file));
    }
}
"#,
    )?;
    if !evidence
        .observed_values
        .iter()
        .any(|fact| fact.value == "SUPPORTED_VERSION")
    {
        return Err(format!(
            "a later exact assignment must supersede an earlier mutable borrow: {:?}",
            evidence.observed_values
        ));
    }
    if !evidence.missing_discriminators.is_empty() {
        return Err(format!(
            "the later exact assignment should satisfy the equality boundary: {:?}",
            evidence.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn iterator_boundary_operand_route_only_matches_iterator_loop_bindings() {
    for source in [
        "for (idx, value) in values.iter().enumerate() {",
        "for item in values.iter() {",
        "for item in values.iter_mut() {",
        "for item in values.into_iter() {",
        "for key in values.keys() {",
        "for value in values.values() {",
        "if ready { for idx in values.iter() {",
    ] {
        let operand = if source.contains("idx") {
            "idx"
        } else if source.contains("key") {
            "key"
        } else if source.contains("value in") {
            "value"
        } else {
            "item"
        };
        assert!(
            loop_binds_operand_from_iterator(source, operand),
            "iterator loop should bind {operand}: {source}"
        );
    }

    for (source, operand) in [
        ("let idx = offset + 1;", "idx"),
        ("for idx in 0..values.len() {", "idx"),
        ("for (idx, value) in values.iter().enumerate() {", "offset"),
        ("perform idx boundary checks", "idx"),
    ] {
        assert!(
            !loop_binds_operand_from_iterator(source, operand),
            "non-iterator or unbound operand must not match: {source}"
        );
    }

    assert!(is_boundary_operand_identifier("idx"));
    assert!(is_boundary_operand_identifier("_idx2"));
    assert!(!is_boundary_operand_identifier("idx + 1"));
    assert!(!is_boundary_operand_identifier("100"));
}

#[test]
fn given_same_file_const_when_owner_call_uses_identifier_then_observed_value_is_resolved()
-> Result<(), String> {
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "const THRESHOLD: i32 = 100;\n\
             #[test] fn at_threshold() { \
                 assert_eq!(discounted_total(THRESHOLD, THRESHOLD), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "100"),
        "const-resolved 100 must appear; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_table_driven_cases_when_owner_call_uses_row_values_then_each_case_value_is_recorded()
-> Result<(), String> {
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn table() { \
                 for (amount, threshold, expected) in [(50, 100, 50), (100, 100, 90)] { \
                     assert_eq!(discounted_total(amount, threshold), expected); \
                 } \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "50"),
        "table row value 50 must appear; got {values:?}"
    );
    assert!(
        values.iter().any(|v| v == "100"),
        "table row value 100 must appear; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_option_result_constructor_when_owner_call_uses_shape_then_inner_value_is_recorded()
-> Result<(), String> {
    // Owner takes a wrapped value; test calls with Some(literal).
    // Resolver should peel one level and emit the inner literal.
    let prod_src = "pub fn process(value: Option<i32>, threshold: i32) -> i32 \
                        { match value { Some(v) if v >= threshold => v - 10, _ => 0 } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_boundary() { \
                 assert_eq!(process(Some(100), 100), 90); \
             }\n",
    );
    // The seam in this case is the predicate inside `process`.
    let mut files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/pricing.rs"), prod_src)];
    files.push((PathBuf::from(test.0), test.1));
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let values: Vec<String> = evidence
        .observed_values
        .iter()
        .map(|v| v.value.clone())
        .collect();
    assert!(
        values.iter().any(|v| v == "100"),
        "Some(100) must unwrap and contribute 100; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_builder_methods_matching_parameter_tokens_then_observed_values_are_recorded()
-> Result<(), String> {
    // The seam's required-discriminator description carries the
    // identifiers `amount` and `discount_threshold`. A test that
    // builds a value via `.amount(100).discount_threshold(100)`
    // should have those literals counted as observed via the
    // BuilderMethod context. Owner name unused inside the builder
    // call — the test references the owner directly elsewhere so
    // it qualifies as related.
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 \
                        { if amount >= discount_threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_builder() { \
                 let q = Quote::new().amount(100).discount_threshold(100).build(); \
                 assert_eq!(discounted_total(q.amount, q.discount_threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    // `amount` and `discount_threshold` are seam-discriminator
    // tokens, so the builder method facts should land.
    assert!(
        values.iter().filter(|v| v.as_str() == "100").count() >= 1,
        "builder method 100 must be recorded; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_fixture_factory_override_methods_matching_seam_tokens_then_values_are_recorded()
-> Result<(), String> {
    // Fixture factories often use explicit override method names
    // like `with_amount`. These should count when the wrapped
    // method token aligns with the changed seam.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_fixture_override() { \
                 let q = QuoteFixture::default().with_amount(100).with_threshold(100).build(); \
                 assert_eq!(discounted_total(q.amount, q.threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().filter(|v| v.as_str() == "100").count() >= 1,
        "fixture override 100 must be recorded; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_same_test_struct_literal_fields_when_owner_call_uses_projection_then_values_are_recorded()
-> Result<(), String> {
    // Same-test struct literals are a syntactic fixture shape:
    // the field values are explicit in the test body and the owner
    // call passes those field projections directly.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_struct_literal() { \
                 let case = DiscountCase { amount: 100, threshold: 100 }; \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "100"),
        "same-test struct literal field value 100 must be recorded; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_same_line_struct_literal_after_owner_call_then_projection_values_stay_unresolved()
-> Result<(), String> {
    // Call facts preserve only the line and full text, so
    // same-line ordering must stay conservative. A literal that
    // appears after the owner call cannot explain that call's
    // field projections.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_same_line_late_literal() { \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90); \
                 let case = DiscountCase { amount: 100, threshold: 100 }; \
                 let _ = case; \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "same-line literals introduced after the owner call must not produce fake values; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_struct_literal_shadowed_after_owner_call_then_values_are_recorded() -> Result<(), String> {
    // Source order matters for the fixture shape: a later shadow
    // should not erase a direct owner call that already used the
    // same-test literal field projection.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test]\nfn via_later_shadowed_fixture() {\n    \
                 let case = DiscountCase { amount: 100, threshold: 100 };\n    \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90);\n    \
                 let case = make_discount_case();\n    \
                 let _ = case;\n\
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "100"),
        "later-shadowed struct literal field value 100 must still be recorded for the earlier owner call; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_struct_literal_after_owner_call_then_projection_values_stay_unresolved()
-> Result<(), String> {
    // A later literal cannot explain a field projection that reached
    // the owner before the literal binding existed.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test]\nfn via_late_literal_fixture() {\n    \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90);\n    \
                 let case = DiscountCase { amount: 100, threshold: 100 };\n    \
                 let _ = case;\n\
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "literal struct fields introduced after the owner call must not produce fake values; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_struct_literal_field_mutated_before_owner_call_then_values_stay_unresolved()
-> Result<(), String> {
    // A mutation before the owner call makes the original literal
    // field stale for activation-value evidence.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test]\nfn via_mutated_fixture() {\n    \
                 let case = DiscountCase { amount: 100, threshold: 100 };\n    \
                 case.amount = make_amount();\n    \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90);\n\
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "mutated struct literal fields must not reuse stale literal values; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_struct_literal_field_mutated_after_owner_call_then_values_are_recorded()
-> Result<(), String> {
    // A mutation after the owner call should not erase the literal
    // value observed by the earlier owner call.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test]\nfn via_later_mutated_fixture() {\n    \
                 let case = DiscountCase { amount: 100, threshold: 100 };\n    \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90);\n    \
                 case.amount = make_amount();\n\
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "100"),
        "later-mutated struct literal field value 100 must still be recorded for the earlier owner call; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_helper_built_struct_when_owner_call_uses_projection_then_values_stay_unresolved()
-> Result<(), String> {
    // Do not infer through helper-returned fixtures. Without the
    // literal struct body in the same test, `case.amount` remains
    // an opaque activation value and should stay a named static
    // limitation instead of becoming user test debt.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_helper_fixture() { \
                 let case = make_discount_case(); \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "helper-built struct projections must not produce fake values; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_shadowed_struct_literal_when_owner_call_uses_projection_then_values_stay_unresolved()
-> Result<(), String> {
    // A same-test literal stops being a safe activation value once
    // the binding is shadowed before the owner call. The resolver
    // deliberately avoids reusing stale literal fields after the
    // shadowing line.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_shadowed_fixture() { \
                 let case = DiscountCase { amount: 100, threshold: 100 }; \
                 let case = make_discount_case(); \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "shadowed struct projections must not reuse stale literal fields; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_fixture_parameter_and_later_same_name_struct_literal_then_values_stay_unresolved()
-> Result<(), String> {
    // A fixture/rstest parameter is runtime-provided. A later
    // same-name literal in the same body cannot safely explain the
    // earlier owner-call field projection.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[rstest] fn via_fixture_param(case: DiscountCase) { \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90); \
                 let case = DiscountCase { amount: 100, threshold: 100 }; \
                 let _ = case; \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "fixture parameter projections must not resolve from later literals; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_for_loop_shadowing_struct_literal_then_values_stay_unresolved() -> Result<(), String> {
    // The whole-test literal map cannot safely explain a projection
    // when a later loop binder reuses the same identifier.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_shadowing_loop() { \
                 let case = DiscountCase { amount: 100, threshold: 100 }; \
                 for case in helper_cases() { \
                     assert_eq!(discounted_total(case.amount, case.threshold), 90); \
                 } \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "loop-shadowed struct projections must not reuse stale literal fields; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_let_pattern_shadowing_struct_literal_then_values_stay_unresolved() -> Result<(), String> {
    // Non-simple let patterns can bind a fresh value under the same
    // name. Without source-order scope, that remains a limitation.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_shadowing_let_pattern() { \
                 let case = DiscountCase { amount: 100, threshold: 100 }; \
                 let Some(case) = make_discount_case() else { return; }; \
                 assert_eq!(discounted_total(case.amount, case.threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.is_empty(),
        "let-pattern-shadowed projections must not reuse stale literal fields; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_builder_method_with_unrelated_name_then_value_is_not_counted_for_seam_activation()
-> Result<(), String> {
    // `.with_seed(42)` is a builder method whose name does NOT
    // align with any seam token. The value 42 must NOT appear
    // among observed values for this seam, even though the test
    // directly calls the owner.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn via_unrelated_builder() { \
                 let _q = Foo::new().with_seed(42).build(); \
                 assert_eq!(discounted_total(50, 100), 50); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        !values.iter().any(|v| v == "42"),
        "unrelated builder literal 42 must NOT count; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_unrelated_string_literal_mentions_value_when_extracting_values_then_no_observed_discriminator_is_recorded()
-> Result<(), String> {
    // String literal in the body mentions `100` and `threshold`
    // but the call site uses an unresolved identifier. v2 must
    // not pull literals out of strings.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn string_only() { \
                 let _doc = \"threshold = 100\"; \
                 let unresolved = make_amount(); \
                 assert_eq!(discounted_total(unresolved, unresolved), 0); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        !values.iter().any(|v| v == "100"),
        "string literal 100 must NOT be observed; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_shared_fixture_module_constant_when_extracting_v2_values_then_no_cross_file_value_is_resolved()
-> Result<(), String> {
    // Strict syntactic scope: cross-file constants must NOT
    // resolve. The const lives in tests/common/mod.rs; the test
    // lives in tests/pricing_tests.rs. v2 is single-file scope -
    // cross-file resolution is a future item and must not creep
    // in via "helpful" expansion.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let common = (
        "tests/common/mod.rs",
        "pub const SHARED_THRESHOLD: i32 = 100;\n",
    );
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn cross_file() { \
                 assert_eq!(discounted_total(SHARED_THRESHOLD, SHARED_THRESHOLD), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test, common])?;
    assert!(
        !values.iter().any(|v| v == "100"),
        "cross-file SHARED_THRESHOLD = 100 must NOT resolve in v2; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_let_binding_shadowed_by_comment_when_extracting_then_real_binding_wins()
-> Result<(), String> {
    // Mirrors #310's comment-stripping defense: a `// let amount = 999;`
    // comment must NOT shadow the real `let amount = 100;` binding.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn at_threshold() { \
                 // let amount = 999; let threshold = 999;\n\
                 let amount = 100; let threshold = 100; \
                 assert_eq!(discounted_total(amount, threshold), 90); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    assert!(
        values.iter().any(|v| v == "100"),
        "real let binding 100 must be observed; got {values:?}"
    );
    assert!(
        !values.iter().any(|v| v == "999"),
        "commented-out let binding 999 must NOT be observed; got {values:?}"
    );
    Ok(())
}

#[test]
fn given_unresolved_identifier_arg_when_extracting_values_then_no_observed_value_is_recorded()
-> Result<(), String> {
    // Identifier resolved through a helper call (no `let` binding,
    // no const, no rstest case, no table row, no Some wrapper).
    // Must stay opaque — the previous behavior is preserved for
    // the unresolved case.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                        { if amount >= threshold { amount - 10 } else { amount } }\n";
    let test = (
        "tests/pricing_tests.rs",
        "#[test] fn opaque() { \
                 let amount = make_amount(); \
                 let threshold = make_threshold(); \
                 assert_eq!(discounted_total(amount, threshold), 0); \
             }\n",
    );
    let values = observed_values_for(prod_src, &[test])?;
    // The let RHS isn't a literal, so the binding shouldn't
    // resolve. observed_values for these args should stay empty.
    assert!(
        values.is_empty()
            || values
                .iter()
                .all(|v| !matches!(v.as_str(), "100" | "0" | "make_amount")),
        "opaque args must not produce a fake observed value; got {values:?}"
    );
    Ok(())
}

#[test]
fn same_file_test_helper_call_counts_as_owner_call_evidence() {
    let file = PathBuf::from("src/pricing.rs");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![FunctionSummary {
                id: crate::domain::SymbolId("src/pricing.rs::discounted_total".to_string()),
                name: "discounted_total".to_string(),
                file: file.clone(),
                start_line: 1,
                end_line: 5,
                body: "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }".into(),
                calls: crate::analysis::facts::SharedFactSlice::empty(),
                returns: Vec::new(),
                literals: crate::analysis::facts::SharedFactSlice::empty(),
                source_role: FunctionSourceRole::Production,
                attrs: crate::analysis::facts::SharedFactSlice::empty(),
                impl_attrs: Vec::new(),
                nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                item: Default::default(),
                impl_context: Default::default(),
            }, FunctionSummary {
                id: crate::domain::SymbolId("src/pricing.rs::case_at_threshold".to_string()),
                name: "case_at_threshold".to_string(),
                file: file.clone(),
                start_line: 10,
                end_line: 12,
                body: "fn case_at_threshold() -> i32 { discounted_total(100, 100) }".into(),
                calls: vec![CallFact {
                    line: 11,
                    name: "discounted_total".to_string(),
                    text: "discounted_total(100, 100)".to_string().into(),
                }].into(),
                returns: Vec::new(),
                literals: crate::analysis::facts::SharedFactSlice::empty(),
                source_role: FunctionSourceRole::Production,
                attrs: crate::analysis::facts::SharedFactSlice::empty(),
                impl_attrs: Vec::new(),
                nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                item: Default::default(),
                impl_context: Default::default(),
            }],
            tests: vec![TestSummary {
                name: "unit_test_uses_same_file_helper".to_string(),
                file: file.clone(),
                start_line: 20,
                end_line: 23,
                body: "#[test] fn unit_test_uses_same_file_helper() { assert_eq!(case_at_threshold(), 90); }".into(),
                calls: vec![CallFact {
                    line: 21,
                    name: "case_at_threshold".to_string(),
                    text: "case_at_threshold()".to_string().into(),
                }].into(),
                assertions: vec![OracleFact {
                    line: 21,
                    kind: OracleKind::ExactValue,
                    strength: OracleStrength::Strong,
                    text: "assert_eq!(case_at_threshold(), 90)".to_string(),
                    observed_tokens: Vec::new(),
                    ok_value_observed: None,
                }],
                literals: crate::analysis::facts::SharedFactSlice::empty(),
                attrs: crate::analysis::facts::SharedFactSlice::empty(),
                nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                generated: None,
            }],
            ..Default::default()
        });

    let context = CompactGripContext::new(&index);

    assert!(
        context.tests[0]
            .helper_owner_call_names
            .contains("discounted_total"),
        "same-file helper call must prove the production owner call"
    );
    assert_eq!(
        context
            .tests_by_helper_owner_call_name
            .get("discounted_total")
            .cloned()
            .unwrap_or_default(),
        vec![0]
    );
}

// RIPR-SPEC-0103 fixture 5: parity table for oracle_kind_matches_seam_kind.
// ErrorVariant accepts ExactErrorVariant and, since #3731, GuardedResultMatch
// (whose exact-variant comparison happens in oracle_discriminates_seam);
// it rejects all value/mock oracles.
// Value seams accept ExactValue/WholeObjectEquality/Snapshot/RelationalCheck
// (and, since #3731, ReturnValue also accepts GuardedResultMatch).
// SideEffect/CallPresence accept ONLY MockExpectation.
#[test]
fn oracle_kind_matches_seam_kind_error_variant_accepts_exact_and_guarded_result() {
    use crate::domain::OracleKind;
    // ErrorVariant + ExactErrorVariant → true
    assert!(
        oracle_kind_matches_seam_kind(SeamKind::ErrorVariant, &OracleKind::ExactErrorVariant),
        "ErrorVariant must accept ExactErrorVariant"
    );
    // #3731: ErrorVariant + GuardedResultMatch → true (discrimination is
    // variant-gated in oracle_discriminates_seam)
    assert!(
        oracle_kind_matches_seam_kind(SeamKind::ErrorVariant, &OracleKind::GuardedResultMatch),
        "ErrorVariant must accept GuardedResultMatch"
    );
    // ErrorVariant rejects all other kinds
    for rejected in [
        OracleKind::ExactValue,
        OracleKind::WholeObjectEquality,
        OracleKind::Snapshot,
        OracleKind::RelationalCheck,
        OracleKind::MockExpectation,
        OracleKind::BroadError,
        OracleKind::SmokeOnly,
    ] {
        assert!(
            !oracle_kind_matches_seam_kind(SeamKind::ErrorVariant, &rejected),
            "ErrorVariant must reject {rejected:?}"
        );
    }
}

// #3731: a guarded Result match kind-matches return-value and error seams.
#[test]
fn oracle_kind_matches_seam_kind_guarded_result_matches_result_defined_seams() {
    use crate::domain::OracleKind;
    assert!(
        oracle_kind_matches_seam_kind(SeamKind::ReturnValue, &OracleKind::GuardedResultMatch),
        "ReturnValue must accept GuardedResultMatch"
    );
    assert!(
        oracle_kind_matches_seam_kind(SeamKind::ErrorVariant, &OracleKind::GuardedResultMatch),
        "ErrorVariant must accept GuardedResultMatch"
    );
    for other_seam in [
        SeamKind::PredicateBoundary,
        SeamKind::MatchArm,
        SeamKind::FieldConstruction,
        SeamKind::SideEffect,
        SeamKind::CallPresence,
    ] {
        assert!(
            !oracle_kind_matches_seam_kind(other_seam, &OracleKind::GuardedResultMatch),
            "{other_seam:?} must reject GuardedResultMatch"
        );
    }
}

// #3731: guarded-match discrimination on repo seams — the exact pin credits,
// a sibling or type-only pin does not, and a return-value seam without an
// Err-construction change credits through the kind match.
#[test]
fn guarded_result_match_discrimination_follows_the_exact_variant() -> Result<(), String> {
    use crate::analysis::facts::OracleFact;
    use crate::analysis::seams::RequiredDiscriminator;
    use crate::domain::OracleStrength;

    fn guarded_oracle(text: &str, strength: OracleStrength) -> OracleFact {
        OracleFact {
            line: 3,
            text: text.to_string(),
            kind: OracleKind::GuardedResultMatch,
            strength,
            observed_tokens: crate::analysis::rust_index::extract_identifier_tokens(text),
            ok_value_observed: Some(true),
        }
    }

    fn error_seam_with(variant: &str, expression: &str) -> RepoSeam {
        RepoSeam::new(
            std::path::PathBuf::from("src/lib.rs"),
            "src/lib.rs::parse",
            SeamKind::ErrorVariant,
            7,
            14,
            expression.to_string(),
            RequiredDiscriminator::ErrorVariant {
                variant: variant.to_string(),
            },
            ExpectedSink::ErrorChannel,
        )
    }

    // Matching pin credits discrimination.
    let seam = error_seam_with(
        "ParseError::InvalidData",
        "return Err(ParseError::InvalidData);",
    );
    let matching = guarded_oracle(
        "match parse(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
        OracleStrength::Strong,
    );
    assert!(
        oracle_discriminates_seam(&seam, &matching),
        "the exact-variant guarded pin must discriminate: {}",
        matching.text
    );
    // Sibling pin does not.
    let sibling = guarded_oracle(
        "match parse(..) { Ok(..) => .., Err(..) => ParseError::UnexpectedEof }",
        OracleStrength::Strong,
    );
    assert!(
        !oracle_discriminates_seam(&seam, &sibling),
        "a sibling-variant guarded pin must not discriminate: {}",
        sibling.text
    );
    // Type-only (medium) pin does not.
    let type_only = guarded_oracle(
        "match parse(..) { Ok(..) => .., Err(..) => .downcast_ref::<ParseError> }",
        OracleStrength::Medium,
    );
    assert!(
        !oracle_discriminates_seam(&seam, &type_only),
        "a type-only guarded pin must not discriminate an exact-variant seam: {}",
        type_only.text
    );
    // Routing form with the exact pin credits.
    let routing = guarded_oracle(
        "match parse(..) { Err(..) => ParseError::InvalidData, _ => .. }",
        OracleStrength::Strong,
    );
    assert!(
        oracle_discriminates_seam(&seam, &routing),
        "the routing form's exact pin must discriminate: {}",
        routing.text
    );
    Ok(())
}

// #6695: an `ok_or(Type::Variant)?` seam reads its variant through the
// shared `changed_error_variant` owner in repo mode too. The exact pin
// discriminates; a sibling pin of the same enum does not, on both the
// error-variant and the return-value comparison.
#[test]
fn ok_or_question_mark_seam_discriminates_only_the_returned_variant() {
    use crate::analysis::facts::OracleFact;
    use crate::domain::OracleStrength;

    // Production-shaped tail seam text (syntax/ra.rs builds ErrorPath seams
    // from `return` and tail expressions).
    const LINE: &str = "slot.ok_or_else(|| CodeError::NotDigit)?";

    fn oracle(kind: OracleKind, text: &str) -> OracleFact {
        OracleFact {
            line: 3,
            text: text.to_string(),
            kind,
            strength: OracleStrength::Strong,
            observed_tokens: crate::analysis::rust_index::extract_identifier_tokens(text),
            ok_value_observed: Some(true),
        }
    }

    fn seam(kind: SeamKind, discriminator: RequiredDiscriminator) -> RepoSeam {
        let sink = if kind == SeamKind::ErrorVariant {
            ExpectedSink::ErrorChannel
        } else {
            ExpectedSink::ReturnValue
        };
        RepoSeam::new(
            std::path::PathBuf::from("src/lib.rs"),
            "src/lib.rs::parse_code",
            kind,
            7,
            14,
            LINE.to_string(),
            discriminator,
            sink,
        )
    }

    let error_seam = seam(
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: crate::analysis::classify::changed_error_variant(LINE)
                .unwrap_or_else(|| LINE.to_string()),
        },
    );
    let exact_guarded = oracle(
        OracleKind::GuardedResultMatch,
        "match parse_code(..) { Ok(..) => .., Err(..) => CodeError::NotDigit }",
    );
    let sibling_guarded = oracle(
        OracleKind::GuardedResultMatch,
        "match parse_code(..) { Ok(..) => .., Err(..) => CodeError::TooLong }",
    );
    assert!(oracle_discriminates_seam(&error_seam, &exact_guarded));
    assert!(!oracle_discriminates_seam(&error_seam, &sibling_guarded));
    assert!(oracle_discriminates_seam(
        &error_seam,
        &oracle(
            OracleKind::ExactErrorVariant,
            "assert_eq!(err, CodeError::NotDigit)"
        )
    ));
    assert!(!oracle_discriminates_seam(
        &error_seam,
        &oracle(
            OracleKind::ExactErrorVariant,
            "assert_eq!(err, CodeError::TooLong)"
        )
    ));

    // Return-value comparison: before the shared owner, an `ok_or` seam read
    // as a success-payload change, so any observing guarded match credited
    // it, sibling pin included.
    let return_seam = seam(
        SeamKind::ReturnValue,
        RequiredDiscriminator::ReturnValue {
            description: LINE.to_string(),
        },
    );
    assert!(oracle_discriminates_seam(&return_seam, &exact_guarded));
    assert!(
        !oracle_discriminates_seam(&return_seam, &sibling_guarded),
        "a sibling-variant guard must not discriminate the ok_or variant"
    );
}

#[test]
fn guarded_result_match_on_return_value_seam_compares_the_changed_variant() -> Result<(), String> {
    use crate::analysis::facts::OracleFact;
    use crate::domain::OracleStrength;

    fn guarded_oracle(text: &str) -> OracleFact {
        OracleFact {
            line: 3,
            text: text.to_string(),
            kind: OracleKind::GuardedResultMatch,
            strength: OracleStrength::Strong,
            observed_tokens: crate::analysis::rust_index::extract_identifier_tokens(text),
            ok_value_observed: Some(true),
        }
    }

    fn return_seam(expression: &str) -> RepoSeam {
        RepoSeam::new(
            std::path::PathBuf::from("src/lib.rs"),
            "src/lib.rs::parse",
            SeamKind::ReturnValue,
            7,
            14,
            expression.to_string(),
            RequiredDiscriminator::ReturnValue {
                description: expression.to_string(),
            },
            ExpectedSink::ReturnValue,
        )
    }

    // A return-value seam whose changed expression constructs an exact
    // variant: the guarded pin must name it exactly.
    let variant_seam = return_seam("return Err(ParseError::InvalidData);");
    assert!(oracle_discriminates_seam(
        &variant_seam,
        &guarded_oracle("match parse(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }")
    ));
    assert!(
        !oracle_discriminates_seam(
            &variant_seam,
            &guarded_oracle(
                "match parse(..) { Ok(..) => .., Err(..) => ParseError::UnexpectedEof }"
            )
        ),
        "a sibling-variant guard must not discriminate the changed variant"
    );
    // Without an Err-construction change, the kind match is the
    // discriminator (same rule as the reveal-side `is_none_or` gate).
    let plain_seam = return_seam("value + 1");
    assert!(oracle_discriminates_seam(
        &plain_seam,
        &guarded_oracle("match parse(..) { Ok(..) => .., Err(..) => ParseError::UnexpectedEof }")
    ));
    Ok(())
}

// RIPR-SPEC-0175 observation authority: a return-value seam whose changed
// value is the SUCCESS payload is discriminated only when the guarded
// oracle reports an observing Ok arm — the routing form (no Ok arm) and a
// payload-ignoring `Ok(_) => ..` arm never observe a changed Ok value, so
// they stop discriminating (fail closed, under-credit). Error-side
// comparisons (an ErrorVariant seam, and a ReturnValue seam on an exact Err
// construction) are unchanged.
#[test]
fn guarded_result_match_on_success_payload_return_value_seam_requires_ok_observation()
-> Result<(), String> {
    use crate::analysis::facts::OracleFact;
    use crate::domain::OracleStrength;

    fn guarded_oracle(text: &str, ok_value_observed: Option<bool>) -> OracleFact {
        OracleFact {
            line: 3,
            text: text.to_string(),
            kind: OracleKind::GuardedResultMatch,
            strength: OracleStrength::Strong,
            observed_tokens: crate::analysis::rust_index::extract_identifier_tokens(text),
            ok_value_observed,
        }
    }

    fn return_seam(expression: &str) -> RepoSeam {
        RepoSeam::new(
            std::path::PathBuf::from("src/lib.rs"),
            "src/lib.rs::parse",
            SeamKind::ReturnValue,
            7,
            14,
            expression.to_string(),
            RequiredDiscriminator::ReturnValue {
                description: expression.to_string(),
            },
            ExpectedSink::ReturnValue,
        )
    }

    let seam = return_seam("value + 1");
    let routing_form = "match parse(..) { Err(..) => ParseError::InvalidData, _ => .. }";
    let payload_ignoring = "match parse(..) { Ok(..) => .., Err(..) => ParseError::UnexpectedEof }";
    assert!(
        !oracle_discriminates_seam(&seam, &guarded_oracle(routing_form, Some(false))),
        "a routing form never observes the changed success value"
    );
    assert!(
        !oracle_discriminates_seam(&seam, &guarded_oracle(payload_ignoring, Some(false))),
        "an Ok arm that ignores the payload never discriminates it"
    );
    assert!(
        !oracle_discriminates_seam(&seam, &guarded_oracle(payload_ignoring, None)),
        "a missing observation decision fails closed"
    );
    assert!(
        oracle_discriminates_seam(&seam, &guarded_oracle(payload_ignoring, Some(true))),
        "an observing Ok arm discriminates the success payload"
    );
    // The error side is unchanged: a ReturnValue seam on an exact Err
    // construction keeps the pin comparison regardless of the Ok arm.
    let err_seam = return_seam("return Err(ParseError::InvalidData);");
    assert!(oracle_discriminates_seam(
        &err_seam,
        &guarded_oracle(routing_form, Some(false))
    ));
    Ok(())
}

// #3731 review round 4: repo discrimination requires CALLEE identity — a
// guarded match whose scrutinee calls a different function observes someone
// else's result, so it never discriminates the seam even when it pins the
// exact same variant.
#[test]
fn wrong_callee_guarded_oracle_does_not_discriminate_the_seam() -> Result<(), String> {
    use crate::analysis::facts::OracleFact;
    use crate::analysis::seams::RequiredDiscriminator;
    use crate::domain::OracleStrength;

    fn guarded_oracle(text: &str) -> OracleFact {
        OracleFact {
            line: 3,
            text: text.to_string(),
            kind: OracleKind::GuardedResultMatch,
            strength: OracleStrength::Strong,
            observed_tokens: crate::analysis::rust_index::extract_identifier_tokens(text),
            ok_value_observed: Some(true),
        }
    }

    let seam = RepoSeam::new(
        std::path::PathBuf::from("src/lib.rs"),
        "src/lib.rs::expect_response",
        SeamKind::ErrorVariant,
        7,
        14,
        "return Err(ParseError::InvalidData);".to_string(),
        RequiredDiscriminator::ErrorVariant {
            variant: "ParseError::InvalidData".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );

    // Wrong callee, exact same variant pin: no discrimination credit.
    let wrong_callee = guarded_oracle(
        "match other_callee(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
    );
    assert!(
        !oracle_discriminates_seam(&seam, &wrong_callee),
        "a guarded match over a different callee must not discriminate the seam: {}",
        wrong_callee.text
    );

    // Positive control: the same pin over the seam's own callee credits.
    let own_callee = guarded_oracle(
        "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
    );
    assert!(
        oracle_discriminates_seam(&seam, &own_callee),
        "the seam's own callee with the exact pin must discriminate: {}",
        own_callee.text
    );

    // A qualified scrutinee sharing the owner's terminal name does NOT
    // bind the seam (F20): repo discrimination requires a BARE scrutinee,
    // the same rule the reveal side applies — the terminal-segment match
    // was the token-coincidence family.
    let qualified = guarded_oracle(
        "match helpers::expect_response(..) { Err(..) => ParseError::InvalidData, _ => .. }",
    );
    assert!(
        !oracle_discriminates_seam(&seam, &qualified),
        "a qualified scrutinee with a matching terminal name must not discriminate: {}",
        qualified.text
    );

    // A text without a recognizable plain-path scrutinee fails closed.
    let unrecognizable =
        guarded_oracle("match { Ok(..) => .., Err(..) => ParseError::InvalidData }");
    assert!(
        !oracle_discriminates_seam(&seam, &unrecognizable),
        "an unrecognizable scrutinee must not discriminate: {}",
        unrecognizable.text
    );
    Ok(())
}

#[test]
fn oracle_kind_matches_seam_kind_value_seams_accept_exact_value() {
    use crate::domain::OracleKind;
    for value_seam in [
        SeamKind::PredicateBoundary,
        SeamKind::ReturnValue,
        SeamKind::MatchArm,
        SeamKind::FieldConstruction,
    ] {
        assert!(
            oracle_kind_matches_seam_kind(value_seam, &OracleKind::ExactValue),
            "{value_seam:?} must accept ExactValue"
        );
        assert!(
            oracle_kind_matches_seam_kind(value_seam, &OracleKind::WholeObjectEquality),
            "{value_seam:?} must accept WholeObjectEquality"
        );
        assert!(
            oracle_kind_matches_seam_kind(value_seam, &OracleKind::Snapshot),
            "{value_seam:?} must accept Snapshot"
        );
        assert!(
            oracle_kind_matches_seam_kind(value_seam, &OracleKind::RelationalCheck),
            "{value_seam:?} must accept RelationalCheck"
        );
        // Value seams must reject error-kind and mock-kind oracles
        assert!(
            !oracle_kind_matches_seam_kind(value_seam, &OracleKind::ExactErrorVariant),
            "{value_seam:?} must reject ExactErrorVariant"
        );
        assert!(
            !oracle_kind_matches_seam_kind(value_seam, &OracleKind::MockExpectation),
            "{value_seam:?} must reject MockExpectation"
        );
    }
}

#[test]
fn oracle_kind_matches_seam_kind_side_effect_accepts_only_mock_expectation() {
    use crate::domain::OracleKind;
    for effect_seam in [SeamKind::SideEffect, SeamKind::CallPresence] {
        assert!(
            oracle_kind_matches_seam_kind(effect_seam, &OracleKind::MockExpectation),
            "{effect_seam:?} must accept MockExpectation"
        );
        assert!(
            !oracle_kind_matches_seam_kind(effect_seam, &OracleKind::ExactValue),
            "{effect_seam:?} must reject ExactValue"
        );
        assert!(
            !oracle_kind_matches_seam_kind(effect_seam, &OracleKind::ExactErrorVariant),
            "{effect_seam:?} must reject ExactErrorVariant"
        );
    }
}

fn constructor_field_evidence(
    production: &str,
    test_path: &str,
    test_source: &str,
    field: &str,
) -> Result<(TestGripEvidence, SeamGripClass), String> {
    let case = constructor_field_case(production, test_path, test_source, field)?;
    Ok((case.classified.evidence.clone(), case.classified.class))
}

struct ConstructorFieldCase {
    index: FixtureIndex,
    seam: RepoSeam,
    classified: ClassifiedSeam,
}

fn constructor_field_case(
    production: &str,
    test_path: &str,
    test_source: &str,
    field: &str,
) -> Result<ConstructorFieldCase, String> {
    constructor_field_case_at(
        "crates/parser/src/hir/lower.rs",
        production,
        test_path,
        test_source,
        field,
    )
}

fn constructor_field_case_at(
    production_path: &str,
    production: &str,
    test_path: &str,
    test_source: &str,
    field: &str,
) -> Result<ConstructorFieldCase, String> {
    let production_path = PathBuf::from(production_path);
    let files = vec![
        (production_path.clone(), production),
        (PathBuf::from(test_path), test_source),
    ];
    classified_from_files(&files, &production_path, field)
}

fn classified_from_files(
    files: &[(PathBuf, &str)],
    production_path: &Path,
    field: &str,
) -> Result<ConstructorFieldCase, String> {
    classified_from_index(index_from_files(files)?, production_path, field)
}

fn classified_from_index(
    index: FixtureIndex,
    production_path: &Path,
    field: &str,
) -> Result<ConstructorFieldCase, String> {
    let seams = inventory_seams_from_index(&[production_path.to_path_buf()], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::FieldConstruction
                && record_field_name(seam.expression()) == Some(field.trim_end_matches(':'))
        })
        .cloned()
        .ok_or_else(|| format!("field-construction seam for `{field}` must be inventoried"))?;
    let evidence = evidence_for_seam(&seam, &index);
    let class = crate::analysis::seam_classification::classify_seam(&seam, &evidence);
    let classified = ClassifiedSeam {
        seam: seam.clone(),
        evidence,
        class,
    };
    Ok(ConstructorFieldCase {
        index,
        seam,
        classified,
    })
}

const ADAPTER_DIAGNOSTICS_PRODUCTION: &str = r#"
pub struct DiagnosticRefreshPlan {
    pub suppressed_payload_bytes: usize,
    pub published_payload_bytes: usize,
}

pub fn diagnostic_refresh_plan(value: usize) -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: value,
        published_payload_bytes: 0,
    }
}
"#;

fn adapter_diagnostics_import_case(import: &str) -> Result<ConstructorFieldCase, String> {
    let adapter = format!(
        "mod diagnostics;\n{import}\n\n#[test]\nfn observes_plan() {{\n    let plan = diagnostic_refresh_plan(7);\n    assert!(plan.suppressed_payload_bytes > 0);\n}}\n"
    );
    let files = [
        (PathBuf::from("src/lib.rs"), "mod adapter;\n"),
        (PathBuf::from("src/adapter.rs"), adapter.as_str()),
        (
            PathBuf::from("src/adapter/diagnostics.rs"),
            ADAPTER_DIAGNOSTICS_PRODUCTION,
        ),
        (
            PathBuf::from("diagnostics/src/lib.rs"),
            ADAPTER_DIAGNOSTICS_PRODUCTION,
        ),
    ];
    classified_from_index(
        index_from_edition2021_diagnostics_workspace(&files)?,
        Path::new("src/adapter/diagnostics.rs"),
        "suppressed_payload_bytes",
    )
}

fn index_from_edition2021_diagnostics_workspace(
    files: &[(PathBuf, &str)],
) -> Result<FixtureIndex, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let adapter = RaRustSyntaxAdapter;
    let mut index = RustIndex::default();
    for (path, source) in files {
        let facts = adapter.summarize_file(path, source)?;
        index.extend_tests(facts.tests.iter().cloned());
        index.extend_functions(facts.functions.iter().cloned());
        index.insert_file_only(path.clone(), facts);
    }
    let fixture_root = claim_index_fixture_root(stamp)?;
    fs::write(
        fixture_root.join("Cargo.toml"),
        concat!(
            "[package]\n",
            "name = \"memory-fixture\"\n",
            "version = \"0.1.0\"\n",
            "edition = \"2021\"\n",
            "\n",
            "[dependencies]\n",
            "diagnostics = { path = \"diagnostics\" }\n",
        ),
    )
    .map_err(|error| error.to_string())?;
    fs::create_dir_all(fixture_root.join("diagnostics")).map_err(|error| error.to_string())?;
    fs::write(
        fixture_root.join("diagnostics/Cargo.toml"),
        concat!(
            "[package]\n",
            "name = \"diagnostics\"\n",
            "version = \"0.1.0\"\n",
            "edition = \"2021\"\n",
        ),
    )
    .map_err(|error| error.to_string())?;
    for (path, source) in files {
        let full = fixture_root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::write(full, source).map_err(|error| error.to_string())?;
    }
    index.workspace_authority = Some(WorkspaceRootAuthority::from_sources(
        &fixture_root,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path, facts.data().source.as_ref())),
    ));
    Ok(FixtureIndex {
        index,
        _fixture_root: fixture_root,
    })
}

const REFRESH_PLAN_PRODUCTION: &str = r#"
pub struct DiagnosticRefreshPlan {
    pub suppressed_payload_bytes: usize,
    pub published_payload_bytes: usize,
}

pub fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: suppressed,
        published_payload_bytes: published,
    }
}
"#;

fn refresh_plan_case(test_source: &str) -> Result<ConstructorFieldCase, String> {
    let path = PathBuf::from("src/diagnostics.rs");
    let source = format!("{REFRESH_PLAN_PRODUCTION}\n{test_source}");
    classified_from_files(
        &[(path.clone(), source.as_str())],
        &path,
        "suppressed_payload_bytes",
    )
}

fn refresh_plan_split_case(test_source: &str) -> Result<ConstructorFieldCase, String> {
    constructor_field_case_at(
        "src/diagnostics.rs",
        REFRESH_PLAN_PRODUCTION,
        "tests/refresh.rs",
        test_source,
        "suppressed_payload_bytes",
    )
}

/// #1580 sibling-file shape: production owner in `src/lsp/diagnostics.rs`,
/// tests in `src/lsp/tests.rs` with a grouped nested-`super` import.
fn refresh_plan_sibling_tests_case(test_source: &str) -> Result<ConstructorFieldCase, String> {
    refresh_plan_sibling_tests_case_at(REFRESH_PLAN_PRODUCTION, &[], test_source)
}

fn refresh_plan_sibling_tests_case_at(
    production: &str,
    extra: &[(&str, &str)],
    test_source: &str,
) -> Result<ConstructorFieldCase, String> {
    let production_path = PathBuf::from("src/lsp/diagnostics.rs");
    let mut files: Vec<(PathBuf, &str)> = vec![
        (production_path.clone(), production),
        (PathBuf::from("src/lsp/tests.rs"), test_source),
    ];
    files.extend(
        extra
            .iter()
            .map(|(path, source)| (PathBuf::from(*path), *source)),
    );
    classified_from_files(&files, &production_path, "suppressed_payload_bytes")
}

const GROUPED_NESTED_SUPER_OWNER_IMPORT: &str = r#"
use super::diagnostics::{diagnostic_refresh_plan};

#[test]
fn diagnostic_refresh_plan_suppresses_unchanged_uri() {
    let unchanged = diagnostic_refresh_plan(8, 0);
    assert!(unchanged.suppressed_payload_bytes > 0);
}
"#;

const WEAK_TWO_BINDING_REFRESH_TEST: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_suppresses_unchanged_uri_and_publishes_changed_uri() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        let changed_plan = diagnostic_refresh_plan(0, 8);
        assert!(unchanged.suppressed_payload_bytes > 0);
        assert!(changed_plan.published_payload_bytes > 0);
    }
}
"#;

const WEAK_SINGLE_BINDING_REFRESH_TEST: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_suppresses_unchanged_uri_and_publishes_changed_uri() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#;

const WEAK_SPLIT_REFRESH_TEST: &str = r#"
#[test]
fn diagnostic_refresh_plan_suppresses_unchanged_uri_and_publishes_changed_uri() {
    let unchanged = diagnostic_refresh_plan(8, 0);
    assert!(unchanged.suppressed_payload_bytes > 0);
}
"#;

fn required_field(seam: &RepoSeam) -> Result<String, String> {
    match seam.required_discriminator() {
        RequiredDiscriminator::FieldValue { field } => Ok(field.clone()),
        other => Err(format!("expected FieldValue discriminator, got {other:?}")),
    }
}

fn route_must_be_ready(case: &ConstructorFieldCase) -> Result<(), String> {
    let eligibility = repair_packet_eligibility(&case.classified);
    let readiness = &eligibility.readiness;
    let related = case
        .classified
        .evidence
        .related_tests
        .iter()
        .find(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall && test.test_target.is_some()
        })
        .or_else(|| {
            case.classified
                .evidence
                .related_tests
                .iter()
                .find(|test| test.test_target.is_some())
        });
    let required = required_field(&case.seam)?;
    let missing = &case.classified.evidence.missing_discriminators;
    if case.classified.class != SeamGripClass::WeaklyGripped
        || case.classified.evidence.activate.state != StageState::Yes
        || case.classified.evidence.discriminate.state != StageState::Weak
        || !missing.iter().any(|fact| fact.value == required)
        || related.is_none()
        || related.is_some_and(|test| test.test_target.is_none())
        || related.is_some_and(|test| test.relation_reason != RelationReason::DirectOwnerCall)
        || related.is_some_and(|test| test.oracle_strength != OracleStrength::Weak)
        || readiness.state != RepairRouteState::Ready
        || !eligibility.eligible()
        || !is_safe_for_repair_packet(&case.classified)
    {
        return Err(format!(
            "weak owner-result field observation must complete the producer route: class={:?}, activate={:?}, discriminate={:?}, missing={:?}, related={:?}, readiness={:?}, eligible={}",
            case.classified.class,
            case.classified.evidence.activate.state,
            case.classified.evidence.discriminate.state,
            missing,
            related.map(|test| test.as_ref().clone()).map(|test| (
                test.test_name,
                test.relation_reason,
                test.test_target.is_some(),
                test.oracle_kind.clone(),
                test.oracle_strength.clone()
            )),
            readiness.state,
            eligibility.eligible()
        ));
    }
    let Some(target) = related.and_then(|test| test.test_target.as_ref()) else {
        return Err("ready route lost its producer target".to_string());
    };
    if target.provenance() != TestTargetProvenance::RustIndexFunction {
        return Err(format!(
            "ready route must use indexed target provenance, got {:?}",
            target.provenance()
        ));
    }
    Ok(())
}

fn route_must_stay_unready(case: &ConstructorFieldCase, label: &str) -> Result<(), String> {
    let eligibility = repair_packet_eligibility(&case.classified);
    if is_safe_for_repair_packet(&case.classified) || eligibility.eligible() {
        return Err(format!(
            "{label} must stay non-ready: class={:?}, activate={:?}, missing={:?}, eligible={}",
            case.classified.class,
            case.classified.evidence.activate.state,
            case.classified.evidence.missing_discriminators,
            eligibility.eligible()
        ));
    }
    Ok(())
}

fn authority_must_refuse_packet(classified: &ClassifiedSeam, reason: &str) -> Result<(), String> {
    let eligibility = repair_packet_eligibility(classified);
    match &eligibility.readiness.target_selection {
        RepairTargetSelection::Missing => {}
        other => {
            return Err(format!(
                "{reason}: unadmitted existing target must stay Missing, got {other:?}"
            ));
        }
    }
    if eligibility.eligible() || is_safe_for_repair_packet(classified) {
        return Err(reason.to_string());
    }
    Ok(())
}

const CONSTRUCTOR_FIELD_PRODUCTION: &str = r#"
pub struct HirLet {
    pub name: String,
    pub storage: String,
}

fn lower_statement(name: String, storage: String) -> HirLet {
    HirLet {
        name: name,
        storage: storage,
    }
}

pub fn lower_body(name: String, storage: String) -> HirLet {
    let _unrelated = name.len();
    lower_statement(name, storage)
}

pub fn lower_ast(name: String, storage: String) -> HirLet {
    let _also_unrelated = storage.is_empty();
    lower_body(name, storage)
}
"#;

#[test]
fn same_crate_constructor_caller_with_exact_field_assertion_is_strongly_gripped()
-> Result<(), String> {
    let (evidence, class) = constructor_field_evidence(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/lower.rs",
        r#"
#[test]
fn lower_body_preserves_storage() {
    let statement = lower_ast("item".to_string(), "our".to_string());
    assert_eq!(statement.storage, "our");
}
"#,
        "storage",
    )?;

    if class != SeamGripClass::StronglyGripped
        || evidence.activate.state != StageState::Yes
        || evidence.discriminate.state != StageState::Yes
    {
        return Err(format!(
            "exact constructor field observer must be strongly gripped: class={class:?}, activate={:?}, discriminate={:?}",
            evidence.activate.state, evidence.discriminate.state
        ));
    }
    if !evidence.related_tests.iter().any(|test| {
        test.test_name == "lower_body_preserves_storage"
            && test.relation_reason == RelationReason::HelperOwnerCall
    }) {
        return Err(
            "same-crate constructor caller must link the exact-field observer to the owner"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn same_crate_constructor_caller_with_wrong_field_assertion_stays_weak() -> Result<(), String> {
    let (evidence, class) = constructor_field_evidence(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/lower.rs",
        r#"
#[test]
fn lower_body_only_checks_name() {
    let statement = lower_ast("item".to_string(), "our".to_string());
    assert_eq!(statement.name, "item", "storage should survive");
}
"#,
        "storage",
    )?;

    if class == SeamGripClass::StronglyGripped || evidence.discriminate.state == StageState::Yes {
        return Err(format!(
            "a sibling-field assertion must stay weak: class={class:?}, discriminate={:?}",
            evidence.discriminate.state
        ));
    }
    Ok(())
}

#[test]
fn unrelated_constructor_with_same_field_name_does_not_link_to_owner() -> Result<(), String> {
    let production = format!(
        "{CONSTRUCTOR_FIELD_PRODUCTION}\n\
         pub fn build_other(storage: String) -> HirLet {{\n\
             HirLet {{ name: \"other\".to_string(), storage: storage }}\n\
         }}\n"
    );
    let (evidence, class) = constructor_field_evidence(
        &production,
        "crates/parser/tests/lower.rs",
        r#"
#[test]
fn other_constructor_preserves_storage() {
    let statement = build_other("our".to_string());
    assert_eq!(statement.storage, "our");
}
"#,
        "storage",
    )?;

    if class == SeamGripClass::StronglyGripped || evidence.activate.state == StageState::Yes {
        return Err(format!(
            "an unrelated constructor must not activate the selected owner: class={class:?}, activate={:?}",
            evidence.activate.state
        ));
    }
    Ok(())
}

#[test]
fn ambiguous_same_crate_constructor_name_names_a_static_limitation() -> Result<(), String> {
    let lower_path = PathBuf::from("crates/parser/src/hir/lower.rs");
    let other_path = PathBuf::from("crates/parser/src/other/lower.rs");
    let test_path = PathBuf::from("crates/parser/tests/lower.rs");
    let files = vec![
        (
            lower_path.clone(),
            r#"
pub struct HirLet { pub storage: String }
fn lower_statement(storage: String) -> HirLet {
    HirLet { storage: storage }
}
pub fn lower_ast(storage: String) -> HirLet {
    lower_statement(storage)
}
"#,
        ),
        (
            other_path,
            r#"
pub struct OtherLet { pub storage: String }
fn lower_expression(storage: String) -> OtherLet {
    OtherLet { storage: storage }
}
pub fn lower_ast(storage: String) -> OtherLet {
    lower_expression(storage)
}
"#,
        ),
        (
            test_path,
            r#"
#[test]
fn lower_ast_preserves_storage() {
    let statement = lower_ast("our".to_string());
    assert_eq!(statement.storage, "our");
}
"#,
        ),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[lower_path], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::FieldConstruction && seam.expression().starts_with("storage:")
        })
        .ok_or_else(|| "storage field seam must be inventoried".to_string())?;
    let evidence = evidence_for_seam(seam, &index);

    if evidence.activate.state != StageState::Unknown
        || !evidence
            .activate
            .summary
            .contains("constructor_field_owner_ambiguous")
    {
        return Err(format!(
            "ambiguous same-name constructor callers must name an unknown limitation: state={:?}, summary={}",
            evidence.activate.state, evidence.activate.summary
        ));
    }
    if crate::analysis::seam_classification::classify_seam(seam, &evidence)
        == SeamGripClass::StronglyGripped
    {
        return Err("ambiguous constructor ownership must not be strongly gripped".to_string());
    }
    Ok(())
}

#[test]
fn ambiguous_same_named_caller_and_owner_across_modules_stays_limited() -> Result<(), String> {
    let lower_path = PathBuf::from("crates/parser/src/hir/lower.rs");
    let other_path = PathBuf::from("crates/parser/src/other/lower.rs");
    let test_path = PathBuf::from("crates/parser/tests/lower.rs");
    let files = vec![
        (
            lower_path.clone(),
            r#"
pub struct HirLet { pub storage: String }
fn lower_statement(storage: String) -> HirLet {
    HirLet { storage: storage }
}
pub fn lower_ast(storage: String) -> HirLet {
    lower_statement(storage)
}
"#,
        ),
        (
            other_path,
            r#"
pub struct OtherLet { pub storage: String }
fn lower_statement(storage: String) -> OtherLet {
    OtherLet { storage: storage }
}
pub fn lower_ast(storage: String) -> OtherLet {
    lower_statement(storage)
}
"#,
        ),
        (
            test_path,
            r#"
#[test]
fn lower_ast_preserves_storage() {
    let statement = lower_ast("our".to_string());
    assert_eq!(statement.storage, "our");
}
"#,
        ),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[lower_path], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::FieldConstruction && seam.expression().starts_with("storage:")
        })
        .ok_or_else(|| "storage field seam must be inventoried".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    let class = crate::analysis::seam_classification::classify_seam(seam, &evidence);

    if evidence.activate.state != StageState::Unknown
        || !evidence
            .activate
            .summary
            .contains("constructor_field_owner_ambiguous")
        || class == SeamGripClass::StronglyGripped
    {
        return Err(format!(
            "same-named caller and owner across modules must stay limited: class={class:?}, activate={:?}, summary={}",
            evidence.activate.state, evidence.activate.summary
        ));
    }
    Ok(())
}

#[test]
fn same_file_constructor_caller_with_exact_field_assertion_is_strongly_gripped()
-> Result<(), String> {
    let path = PathBuf::from("crates/parser/src/hir/lower.rs");
    let source = r#"
pub struct HirLet { pub storage: String }
fn lower_statement(storage: String) -> HirLet {
    HirLet { storage: storage }
}
pub fn lower_body(storage: String) -> HirLet {
    lower_statement(storage)
}
#[cfg(test)]
mod tests {
    #[test]
    fn lower_body_preserves_storage() {
        let statement = super::lower_body("our".to_string());
        assert_eq!(statement.storage, "our");
    }
}
"#;
    let index = index_from_files(&[(path.clone(), source)])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::FieldConstruction && seam.expression().starts_with("storage:")
        })
        .ok_or_else(|| "storage field seam must be inventoried".to_string())?;
    let evidence = evidence_for_seam(seam, &index);

    let class = crate::analysis::seam_classification::classify_seam(seam, &evidence);
    if class != SeamGripClass::StronglyGripped || evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "same-file exact field observer must be strongly gripped: class={class:?}, discriminate={:?}",
            evidence.discriminate.state
        ));
    }
    Ok(())
}

#[test]
fn assertion_only_unrelated_test_does_not_activate_constructor_field_seam() -> Result<(), String> {
    let (evidence, class) = constructor_field_evidence(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/unrelated.rs",
        r#"
#[test]
fn unrelated_value_has_storage() {
    let unrelated = HirLet { name: "item".to_string(), storage: "our".to_string() };
    assert_eq!(unrelated.storage, "our");
}
"#,
        "storage",
    )?;

    if evidence.activate.state != StageState::Unknown || class == SeamGripClass::StronglyGripped {
        return Err(format!(
            "assertion-only unrelated test must stay unlinked: class={class:?}, activate={:?}",
            evidence.activate.state
        ));
    }
    Ok(())
}

#[test]
fn constructor_field_fixtures_pin_exact_field_credit_and_sibling_rejection() -> Result<(), String> {
    let positive = constructor_field_evidence(
        include_str!("../../../../../fixtures/rust_constructor_field_observation/input/src/lib.rs"),
        "crates/parser/tests/lower.rs",
        include_str!(
            "../../../../../fixtures/rust_constructor_field_observation/input/tests/lower.rs"
        ),
        "storage",
    )?;
    let sibling = constructor_field_evidence(
        include_str!(
            "../../../../../fixtures/rust_constructor_field_wrong_field_observer/input/src/lib.rs"
        ),
        "crates/parser/tests/lower.rs",
        include_str!(
            "../../../../../fixtures/rust_constructor_field_wrong_field_observer/input/tests/lower.rs"
        ),
        "storage",
    )?;

    if positive.1 != SeamGripClass::StronglyGripped
        || positive.0.discriminate.state != StageState::Yes
        || sibling.1 == SeamGripClass::StronglyGripped
        || sibling.0.discriminate.state != StageState::Weak
    {
        return Err(format!(
            "constructor fixtures must credit the exact field and reject the sibling: positive_class={:?}, positive_discriminate={:?}, sibling_class={:?}, sibling_discriminate={:?}",
            positive.1, positive.0.discriminate.state, sibling.1, sibling.0.discriminate.state
        ));
    }
    Ok(())
}

#[test]
fn renamed_record_pattern_field_binding_stays_weak_without_owner_value_flow() -> Result<(), String>
{
    let (evidence, class) = constructor_field_evidence(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/lower.rs",
        r#"
#[test]
fn lower_ast_preserves_storage() {
    let HirLet { storage: actual_storage, .. } =
        lower_ast("item".to_string(), "our".to_string());
    assert_eq!(actual_storage, "our");
}
"#,
        "storage",
    )?;

    if class == SeamGripClass::StronglyGripped || evidence.discriminate.state != StageState::Weak {
        return Err(format!(
            "renamed record binding must stay weak without owner value flow: class={class:?}, discriminate={:?}",
            evidence.discriminate.state
        ));
    }
    Ok(())
}

#[test]
fn unrelated_record_pattern_binding_does_not_observe_constructor_field() -> Result<(), String> {
    let (evidence, class) = constructor_field_evidence(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/lower.rs",
        r#"
struct Other { storage: String }

#[test]
fn unrelated_pattern_has_storage() {
    let Other { storage: actual_storage } = Other { storage: "other".to_string() };
    let statement = lower_ast("item".to_string(), "our".to_string());
    assert_eq!(actual_storage, "other");
    assert_eq!(statement.name, "item");
}
"#,
        "storage",
    )?;

    if class == SeamGripClass::StronglyGripped || evidence.discriminate.state != StageState::Weak {
        return Err(format!(
            "unrelated record pattern must not observe the constructor field: class={class:?}, discriminate={:?}",
            evidence.discriminate.state
        ));
    }
    Ok(())
}

#[test]
fn same_named_local_without_record_pattern_does_not_observe_constructor_field() -> Result<(), String>
{
    let (evidence, class) = constructor_field_evidence(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/lower.rs",
        r#"
#[test]
fn lower_ast_has_unrelated_storage_local() {
    let storage = "our";
    let statement = lower_ast("item".to_string(), "local".to_string());
    assert_eq!(storage, "our");
    assert_eq!(statement.name, "item");
}
"#,
        "storage",
    )?;

    if class == SeamGripClass::StronglyGripped || evidence.discriminate.state != StageState::Weak {
        return Err(format!(
            "same-named local without record binding must stay weak: class={class:?}, discriminate={:?}",
            evidence.discriminate.state
        ));
    }
    Ok(())
}

#[test]
fn given_full_evidence_when_cfg_test_module_helper_calls_owner_then_relation_is_retained()
-> Result<(), String> {
    // #3286 regression shape: #3273 marks plain helpers inside inline
    // `#[cfg(test)]` modules as evidence-role (now the typed
    // `source_role`, #3531), and the helper-relation graph excluded every
    // evidence-role function — silently dropping the
    // #[test] -> cfg(test) helper -> owner evidence path. The helper must
    // stay out of production subjects while still mediating evidence.
    let source = PathBuf::from("src/labels.rs");
    let source_src = r#"
pub fn device_labels() -> Vec<&'static str> {
  Vec::new()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn exercise_device_labels() -> Vec<&'static str> {
    device_labels()
  }

  #[test]
  fn helper_reaches_device_labels() {
    let labels = exercise_device_labels();
    assert!(labels.is_empty());
  }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ReturnValue
                && s.owner().ends_with("::device_labels")
                && s.expression().contains("Vec::new()")
        })
        .ok_or_else(|| "expected Vec::new return_value seam".to_string())?;

    let evidence = evidence_for_seam(return_seam, &index);

    assert_eq!(evidence.reach.state, StageState::Yes);
    let helper_relation = evidence
        .related_tests
        .iter()
        .find(|test| test.relation_reason == RelationReason::HelperOwnerCall)
        .ok_or_else(|| {
            format!(
                "cfg(test)-module helper must keep mediating the helper owner-call relation: {:?}",
                evidence.related_tests
            )
        })?;
    assert_eq!(helper_relation.test_name, "helper_reaches_device_labels");
    assert_eq!(helper_relation.oracle_kind, OracleKind::RelationalCheck);
    assert_eq!(helper_relation.oracle_strength, OracleStrength::Weak);
    assert!(
        !index
            .tests()
            .iter()
            .any(|test| test.name == "exercise_device_labels"),
        "a plain helper must not become an executable TestFact selector"
    );
    assert!(
        index.functions().iter().any(|function| {
            function.name == "exercise_device_labels"
                && function.source_role == FunctionSourceRole::CfgTestModule
        }),
        "the helper keeps its #3273 evidence-role classification"
    );
    Ok(())
}

#[test]
fn given_same_file_test_and_helper_names_the_exact_identity_key_distinguishes_them()
-> Result<(), String> {
    // #3286 collision control: a `#[test]` fn and a plain helper sharing
    // (file, name) must not collapse — the plain helper stays admitted to
    // the evidence graph on its own start_line identity, and the test
    // stays excluded from helper admission.
    let source = PathBuf::from("src/labels.rs");
    let source_src = r#"
pub fn device_labels() -> Vec<&'static str> {
  Vec::new()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn exercise_device_labels() -> Vec<&'static str> {
    device_labels()
  }

  #[test]
  fn helper_reaches_device_labels() {
    let labels = exercise_device_labels();
    assert!(labels.is_empty());
  }
}

#[cfg(test)]
mod other {
  use super::*;

  #[test]
  fn exercise_device_labels() {
    let labels = super::device_labels();
    assert!(labels.is_empty());
  }
}
"#;
    let index = index_from_files(&[(source, source_src)])?;
    assert_eq!(
        index
            .tests()
            .iter()
            .filter(|test| test.name == "exercise_device_labels")
            .count(),
        1,
        "only the attribute-bearing fn is a TestFact"
    );
    assert_eq!(
        index
            .functions()
            .iter()
            .filter(|function| function.name == "exercise_device_labels")
            .count(),
        2,
        "both the plain helper and the test are indexed functions"
    );

    let seams = inventory_seams_from_index(&[PathBuf::from("src/labels.rs")], &index);
    let return_seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.owner().ends_with("::device_labels"))
        .ok_or_else(|| "expected return_value seam".to_string())?;
    let evidence = evidence_for_seam(return_seam, &index);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason == RelationReason::HelperOwnerCall),
        "the same-named plain helper keeps mediating evidence despite the test-name collision: {:?}",
        evidence.related_tests
    );
    Ok(())
}

/// #3413: Rust does not carry a `use` across a module boundary, so a bare
/// call in a nested `mod` that never imported the alias must stay
/// uncredited rather than borrowing the enclosing module's binding.
/// Ordinary blocks are not module boundaries and still resolve.
#[test]
fn nested_module_without_its_own_import_stays_uncredited() -> Result<(), String> {
    let bare = direct_function_import_aliases(concat!(
        "use crate::alpha::compute as run;\n",
        "fn outer() { run(); }\n",
        "mod child {\n",
        "    fn inner() { run(); }\n",
        "}\n",
        "fn tail() { run(); }\n",
    ));
    let bare_run = bare
        .get("run")
        .ok_or_else(|| "run alias should be indexed".to_string())?;
    assert_eq!(
        bare_run
            .binding_at(2)
            .map(|binding| binding.module_path.as_str()),
        Some("alpha"),
        "the enclosing module's own call must still resolve"
    );
    assert!(
        bare_run.binding_at(4).is_none(),
        "a nested module that never imported the alias must stay uncredited"
    );
    assert_eq!(
        bare_run
            .binding_at(6)
            .map(|binding| binding.module_path.as_str()),
        Some("alpha"),
        "the outer binding must resume after the nested module closes"
    );

    // A `super::` re-export is legal Rust but is not chained to its target.
    let reexport = direct_function_import_aliases(concat!(
        "use crate::alpha::compute as run;\n",
        "mod child {\n",
        "    use super::run;\n",
        "    fn inner() { run(); }\n",
        "}\n",
    ));
    assert!(
        reexport
            .get("run")
            .and_then(|alias| alias.binding_at(4))
            .is_none(),
        "a super re-export must stay uncredited rather than invent a target"
    );

    // Blocks, `impl` bodies, and `fn` bodies are not module boundaries: a
    // function-local `use` shadows the file-level one inside its own block
    // and stops applying once that block closes.
    let blocks = direct_function_import_aliases(concat!(
        "use crate::alpha::compute as run;\n",
        "fn holder() {\n",
        "    use crate::beta::compute as run;\n",
        "    if true { run(); }\n",
        "}\n",
        "fn after() { run(); }\n",
    ));
    let block_run = blocks
        .get("run")
        .ok_or_else(|| "run alias should be indexed".to_string())?;
    assert_eq!(
        block_run
            .binding_at(4)
            .map(|binding| binding.module_path.as_str()),
        Some("beta"),
        "the nearest enclosing block binding must win inside its own block"
    );
    assert_eq!(
        block_run
            .binding_at(6)
            .map(|binding| binding.module_path.as_str()),
        Some("alpha"),
        "a block-local binding must not leak past its closing brace"
    );
    Ok(())
}

/// #3413: lexical alias ancestry must survive nested test modules. Each
/// module that rebinds the alias owns only its own body; a nested module
/// that never imported it stays uncredited rather than inheriting, a
/// sibling module never borrows another's target, and the outer binding
/// resumes after the nested blocks close.
#[test]
fn nested_test_module_alias_ancestry_resolves_through_production_path() -> Result<(), String> {
    let alpha = PathBuf::from("src/alpha.rs");
    let alpha_src = r#"
pub fn compute_alpha(input: &str) -> String {
    normalize_alpha(input)
}

fn normalize_alpha(input: &str) -> String {
    input.to_string()
}
"#;
    let beta = PathBuf::from("src/beta.rs");
    let beta_src = r#"
pub fn compute_beta(input: &str) -> String {
    normalize_beta(input)
}

fn normalize_beta(input: &str) -> String {
    input.to_string()
}
"#;
    let gamma = PathBuf::from("src/gamma.rs");
    let gamma_src = r#"
pub fn compute_gamma(input: &str) -> String {
    normalize_gamma(input);
    Default::default()
}

fn normalize_gamma(input: &str) -> String {
    input.to_string()
}
"#;
    let delta = PathBuf::from("src/delta.rs");
    let delta_src = r#"
pub fn compute_delta(input: &str) -> String {
    normalize_delta(input)
}

fn normalize_delta(input: &str) -> String {
    input.to_string()
}
"#;
    let support = PathBuf::from("tests/support_nested.rs");
    let support_src = r#"
use crate::alpha::compute_alpha as run;

pub fn exercise_outer() -> String {
    run("outer")
}

#[cfg(test)]
mod middle {
    use crate::beta::compute_beta as run;

    pub fn exercise_middle() -> String {
        run("middle")
    }

    #[cfg(test)]
    mod inner_inherits {
        pub fn exercise_inner_inherits() -> String {
            run("inner")
        }
    }

    #[cfg(test)]
    mod inner_rebinds {
        use crate::gamma::compute_gamma as run;

        pub fn exercise_inner_rebinds() -> String {
            run("rebound")
        }
    }
}

#[cfg(test)]
mod sibling {
    use crate::delta::compute_delta as run;

    pub fn exercise_sibling() -> String {
        run("sibling")
    }
}

pub fn exercise_tail() -> String {
    run("tail")
}
"#;
    let tests = PathBuf::from("tests/nested_alias_tests.rs");
    let tests_src = r#"
use support_nested::exercise_outer;

#[test]
fn nested_alias_ancestry_reaches_every_indexed_owner() {
    assert_eq!(exercise_outer(), "outer");
    assert_eq!(support_nested::exercise_tail(), "tail");
    assert_eq!(support_nested::middle::exercise_middle(), "middle");
    assert_eq!(
        support_nested::middle::inner_inherits::exercise_inner_inherits(),
        "inner"
    );
    assert_eq!(
        support_nested::middle::inner_rebinds::exercise_inner_rebinds(),
        "rebound"
    );
    assert_eq!(support_nested::sibling::exercise_sibling(), "sibling");
}
"#;
    let index = index_from_files(&[
        (alpha, alpha_src),
        (beta, beta_src),
        (gamma, gamma_src),
        (delta, delta_src),
        (support.clone(), support_src),
        (tests.clone(), tests_src),
    ])?;

    let aliases_by_file = direct_function_import_aliases_by_file(&index);
    let owner_names_by_module_path = production_owner_names_by_module_path(&index);
    let owner_names = owner_names_by_module_path
        .values()
        .flat_map(|names| names.iter().cloned())
        .collect::<BTreeSet<_>>();
    for (module_path, owner) in [
        ("alpha", "compute_alpha"),
        ("beta", "compute_beta"),
        ("gamma", "compute_gamma"),
        ("delta", "compute_delta"),
    ] {
        assert!(
            owner_names_by_module_path
                .get(module_path)
                .is_some_and(|names| names.contains(owner)),
            "fixture must index {module_path}::{owner} as a distinct production owner"
        );
    }

    // Each helper sits at a different lexical depth but reuses the alias
    // `run`. The nearest enclosing `use` decides its target.
    for (helper, expected_owner, expected_module) in [
        ("exercise_outer", "compute_alpha", "alpha"),
        ("exercise_middle", "compute_beta", "beta"),
        ("exercise_inner_inherits", "", ""),
        ("exercise_inner_rebinds", "compute_gamma", "gamma"),
        ("exercise_sibling", "compute_delta", "delta"),
        ("exercise_tail", "compute_alpha", "alpha"),
    ] {
        let function = index
            .functions()
            .iter()
            .find(|function| function.name == helper && function.file == support)
            .ok_or_else(|| format!("missing helper identity {helper}"))?;
        let owners = direct_imported_owner_calls_for_function(
            function,
            aliases_by_file.get(&support),
            Some(&owner_names),
            &owner_names_by_module_path,
        );
        let expected_owners = if expected_owner.is_empty() {
            BTreeSet::new()
        } else {
            BTreeSet::from([expected_owner.to_string()])
        };
        assert_eq!(
            owners, expected_owners,
            "helper {helper} must resolve exactly to {expected_owner}"
        );
        let call = function
            .calls
            .iter()
            .find(|call| call.name == "run")
            .ok_or_else(|| format!("missing aliased call for {helper}"))?;
        if expected_owner.is_empty() {
            assert!(
                aliases_by_file
                    .get(&support)
                    .and_then(|aliases| aliases.get("run"))
                    .and_then(|alias| alias.binding_at(call.line))
                    .is_none(),
                "helper {helper} must have no cross-module binding"
            );
            continue;
        }
        let binding = aliases_by_file
            .get(&support)
            .and_then(|aliases| aliases.get("run"))
            .and_then(|alias| alias.binding_at(call.line))
            .ok_or_else(|| format!("missing binding for {helper}"))?;
        assert_eq!(
            binding.module_path, expected_module,
            "helper {helper} must resolve through the {expected_module} owner module"
        );
    }

    // End-to-end: the seam in the deepest rebinding module's target must
    // carry the exact helper-owner-call relation and indexed test target.
    let gamma_seams = inventory_seams_from_index(&[PathBuf::from("src/gamma.rs")], &index);
    let gamma_seam = gamma_seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::CallPresence
                && seam.owner().ends_with("::compute_gamma")
                && seam.expression().contains("normalize_gamma")
        })
        .ok_or_else(|| "expected compute_gamma call_presence seam".to_string())?;
    let evidence = evidence_for_seam(gamma_seam, &index);
    let related = evidence
        .related_tests
        .iter()
        .find(|test| test.relation_reason == RelationReason::HelperOwnerCall)
        .ok_or_else(|| {
            format!(
                "expected doubly-nested helper owner-call relation, got {:?}",
                evidence
                    .related_tests
                    .iter()
                    .map(|test| (test.test_name.as_str(), test.relation_reason))
                    .collect::<Vec<_>>()
            )
        })?;
    assert_eq!(
        related.test_name,
        "nested_alias_ancestry_reaches_every_indexed_owner"
    );
    assert_eq!(related.file, tests);
    let target = related
        .test_target
        .as_ref()
        .ok_or_else(|| "nested helper relation lost its indexed test target".to_string())?;
    let test_function = index
        .functions()
        .iter()
        .find(|function| {
            function.source_role.is_evidence_role()
                && function.name == related.test_name
                && function.file == related.file
        })
        .ok_or_else(|| "missing indexed nested-alias test target".to_string())?;
    assert_eq!(
        target.symbol_id().0,
        test_function.id.0,
        "nested-alias evidence must retain the exact indexed test symbol"
    );
    assert_eq!(target.file(), test_function.file.as_path());
    assert_eq!(target.line(), test_function.start_line);
    assert!(
        evidence.observed_values.is_empty(),
        "nested-alias helper activation must not invent values: {:?}",
        evidence.observed_values
    );
    Ok(())
}

/// #3413: a same-scope alias collision inside a nested test module must
/// fail closed for that module alone. The valid outer binding is not
/// discarded, and the conflicted nested helper is credited to nothing.
#[test]
fn nested_test_module_alias_conflict_fails_closed_without_discarding_outer_binding()
-> Result<(), String> {
    let alpha = PathBuf::from("src/alpha.rs");
    let alpha_src = r#"
pub fn compute_alpha(input: &str) -> String {
    normalize_alpha(input)
}

fn normalize_alpha(input: &str) -> String {
    input.to_string()
}
"#;
    let beta = PathBuf::from("src/beta.rs");
    let beta_src = r#"
pub fn compute_beta(input: &str) -> String {
    normalize_beta(input)
}

fn normalize_beta(input: &str) -> String {
    input.to_string()
}
"#;
    let gamma = PathBuf::from("src/gamma.rs");
    let gamma_src = r#"
pub fn compute_gamma(input: &str) -> String {
    normalize_gamma(input)
}

fn normalize_gamma(input: &str) -> String {
    input.to_string()
}
"#;
    let support = PathBuf::from("tests/support_conflict.rs");
    let support_src = r#"
use crate::alpha::compute_alpha as run;

pub fn exercise_outer() -> String {
    run("outer")
}

#[cfg(test)]
mod conflicted {
    use crate::beta::compute_beta as run;
    use crate::gamma::compute_gamma as run;

    pub fn exercise_conflicted() -> String {
        run("conflicted")
    }
}

pub fn exercise_tail() -> String {
    run("tail")
}
"#;
    let index = index_from_files(&[
        (alpha, alpha_src),
        (beta, beta_src),
        (gamma, gamma_src),
        (support.clone(), support_src),
    ])?;
    let aliases_by_file = direct_function_import_aliases_by_file(&index);
    let owner_names_by_module_path = production_owner_names_by_module_path(&index);
    let owner_names = owner_names_by_module_path
        .values()
        .flat_map(|names| names.iter().cloned())
        .collect::<BTreeSet<_>>();
    let owners_for = |helper: &str| -> Result<BTreeSet<String>, String> {
        let function = index
            .functions()
            .iter()
            .find(|function| function.name == helper && function.file == support)
            .ok_or_else(|| format!("missing helper identity {helper}"))?;
        Ok(direct_imported_owner_calls_for_function(
            function,
            aliases_by_file.get(&support),
            Some(&owner_names),
            &owner_names_by_module_path,
        ))
    };
    assert_eq!(
        owners_for("exercise_conflicted")?,
        BTreeSet::new(),
        "a same-scope alias collision inside a nested module must stay uncredited"
    );
    assert_eq!(
        owners_for("exercise_outer")?,
        BTreeSet::from(["compute_alpha".to_string()]),
        "the nested collision must not discard the valid outer binding"
    );
    assert_eq!(
        owners_for("exercise_tail")?,
        BTreeSet::from(["compute_alpha".to_string()]),
        "the outer binding must still apply after the conflicted nested module"
    );
    Ok(())
}

fn named_constant_boundary_evidence(
    constant: &str,
    test_calls: &[&str],
) -> Result<TestGripEvidence, String> {
    let tests = test_calls
        .iter()
        .enumerate()
        .map(|(index, call)| {
            format!(
                "    #[test]\n    fn case_{index}() {{\n        assert_eq!({call}, 0);\n    }}\n"
            )
        })
        .collect::<String>();
    let source = format!(
        "{constant}\n\npub fn discounted_total(amount: u64) -> u64 {{\n    if amount >= DISCOUNT_THRESHOLD {{\n        amount - amount / 10\n    }} else {{\n        amount\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}}}\n"
    );
    let path = PathBuf::from("src/lib.rs");
    let config = PathBuf::from("src/config.rs");
    let index = index_from_files(&[
        (path.clone(), source.as_str()),
        (config, "pub const DISCOUNT_THRESHOLD: u64 = 10_000;\n"),
    ])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let predicate = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::PredicateBoundary
                && seam.expression().contains("amount >= DISCOUNT_THRESHOLD")
        })
        .ok_or_else(|| format!("named-constant predicate seam present: {seams:?}"))?;
    Ok(evidence_for_seam(predicate, &index))
}

#[test]
fn given_literal_input_at_same_file_constant_value_then_equality_boundary_is_observed()
-> Result<(), String> {
    let evidence = named_constant_boundary_evidence(
        "pub const DISCOUNT_THRESHOLD: u64 = 10_000;",
        &["discounted_total(5_000)", "discounted_total(10_000)"],
    )?;
    if !evidence.missing_discriminators.is_empty() || evidence.activate.state != StageState::Yes {
        return Err(format!(
            "a literal input equal to the constant's value hits the boundary: {:?} / {:?}",
            evidence.activate, evidence.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn given_inputs_off_the_same_file_constant_value_then_equality_boundary_names_its_value()
-> Result<(), String> {
    let evidence = named_constant_boundary_evidence(
        "pub const DISCOUNT_THRESHOLD: u64 = 10_000;",
        &["discounted_total(5_000)", "discounted_total(20_000)"],
    )?;
    let [missing] = evidence.missing_discriminators.as_slice() else {
        return Err(format!(
            "exactly one missing boundary discriminator: {:?}",
            evidence.missing_discriminators
        ));
    };
    if missing.value != "DISCOUNT_THRESHOLD (equality boundary)"
        || !missing.reason.contains("(DISCOUNT_THRESHOLD = 10_000)")
    {
        return Err(format!(
            "missing discriminator names the value: {missing:?}"
        ));
    }
    Ok(())
}

#[test]
fn given_argument_naming_a_declared_constant_then_equality_boundary_is_observed()
-> Result<(), String> {
    // The constant's initializer is computed, so its value is opaque, but
    // passing the constant itself is the boundary by identity.
    let evidence = named_constant_boundary_evidence(
        "pub const DISCOUNT_THRESHOLD: u64 = 10 * 1_000;",
        &[
            "discounted_total(5_000)",
            "discounted_total(crate::DISCOUNT_THRESHOLD)",
        ],
    )?;
    if !evidence.missing_discriminators.is_empty() {
        return Err(format!(
            "an argument naming the constant satisfies the boundary: {:?}",
            evidence.missing_discriminators
        ));
    }
    let without_constant_argument = named_constant_boundary_evidence(
        "pub const DISCOUNT_THRESHOLD: u64 = 10 * 1_000;",
        &["discounted_total(5_000)", "discounted_total(10_000)"],
    )?;
    let [missing] = without_constant_argument.missing_discriminators.as_slice() else {
        return Err(format!(
            "an opaque constant stays a named missing boundary: {:?}",
            without_constant_argument.missing_discriminators
        ));
    };
    if !missing
        .reason
        .contains("ripr cannot see the value of constant DISCOUNT_THRESHOLD statically")
    {
        return Err(format!("opaque constant reason is honest: {missing:?}"));
    }
    Ok(())
}

fn named_constant_boundary_evidence_from_test_file(
    test_file: &str,
) -> Result<TestGripEvidence, String> {
    let source = "pub const DISCOUNT_THRESHOLD: u64 = 10 * 1_000;\n\npub fn discounted_total(amount: u64) -> u64 {\n    if amount >= DISCOUNT_THRESHOLD {\n        amount - amount / 10\n    } else {\n        amount\n    }\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[
        (path.clone(), source),
        (PathBuf::from("tests/pricing.rs"), test_file),
    ])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let predicate = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::PredicateBoundary
                && seam.expression().contains("amount >= DISCOUNT_THRESHOLD")
        })
        .ok_or_else(|| format!("named-constant predicate seam present: {seams:?}"))?;
    Ok(evidence_for_seam(predicate, &index))
}

#[test]
fn given_test_file_declaring_its_own_same_name_constant_then_identity_is_not_credited()
-> Result<(), String> {
    let tests = "#[test]\nfn below() {\n    assert_eq!(discounted_total(5_000), 5_000);\n}\n\n#[test]\nfn at_constant() {\n    assert_eq!(discounted_total(DISCOUNT_THRESHOLD), 0);\n}\n";
    let imported = named_constant_boundary_evidence_from_test_file(&format!(
        "use app::{{discounted_total, DISCOUNT_THRESHOLD}};\n\n{tests}"
    ))?;
    if !imported.missing_discriminators.is_empty() {
        return Err(format!(
            "an imported owner constant is the boundary by identity: {:?}",
            imported.missing_discriminators
        ));
    }
    let shadowed = named_constant_boundary_evidence_from_test_file(&format!(
        "use app::discounted_total;\n\nconst DISCOUNT_THRESHOLD: u64 = 5;\n\n{tests}"
    ))?;
    if shadowed.missing_discriminators.len() != 1 {
        return Err(format!(
            "a test file's own same-name constant is not the owner's boundary: {:?}",
            shadowed.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn given_constant_not_declared_in_owner_file_then_boundary_is_a_named_limitation()
-> Result<(), String> {
    let evidence = named_constant_boundary_evidence(
        "mod config;\nuse config::DISCOUNT_THRESHOLD;",
        &["discounted_total(5_000)", "discounted_total(10_000)"],
    )?;
    if !evidence.missing_discriminators.is_empty()
        || evidence.activate.state != StageState::Unknown
        || !evidence
            .activate
            .summary
            .contains("Boundary constant `DISCOUNT_THRESHOLD` has no statically visible value")
    {
        return Err(format!(
            "an unresolvable constant is a limitation, not an actionable gap: {:?} / {:?}",
            evidence.activate, evidence.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn weak_owner_result_field_observation_completes_canonical_route() -> Result<(), String> {
    let case = refresh_plan_case(WEAK_TWO_BINDING_REFRESH_TEST)?;
    route_must_be_ready(&case)
}

#[test]
fn compact_field_construction_path_emits_compatible_missing_fact() -> Result<(), String> {
    let case = refresh_plan_case(WEAK_TWO_BINDING_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    let context = CompactGripContext::new(&case.index);
    let compact = compact_evidence_for_seam(&case.seam, &context);
    let required = required_field(&case.seam)?;
    if compact.activate.state != StageState::Yes
        || !compact
            .missing_discriminators
            .iter()
            .any(|fact| fact.value == required)
    {
        return Err(format!(
            "compact FieldConstruction path must reuse the same missing fact: activate={:?}, missing={:?}",
            compact.activate.state, compact.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn exact_owner_result_field_equality_stays_already_gripped() -> Result<(), String> {
    let case = constructor_field_case(
        CONSTRUCTOR_FIELD_PRODUCTION,
        "crates/parser/tests/lower.rs",
        r#"
#[test]
fn lower_body_preserves_storage() {
    let statement = lower_ast("item".to_string(), "our".to_string());
    assert_eq!(statement.storage, "our");
}
"#,
        "storage",
    )?;
    let eligibility = repair_packet_eligibility(&case.classified);
    let readiness = &eligibility.readiness;
    if case.classified.class != SeamGripClass::StronglyGripped
        || case.classified.evidence.discriminate.state != StageState::Yes
        || readiness.state != RepairRouteState::AlreadyGripped
        || is_safe_for_repair_packet(&case.classified)
    {
        return Err(format!(
            "exact field equality must stay AlreadyGripped: class={:?}, discriminate={:?}, readiness={:?}, eligible={}",
            case.classified.class,
            case.classified.evidence.discriminate.state,
            readiness.state,
            eligibility.eligible()
        ));
    }
    Ok(())
}

#[test]
fn proximity_related_test_with_unknown_activation_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_name_only_observes_other_plan() {
        let other = other_plan();
        assert!(other.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "a name-related test with unknown owner activation")?;
    let required = required_field(&case.seam)?;
    if case
        .classified
        .evidence
        .missing_discriminators
        .iter()
        .any(|fact| fact.value == required)
        && case.classified.evidence.activate.state != StageState::Yes
    {
        return Err(format!(
            "unknown activation must not grow a compatible missing fact: activate={:?}, missing={:?}",
            case.classified.evidence.activate.state,
            case.classified.evidence.missing_discriminators
        ));
    }
    Ok(())
}

#[test]
fn wrapper_initializer_does_not_credit_owner_result_binding() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
fn wrap(plan: DiagnosticRefreshPlan) -> DiagnosticRefreshPlan { plan }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_wrapped_initializer() {
        let unchanged = wrap(diagnostic_refresh_plan(8, 0));
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "wrapper(owner()) initializer")
}

#[test]
fn unused_owner_call_beside_unrelated_object_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_unused_owner_call() {
        let _ignored = diagnostic_refresh_plan(1, 0);
        let other = other_plan();
        assert!(other.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "unused owner call beside unrelated returned object")
}

#[test]
fn shadowed_receiver_before_assertion_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_shadowed_receiver() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        let unchanged = other_plan();
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "receiver shadowed after owner call")
}

#[test]
fn reassigned_receiver_before_assertion_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_reassigned_receiver() {
        let mut unchanged = diagnostic_refresh_plan(8, 0);
        unchanged = other_plan();
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "receiver reassigned before assertion")
}

#[test]
fn field_read_before_binding_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_read_before_binding() {
        let other = DiagnosticRefreshPlan {
            suppressed_payload_bytes: 8,
            published_payload_bytes: 0,
        };
        assert!(other.suppressed_payload_bytes > 0);
        let unchanged = diagnostic_refresh_plan(8, 0);
        let _keep = unchanged.published_payload_bytes;
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "field read before owner-result binding")
}

#[test]
fn nested_closure_binding_outside_assertion_scope_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_closure_local_binding() {
        let make = || {
            let unchanged = diagnostic_refresh_plan(8, 0);
            unchanged
        };
        let other = DiagnosticRefreshPlan {
            suppressed_payload_bytes: 8,
            published_payload_bytes: 0,
        };
        assert!(other.suppressed_payload_bytes > 0);
        let _keep = make;
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "closure-local owner-result binding")
}

#[test]
fn qualified_same_name_callee_without_resolution_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
mod other {
    pub fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> super::DiagnosticRefreshPlan {
        super::DiagnosticRefreshPlan {
            suppressed_payload_bytes: suppressed,
            published_payload_bytes: published,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_qualified_callee() {
        let unchanged = other::diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "qualified same-name callee without exact resolution")
}

#[test]
fn sibling_field_assertion_starts_only_the_unread_field_route() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_sibling_field() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(unchanged.published_payload_bytes > 0);
    }
}
"#,
    )?;
    // A sibling-field read never credits the changed field as weakly
    // observed. Since #13700 the sole binding test that never reads the
    // changed field starts the route through the unread-field fact instead.
    let missing = &case.classified.evidence.missing_discriminators;
    if missing
        .iter()
        .any(|fact| fact.reason.contains("observed only by a weak oracle"))
        || !missing.iter().any(|fact| {
            fact.reason
                .contains("is bound but never read by the related test")
        })
    {
        return Err(format!(
            "a sibling-field read must reach only the unread-field fact: {missing:?}"
        ));
    }
    let eligibility = repair_packet_eligibility(&case.classified);
    if eligibility.readiness.state != RepairRouteState::Ready || !eligibility.eligible() {
        return Err(format!(
            "the unread-field fact must complete the route: {:?}",
            eligibility.readiness.state
        ));
    }
    Ok(())
}

#[test]
fn token_coincident_field_on_other_binding_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_token_collision() {
        let unchanged = diagnostic_refresh_plan(1, 0);
        let unchanged_copy = other_plan();
        assert!(unchanged_copy.suppressed_payload_bytes > 0);
        let _keep = unchanged.published_payload_bytes;
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "token-coincident field on another object")
}

#[test]
fn helper_transfer_owner_result_stays_limited() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
fn helper() -> DiagnosticRefreshPlan {
    diagnostic_refresh_plan(8, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_via_helper() {
        let unchanged = helper();
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "helper-transfer result flow")
}

#[test]
fn field_overwrite_before_observation_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_field_overwrite() {
        let mut unchanged = diagnostic_refresh_plan(8, 0);
        unchanged.suppressed_payload_bytes = 0;
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "field overwrite before observation")
}

#[test]
fn mutable_field_borrow_before_observation_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
fn overwrite(slot: &mut usize) {
    *slot = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_mutable_field_borrow() {
        let mut unchanged = diagnostic_refresh_plan(8, 0);
        overwrite(&mut unchanged.suppressed_payload_bytes);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "mutable borrow of the observed field")
}

#[test]
fn assertion_message_only_field_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_message_only_field() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        let unrelated = 1usize;
        assert!(unrelated > 0, "field: {}", unchanged.suppressed_payload_bytes);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "field named only in an assertion message")
}

#[test]
fn assertion_condition_field_with_message_stays_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_condition_and_message() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(
            unchanged.suppressed_payload_bytes > 0,
            "field: {}",
            unchanged.suppressed_payload_bytes
        );
    }
}
"#,
    )?;
    route_must_be_ready(&case)
}

#[test]
fn assertion_local_shadow_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_assertion_local_shadow() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!({
            let unchanged = other_plan();
            unchanged.suppressed_payload_bytes > 0
        });
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "assertion-local shadow of the owner-result binding")
}

#[test]
fn local_same_name_constructor_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
        DiagnosticRefreshPlan {
            suppressed_payload_bytes: suppressed,
            published_payload_bytes: published,
        }
    }

    #[test]
    fn diagnostic_refresh_plan_local_constructor() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "same-name constructor defined in the test module")
}

#[test]
fn nested_same_name_constructor_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_nested_constructor() {
        fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
            DiagnosticRefreshPlan {
                suppressed_payload_bytes: suppressed,
                published_payload_bytes: published,
            }
        }
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "same-name constructor nested in the test function")
}

#[test]
fn imported_same_name_callee_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
mod other {
    pub fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> super::DiagnosticRefreshPlan {
        super::DiagnosticRefreshPlan {
            suppressed_payload_bytes: suppressed,
            published_payload_bytes: published,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::other::diagnostic_refresh_plan;

    #[test]
    fn diagnostic_refresh_plan_imported_callee() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "same-name callee imported from another module")
}

#[test]
fn grouped_nested_super_owner_import_completes_canonical_route() -> Result<(), String> {
    let case = refresh_plan_sibling_tests_case(GROUPED_NESTED_SUPER_OWNER_IMPORT)?;
    route_must_be_ready(&case)
}

#[test]
fn grouped_nested_super_import_from_foreign_module_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_sibling_tests_case_at(
        REFRESH_PLAN_PRODUCTION,
        &[(
            "src/lsp/other.rs",
            r#"
pub struct DiagnosticRefreshPlan {
    pub suppressed_payload_bytes: usize,
    pub published_payload_bytes: usize,
}

pub fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: suppressed,
        published_payload_bytes: published,
    }
}
"#,
        )],
        r#"
use super::other::{diagnostic_refresh_plan};

#[test]
fn diagnostic_refresh_plan_imported_from_other() {
    let unchanged = diagnostic_refresh_plan(8, 0);
    assert!(unchanged.suppressed_payload_bytes > 0);
}
"#,
    )?;
    route_must_stay_unready(
        &case,
        "grouped nested-super import of a same-name callee from another module",
    )
}

#[test]
fn cfg_ambiguous_same_name_owners_stay_non_ready() -> Result<(), String> {
    let case = refresh_plan_sibling_tests_case_at(
        r#"
pub struct DiagnosticRefreshPlan {
    pub suppressed_payload_bytes: usize,
    pub published_payload_bytes: usize,
}

#[cfg(unix)]
pub fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: suppressed,
        published_payload_bytes: published,
    }
}

#[cfg(windows)]
pub fn diagnostic_refresh_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: suppressed,
        published_payload_bytes: published,
    }
}
"#,
        &[],
        GROUPED_NESTED_SUPER_OWNER_IMPORT,
    )?;
    route_must_stay_unready(&case, "cfg-ambiguous same-name production owners")
}

#[test]
fn self_nested_owner_import_completes_canonical_route() -> Result<(), String> {
    let case =
        adapter_diagnostics_import_case("use self::diagnostics::{diagnostic_refresh_plan};")?;
    route_must_be_ready(&case)
}

#[test]
fn extern_prelude_owner_import_stays_non_ready() -> Result<(), String> {
    let case = adapter_diagnostics_import_case("use ::diagnostics::{diagnostic_refresh_plan};")?;
    route_must_stay_unready(
        &case,
        "leading :: extern-prelude import of a same-name dependency crate",
    )
}

#[test]
fn local_owner_name_binding_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan(suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: suppressed,
        published_payload_bytes: published,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_local_callee_binding() {
        let diagnostic_refresh_plan = other_plan;
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "local binding that shadows the owner callee")
}

#[test]
fn same_name_owner_result_binding_completes_canonical_route() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_same_name_result_binding() {
        let diagnostic_refresh_plan = diagnostic_refresh_plan(8, 0);
        assert!(diagnostic_refresh_plan.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_be_ready(&case)
}

#[test]
fn nested_field_receiver_token_collision_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub struct Wrapper {
    pub plan: DiagnosticRefreshPlan,
}

pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_nested_receiver() {
        let plan = diagnostic_refresh_plan(8, 0);
        let other = Wrapper {
            plan: other_plan(),
        };
        assert!(other.plan.suppressed_payload_bytes > 0);
        let _keep = plan.published_payload_bytes;
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "nested receiver other.plan.field")
}

#[test]
fn unbound_snapshot_owner_result_field_stays_weak() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_snapshot_field() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        assert_snapshot!(unchanged.suppressed_payload_bytes);
    }
}
"#,
    )?;
    let eligibility = repair_packet_eligibility(&case.classified);
    let readiness = &eligibility.readiness;
    if case.classified.class != SeamGripClass::WeaklyGripped
        || case.classified.evidence.discriminate.state != StageState::Weak
        || !case.classified.evidence.missing_discriminators.is_empty()
        || readiness.state == RepairRouteState::AlreadyGripped
        || is_safe_for_repair_packet(&case.classified)
    {
        return Err(format!(
            "unbound snapshot field must stay weak without inventing a repair route: class={:?}, discriminate={:?}, missing={:?}, readiness={:?}, eligible={}",
            case.classified.class,
            case.classified.evidence.discriminate.state,
            case.classified.evidence.missing_discriminators,
            readiness.state,
            eligibility.eligible()
        ));
    }
    let context = CompactGripContext::new(&case.index);
    let compact = compact_evidence_for_seam(&case.seam, &context);
    if compact.discriminate.state != StageState::Weak {
        return Err(format!(
            "compact evidence must also withhold unbound snapshot discrimination: {:?}",
            compact.discriminate
        ));
    }
    Ok(())
}

#[test]
fn method_same_name_callee_without_resolution_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
struct Helper;

impl Helper {
    fn diagnostic_refresh_plan(&self, suppressed: usize, published: usize) -> DiagnosticRefreshPlan {
        diagnostic_refresh_plan(suppressed, published)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_method_callee() {
        let unchanged = Helper.diagnostic_refresh_plan(8, 0);
        assert!(unchanged.suppressed_payload_bytes > 0);
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "method same-name callee without exact resolution")
}

#[test]
fn unrelated_strong_assertion_on_other_object_stays_non_ready() -> Result<(), String> {
    let case = refresh_plan_case(
        r#"
pub fn other_plan() -> DiagnosticRefreshPlan {
    DiagnosticRefreshPlan {
        suppressed_payload_bytes: 8,
        published_payload_bytes: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_refresh_plan_unrelated_strong() {
        let unchanged = diagnostic_refresh_plan(8, 0);
        let other = other_plan();
        assert_eq!(other.suppressed_payload_bytes, 8);
        let _keep = unchanged.published_payload_bytes;
    }
}
"#,
    )?;
    route_must_stay_unready(&case, "unrelated strong assertion on another object")
}

#[test]
fn changed_test_bytes_invalidate_target_admission() -> Result<(), String> {
    let case = refresh_plan_case(WEAK_SINGLE_BINDING_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    let Some(test_path) = case
        .index
        .workspace_authority
        .as_ref()
        .map(|authority| authority.root.join("src/diagnostics.rs"))
    else {
        return Err("fixture lost workspace authority".to_string());
    };
    let current = fs::read_to_string(&test_path).map_err(|error| error.to_string())?;
    fs::write(&test_path, format!("{current}// stale\n")).map_err(|error| error.to_string())?;
    let evidence = evidence_for_seam(&case.seam, &case.index);
    let classified = ClassifiedSeam {
        seam: case.seam.clone(),
        class: crate::analysis::seam_classification::classify_seam(&case.seam, &evidence),
        evidence,
    };
    authority_must_refuse_packet(
        &classified,
        "changed test bytes must not keep a repair packet",
    )
}

#[test]
fn changed_production_bytes_invalidate_target_admission() -> Result<(), String> {
    let case = refresh_plan_split_case(WEAK_SPLIT_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    let Some(production_path) = case
        .index
        .workspace_authority
        .as_ref()
        .map(|authority| authority.root.join("src/diagnostics.rs"))
    else {
        return Err("fixture lost workspace authority".to_string());
    };
    let current = fs::read_to_string(&production_path).map_err(|error| error.to_string())?;
    fs::write(&production_path, format!("{current}// stale\n"))
        .map_err(|error| error.to_string())?;
    let evidence = evidence_for_seam(&case.seam, &case.index);
    let classified = ClassifiedSeam {
        seam: case.seam.clone(),
        class: crate::analysis::seam_classification::classify_seam(&case.seam, &evidence),
        evidence,
    };
    authority_must_refuse_packet(
        &classified,
        "changed production bytes must not keep a repair packet",
    )
}

#[test]
fn different_package_identity_invalidates_target_admission() -> Result<(), String> {
    let mut case = refresh_plan_split_case(WEAK_SPLIT_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    let test_file = PathBuf::from("tests/refresh.rs");
    let Some(authority) = case.index.workspace_authority.as_mut() else {
        return Err("fixture lost workspace authority".to_string());
    };
    let Some(file) = authority.files.get_mut(&test_file) else {
        return Err("lost test file authority".to_string());
    };
    file.package_identity = "other-package".to_string();
    let evidence = evidence_for_seam(&case.seam, &case.index);
    let classified = ClassifiedSeam {
        seam: case.seam.clone(),
        class: crate::analysis::seam_classification::classify_seam(&case.seam, &evidence),
        evidence,
    };
    authority_must_refuse_packet(
        &classified,
        "different package identity must not keep a repair packet",
    )
}

#[test]
fn symlink_escape_invalidates_target_admission() -> Result<(), String> {
    let case = refresh_plan_split_case(WEAK_SPLIT_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    let Some(authority) = case.index.workspace_authority.as_ref() else {
        return Err("fixture lost workspace authority".to_string());
    };
    let test_path = authority.root.join("tests/refresh.rs");
    let outside = authority.root.parent().map(|parent| {
        parent.join(format!(
            "ripr-1981-outside-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ))
    });
    let Some(outside) = outside else {
        return Err("could not place an outside path".to_string());
    };
    fs::create_dir_all(&outside).map_err(|error| error.to_string())?;
    let escaped = outside.join("refresh.rs");
    let current = fs::read_to_string(&test_path).map_err(|error| error.to_string())?;
    fs::write(&escaped, &current).map_err(|error| error.to_string())?;
    fs::remove_file(&test_path).map_err(|error| error.to_string())?;
    if let Err(error) = symlink_file(&escaped, &test_path) {
        let _ = fs::remove_dir_all(&outside);
        let privilege_missing = error.kind() == std::io::ErrorKind::PermissionDenied
            || error.raw_os_error() == Some(1314);
        if privilege_missing {
            eprintln!(
                "skipping symlink containment check: fixture creation is not permitted ({error})"
            );
            return Ok(());
        }
        return Err(format!(
            "symlink containment fixture could not be created: {error}"
        ));
    }
    let evidence = evidence_for_seam(&case.seam, &case.index);
    let classified = ClassifiedSeam {
        seam: case.seam.clone(),
        class: crate::analysis::seam_classification::classify_seam(&case.seam, &evidence),
        evidence,
    };
    let _ = fs::remove_dir_all(&outside);
    authority_must_refuse_packet(&classified, "symlink escape must not keep a repair packet")
}

#[test]
fn absent_workspace_authority_invalidates_target_admission() -> Result<(), String> {
    let mut case = refresh_plan_case(WEAK_SINGLE_BINDING_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    case.index.workspace_authority = None;
    let evidence = evidence_for_seam(&case.seam, &case.index);
    let classified = ClassifiedSeam {
        seam: case.seam.clone(),
        class: crate::analysis::seam_classification::classify_seam(&case.seam, &evidence),
        evidence,
    };
    authority_must_refuse_packet(
        &classified,
        "absent authority must not keep a repair packet",
    )
}

#[test]
fn duplicate_evidence_function_identity_invalidates_target() -> Result<(), String> {
    let mut case = refresh_plan_case(WEAK_SINGLE_BINDING_REFRESH_TEST)?;
    route_must_be_ready(&case)?;
    let file = PathBuf::from("src/diagnostics.rs");
    let Some(mut facts) = case.index.owned_file(&file) else {
        return Err("lost indexed file facts".to_string());
    };
    let Some(function) = facts.functions.iter().find(|function| {
        function.name
            == "diagnostic_refresh_plan_suppresses_unchanged_uri_and_publishes_changed_uri"
    }) else {
        return Err("lost the evidence-role test function".to_string());
    };
    let duplicate = function.clone();
    facts.functions.push(duplicate.clone());
    case.index.insert_file_only(file, facts);
    case.index.push_function(duplicate);
    let evidence = evidence_for_seam(&case.seam, &case.index);
    let classified = ClassifiedSeam {
        seam: case.seam.clone(),
        class: crate::analysis::seam_classification::classify_seam(&case.seam, &evidence),
        evidence,
    };
    authority_must_refuse_packet(
        &classified,
        "duplicate evidence-function identity must not keep a repair packet",
    )
}

#[test]
fn direct_collection_mutation_discriminates_actual_observer_not_sibling_collection()
-> Result<(), String> {
    let prod = PathBuf::from("src/rows.rs");
    let prod_src = r#"
pub fn record_effect(items: &mut Vec<u32>) {
    items.push(5);
}
"#;
    let tests = PathBuf::from("tests/rows_tests.rs");
    let wrong_src = r#"
#[test]
fn observes_other() {
    let mut items = Vec::new();
    let other = vec![7u32];
    record_effect(&mut items);
    assert_eq!(other, vec![7u32]);
}
"#;
    let actual_src = r#"
#[test]
fn observes_items() {
    let mut items = Vec::new();
    record_effect(&mut items);
    assert_eq!(items, vec![5u32]);
}
"#;
    let wrong_index = index_from_files(&[(prod.clone(), prod_src), (tests.clone(), wrong_src)])?;
    let actual_index = index_from_files(&[(prod.clone(), prod_src), (tests.clone(), actual_src)])?;
    let wrong_seams = inventory_seams_from_index(&[PathBuf::from("src/rows.rs")], &wrong_index);
    let actual_seams = inventory_seams_from_index(&[PathBuf::from("src/rows.rs")], &actual_index);
    let wrong_seam = wrong_seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::SideEffect)
        .ok_or_else(|| {
            format!(
                "expected side_effect seam for wrong observer, got {:?}",
                wrong_seams
                    .iter()
                    .map(|seam| seam.kind().as_str())
                    .collect::<Vec<_>>()
            )
        })?;
    let actual_seam = actual_seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::SideEffect)
        .ok_or_else(|| {
            format!(
                "expected side_effect seam for actual observer, got {:?}",
                actual_seams
                    .iter()
                    .map(|seam| seam.kind().as_str())
                    .collect::<Vec<_>>()
            )
        })?;
    assert_eq!(wrong_seam.expression(), actual_seam.expression());
    let wrong = evidence_for_seam(wrong_seam, &wrong_index);
    let actual = evidence_for_seam(actual_seam, &actual_index);
    assert_ne!(
        wrong.discriminate.state,
        StageState::Yes,
        "asserting collection B must not discriminate collection A: {:?}",
        wrong.discriminate
    );
    assert_eq!(
        actual.discriminate.state,
        StageState::Yes,
        "asserting the affected collection must retain discrimination: {:?}",
        actual.discriminate
    );
    assert_eq!(
        actual.propagate.state,
        StageState::Yes,
        "the actual observer must count as the collection sink: {:?}",
        actual.propagate
    );
    assert_ne!(
        wrong.propagate.state,
        StageState::Yes,
        "the sibling collection must not count as the collection sink: {:?}",
        wrong.propagate
    );
    Ok(())
}

/// #5411: the reach stage and grip class for the `amount > 100` seam in
/// `src/lib.rs`, given the crate's sources.
fn unresolved_reach_case(
    files: &[(&str, &str)],
) -> Result<(TestGripEvidence, SeamGripClass), String> {
    let files: Vec<(PathBuf, &str)> = files
        .iter()
        .map(|(path, source)| (PathBuf::from(path), *source))
        .collect();
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::PredicateBoundary && s.expression().contains("amount > 100")
        })
        .ok_or_else(|| format!("`amount > 100` seam present in {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence.related_tests.is_empty(),
        "fixture must leave the seam without related tests: {:?}",
        evidence.related_tests
    );
    let class = crate::analysis::seam_classification::classify_seam(seam, &evidence);
    Ok((evidence, class))
}

#[test]
fn seam_reached_by_no_test_path_stays_ungripped() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub fn total(n: u32) -> u32 { n + 1 }\n\
             fn surcharge(amount: u32) -> bool { amount > 100 }\n",
        ),
        (
            "tests/total.rs",
            "#[test] fn totals() { assert_eq!(ripr_fixture::total(1), 2); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    // An established `no` names no unresolved-reach limit (#5492).
    assert_eq!(evidence.unresolved_reach_limit, None, "{evidence:?}");
    Ok(())
}

#[test]
fn seam_behind_a_helper_chain_past_five_hops_is_opaque_not_ungripped() -> Result<(), String> {
    // RIPR-SPEC-0230 rule 5 with RIPR-SPEC-0114 step 5 (#8047): the test
    // enters a chain six helper hops from the owner, past the bounded walk.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub fn checkout(amount: u32) -> u32 { h5(amount) }
             fn h5(amount: u32) -> u32 { h4(amount) }
             fn h4(amount: u32) -> u32 { h3(amount) }
             fn h3(amount: u32) -> u32 { h2(amount) }
             fn h2(amount: u32) -> u32 { h1(amount) }
             fn h1(amount: u32) -> u32 { if surcharge(amount) { amount + 5 } else { amount } }
             fn surcharge(amount: u32) -> bool { amount > 100 }
",
        ),
        (
            "tests/checkout.rs",
            "#[test] fn checks_out() { let total = ripr_fixture::checkout(150); assert_eq!(total, 155); }
",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    // Pin the full seam summary, not a substring of the witness: a wording
    // or location regression must fail (#8106).
    assert_eq!(
        evidence.reach.summary,
        "Reach unresolved (rust_integration_public_api_path_unresolved): `checks_out` (tests/checkout.rs:1) calls `checkout`, which may lead to `surcharge` through a call path ripr does not fully trace; no gap is reported"
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn seam_reach_past_five_hops_does_not_displace_a_macro_witness() -> Result<(), String> {
    // RIPR-SPEC-0114 step 5 (#8047): the walk past the bound is the last
    // seam reach witness, so the one-macro-hop path stays named.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "macro_rules! check_surcharge { ($a:expr) => { surcharge($a) }; }
             pub fn quote(amount: u32) -> bool { check_surcharge!(amount) }
             pub fn checkout(amount: u32) -> u32 { h5(amount) }
             fn h5(amount: u32) -> u32 { h4(amount) }
             fn h4(amount: u32) -> u32 { h3(amount) }
             fn h3(amount: u32) -> u32 { h2(amount) }
             fn h2(amount: u32) -> u32 { h1(amount) }
             fn h1(amount: u32) -> u32 { if surcharge(amount) { amount + 5 } else { amount } }
             fn surcharge(amount: u32) -> bool { amount > 100 }
",
        ),
        (
            "tests/checkout.rs",
            "#[test] fn checks_out() { let total = ripr_fixture::checkout(150); assert_eq!(total, 155); }
#[test] fn quotes() { assert!(ripr_fixture::quote(150)); }
",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence.reach.summary.contains("macro `check_surcharge!`")
            && evidence.reach.summary.contains("`quotes`")
            && !evidence.reach.summary.contains("`checks_out`"),
        "the macro witness stays named: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn seam_behind_an_unresolved_transitive_path_is_opaque_not_ungripped() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub fn checkout(amount: u32) -> u32 { if surcharge(amount) { amount + 5 } else { amount } }\n\
             fn surcharge(amount: u32) -> bool { amount > 100 }\n",
        ),
        (
            "tests/checkout.rs",
            "#[test] fn checks_out() { let total = ripr_fixture::checkout(150); assert_eq!(total, 155); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("rust_integration_public_api_path_unresolved")
            && evidence
                .reach
                .summary
                .contains("`checks_out` (tests/checkout.rs:1) calls `checkout`"),
        "the limit and its witness are named: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    assert_eq!(
        evidence.unresolved_reach_limit,
        Some(crate::domain::StaticLimitKind::RustIntegrationPublicApiPathUnresolved),
        "{evidence:?}"
    );
    Ok(())
}

/// #6621 / RIPR-SPEC-0236 c10: an unreferenced same-named owner must not
/// borrow another module's unresolved-reach witness.
#[test]
fn same_named_unreferenced_owner_stays_ungripped_without_sharing_witness() -> Result<(), String> {
    let files = [
        (
            "src/lib.rs",
            "mod other;\n\
             pub fn checkout(amount: u32) -> u32 { route(amount) }\n\
             fn route(amount: u32) -> u32 { tier(amount) }\n\
             fn tier(amount: u32) -> u32 { if amount > 100 { amount + 5 } else { amount } }\n",
        ),
        (
            "src/other.rs",
            "pub(crate) fn tier(amount: u32) -> u32 { if amount > 100 { 1 } else { 0 } }\n",
        ),
        (
            "tests/checkout.rs",
            "#[test] fn checks_out() { assert_eq!(ripr_fixture::checkout(150), 155); }\n",
        ),
    ];
    let (lib_reach, lib_class) =
        unresolved_reach_for_owner_file("src/lib.rs", "amount > 100", &files)?;
    assert_eq!(lib_reach.state, StageState::Opaque, "{lib_reach:?}");
    assert!(
        lib_reach.summary.contains("`checks_out`") && lib_reach.summary.contains("checkout"),
        "lib tier keeps the witness: {}",
        lib_reach.summary
    );
    assert_eq!(lib_class, SeamGripClass::Opaque);

    let (other_reach, other_class) =
        unresolved_reach_for_owner_file("src/other.rs", "amount > 100", &files)?;
    assert_eq!(other_reach.state, StageState::No, "{other_reach:?}");
    assert_eq!(other_class, SeamGripClass::Ungripped);
    Ok(())
}

/// #6621: inline sibling modules in one file keep distinct reach witnesses and
/// evaluation order must not share the run-scoped cache entry.
#[test]
fn same_file_inline_sibling_owners_keep_distinct_reach_witnesses() -> Result<(), String> {
    let files = [
        (
            "src/lib.rs",
            "mod a {\n\
             pub fn route(total: u64) -> u64 { tier(total) }\n\
             fn tier(total: u64) -> u64 { if total >= 100 { 20 } else { 0 } }\n\
             }\n\
             mod b {\n\
             fn tier(total: u64) -> u64 { if total >= 50 { 99 } else { 0 } }\n\
             }\n\
             pub fn run(total: u64) -> u64 { a::route(total) }\n",
        ),
        (
            "tests/run.rs",
            "#[test] fn runs_large_order() { assert_eq!(ripr_fixture::run(150), 20); }\n",
        ),
    ];
    let (a_reach, a_class) = unresolved_reach_for_owner_file("src/lib.rs", "total >= 100", &files)?;
    assert_eq!(a_reach.state, StageState::Opaque, "{a_reach:?}");
    assert!(
        a_reach.summary.contains("runs_large_order") && a_reach.summary.contains("tier"),
        "a::tier keeps the transitive witness: {}",
        a_reach.summary
    );
    assert_eq!(a_class, SeamGripClass::Opaque);

    let (b_reach, b_class) = unresolved_reach_for_owner_file("src/lib.rs", "total >= 50", &files)?;
    assert_eq!(b_reach.state, StageState::No, "{b_reach:?}");
    assert_eq!(b_class, SeamGripClass::Ungripped);
    Ok(())
}

/// RIPR-SPEC-0236 example 23: macro-blocked reach names
/// `rust_macro_reach_unresolved` (#6621).
#[test]
fn seam_macro_witness_names_rust_macro_reach_unresolved() -> Result<(), String> {
    let files = [
        (
            "src/lib.rs",
            "fn tier(total: u64) -> u64 { if total >= 100 { 20 } else { 0 } }\n\
             macro_rules! priced { ($total:expr) => { tier($total) }; }\n\
             pub fn run(total: u64) -> u64 { priced!(total) }\n",
        ),
        (
            "tests/run.rs",
            "#[test] fn runs_large_order() { assert_eq!(ripr_fixture::run(150), 20); }\n",
        ),
    ];
    let (reach, class) = unresolved_reach_for_owner_file("src/lib.rs", "total >= 100", &files)?;
    assert_eq!(reach.state, StageState::Opaque, "{reach:?}");
    assert!(
        reach.summary.contains("rust_macro_reach_unresolved"),
        "macro witness kind must be named: {}",
        reach.summary
    );
    assert!(
        reach.summary.contains("`runs_large_order`") && reach.summary.contains("priced!"),
        "macro witness must name the test and macro: {}",
        reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

/// RIPR-SPEC-0236 example 24: a helper chain whose test lives in `src/`
/// names `rust_transitive_reach_unresolved` (#6621).
#[test]
fn seam_src_test_chain_names_rust_transitive_reach_unresolved() -> Result<(), String> {
    let files = [
        (
            "src/lib.rs",
            "fn tier(total: u64) -> u64 { if total >= 100 { 20 } else { 0 } }\n\
             fn route(total: u64) -> u64 { tier(total) }\n\
             pub fn checkout(total: u64) -> u64 { route(total) }\n\
             #[cfg(test)]\n\
             mod checkout_tests;\n",
        ),
        (
            "src/checkout_tests.rs",
            "use super::checkout;\n\
             #[test]\n\
             fn checks_out() { assert_eq!(checkout(150), 20); }\n",
        ),
    ];
    let (reach, class) = unresolved_reach_for_owner_file("src/lib.rs", "total >= 100", &files)?;
    assert_eq!(reach.state, StageState::Opaque, "{reach:?}");
    assert!(
        reach.summary.contains("rust_transitive_reach_unresolved"),
        "src-hosted test must name transitive reach: {}",
        reach.summary
    );
    assert!(
        reach.summary.contains("`checks_out`") && reach.summary.contains("checkout"),
        "witness must name the test and entry: {}",
        reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

fn unresolved_reach_for_owner_file(
    owner_file: &str,
    predicate_fragment: &str,
    files: &[(&str, &str)],
) -> Result<(StageEvidence, SeamGripClass), String> {
    let files: Vec<(PathBuf, &str)> = files
        .iter()
        .map(|(path, source)| (PathBuf::from(path), *source))
        .collect();
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from(owner_file)], &index);
    let seam = seams
        .iter()
        .find(|s| s.expression().contains(predicate_fragment))
        .ok_or_else(|| format!("seam with `{predicate_fragment}` in {owner_file}: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence.related_tests.is_empty(),
        "fixture must leave the seam without related tests: {:?}",
        evidence.related_tests
    );
    let class = crate::analysis::seam_classification::classify_seam(seam, &evidence);
    Ok((evidence.reach, class))
}

#[test]
fn trait_method_of_a_type_tests_use_is_opaque_not_ungripped() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Display for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test] fn renders() { assert_eq!(Amount(150).to_string(), \"large\"); }\n",
        ),
        // Sorts first but only names the type; the witness prefers the test
        // that builds a value of it.
        (
            "tests/a_autotrait.rs",
            "fn assert_send<T: Send>() {}\n\
             #[test] fn send() { assert_send::<ripr_fixture::Amount>(); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("rust_trait_dispatch_unresolved")
            && evidence.reach.summary.contains("trait method of `Amount`")
            && evidence
                .reach
                .summary
                .contains("test `renders` (tests/amount.rs:2) uses `Amount`"),
        "the limit and its witness are named: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    assert_eq!(
        evidence.unresolved_reach_limit,
        Some(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved),
        "{evidence:?}"
    );
    Ok(())
}

#[test]
fn trait_method_of_a_type_no_test_reaches_stays_ungripped() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub fn total(n: u32) -> u32 { n + 1 }\n\
             pub struct Amount(pub u32);\n\
             impl std::fmt::Display for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/total.rs",
            "#[test] fn totals() { assert_eq!(ripr_fixture::total(1), 2); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn helper_run_only_through_trait_dispatch_is_opaque_not_ungripped() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Display for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     f.write_str(label(self.0))\n\
                 }\n\
             }\n\
             fn label(amount: u32) -> &'static str { if amount > 100 { \"large\" } else { \"small\" } }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test] fn renders() { assert_eq!(Amount(150).to_string(), \"large\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("rust_trait_dispatch_unresolved")
            && evidence
                .reach
                .summary
                .contains("`label` may run from `fmt` (src/lib.rs:3)"),
        "the dispatch root is named: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn trait_method_reached_only_by_delegation_is_opaque_not_ungripped() -> Result<(), String> {
    // No test or test-reached body names `Inner`; `Outer::fmt` delegates to it.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "#[derive(Default)]\n\
             struct Inner(u32);\n\
             impl std::fmt::Display for Inner {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             #[derive(Default)]\n\
             pub struct Outer { inner: Inner }\n\
             impl std::fmt::Display for Outer {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     self.inner.fmt(f)\n\
                 }\n\
             }\n",
        ),
        (
            "tests/outer.rs",
            "use ripr_fixture::Outer;\n\
             #[test] fn renders() { assert_eq!(Outer::default().to_string(), \"small\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("rust_trait_dispatch_unresolved")
            && evidence
                .reach
                .summary
                .contains("`fmt` may run from `fmt` (src/lib.rs:12), a trait method of `Outer`"),
        "the delegating root is named: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn helper_shared_by_two_dispatch_roots_names_the_root_that_sorts_first() -> Result<(), String> {
    // `Beta::fmt` sorts after `Alpha::fmt`, so `Alpha::fmt` claims `label`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Alpha(pub u32);\n\
             impl std::fmt::Display for Alpha {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     f.write_str(label(self.0))\n\
                 }\n\
             }\n\
             pub struct Beta(pub u32);\n\
             impl std::fmt::Display for Beta {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     f.write_str(label(self.0))\n\
                 }\n\
             }\n\
             fn label(amount: u32) -> &'static str { if amount > 100 { \"large\" } else { \"small\" } }\n",
        ),
        (
            "tests/render.rs",
            "use ripr_fixture::{Alpha, Beta};\n\
             #[test] fn renders() { assert_eq!(Beta(1).to_string(), Alpha(150).to_string()); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("`label` may run from `fmt` (src/lib.rs:3), a trait method of `Alpha`"),
        "the first root in path order is named: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn dispatch_callees_record_mentions_in_path_order_not_call_order() -> Result<(), String> {
    // `Outer::fmt` calls `late` before `early`; both name `Inner`. The
    // mention credited for `Inner` is the callee that sorts first by path.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "struct Inner(u32);\n\
             impl std::fmt::Display for Inner {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             fn early() -> String { Inner(1).to_string() }\n\
             fn late() -> String { Inner(2).to_string() }\n\
             #[derive(Default)]\n\
             pub struct Outer;\n\
             impl std::fmt::Display for Outer {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     f.write_str(&late())?;\n\
                     f.write_str(&early())\n\
                 }\n\
             }\n",
        ),
        (
            "tests/outer.rs",
            "use ripr_fixture::Outer;\n\
             #[test] fn renders() { assert_eq!(Outer::default().to_string(), \"smallsmall\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence.reach.summary.contains(
            "`early` (src/lib.rs:8), which may itself run through trait dispatch, uses `Inner`"
        ),
        "the path-first callee is the witness: {}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

// --- #6026: a boundary assert whose expected value contradicts static
// evaluation must not close the gap ---

/// The issue #6026 crate shape: an `amount_cents >= discount_threshold_cents`
/// boundary whose discounted arm folds (`5_000 * 70 / 100`).
const WRONGVAL_OWNER_SRC: &str = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        amount_cents * 70 / 100
    } else {
        amount_cents
    }
}
"#;

fn wrongval_seam_evidence(
    test_source: &str,
) -> Result<(TestGripEvidence, RepoSeam, FixtureIndex), String> {
    let prod = PathBuf::from("src/main.rs");
    let tests = PathBuf::from("tests/main_tests.rs");
    let index = index_from_files(&[(prod, WRONGVAL_OWNER_SRC), (tests, test_source)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/main.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?
        .clone();
    let evidence = evidence_for_seam(&predicate, &index);
    Ok((evidence, predicate, index))
}

/// The issue's exact wrongval scenario: the test follows the repair packet's
/// `exact_return_value` recipe but computes the expected literal wrong —
/// `5_000` is the value the `>=` -> `>` flip would produce, while the owner
/// folds to `3_500` at that input. The statically-evaluably-false assert is
/// a discriminator pointing the wrong way: it fails at baseline and would
/// pass under the mutation. It must not grade the seam's discrimination up,
/// must not close the gap, and the receipt must name the contradiction
/// instead of reporting an empty weak/unknown section.
#[test]
fn wrongval_boundary_assert_does_not_close_the_gap() -> Result<(), String> {
    let (evidence, seam, _index) = wrongval_seam_evidence(
        r#"
#[test]
fn boundary_asserts_flipped_value() {
    assert_eq!(discounted_total(5_000, 5_000), 5_000);
}
"#,
    )?;
    if evidence.discriminate.state == StageState::Yes {
        return Err(format!(
            "a statically-contradicted assert must not grade discrimination Yes: {}",
            evidence.discriminate.summary
        ));
    }
    let class = crate::analysis::seam_classification::classify_seam(&seam, &evidence);
    if class == SeamGripClass::StronglyGripped {
        return Err("the wrongval assert must not close the gap into strongly_gripped".to_string());
    }
    assert!(
        evidence
            .discriminate
            .summary
            .contains("contradicts static evaluation"),
        "the stage summary must name the contradiction: {}",
        evidence.discriminate.summary
    );
    let related = evidence
        .related_tests
        .iter()
        .find(|test| test.test_name == "boundary_asserts_flipped_value")
        .ok_or_else(|| "the wrongval test must stay related to the seam".to_string())?;
    assert_eq!(related.oracle_strength, OracleStrength::Weak);
    assert!(
        related
            .evidence_summary
            .contains("contradicts static evaluation")
            && related.evidence_summary.contains("5_000")
            && related.evidence_summary.contains("3500"),
        "the related-test summary must state the contradiction: {}",
        related.evidence_summary
    );
    Ok(())
}

/// The control: the identical scenario with the correct boundary literal
/// (`3_500`) still credits the strong oracle and closes the gap.
#[test]
fn correct_boundary_literal_still_closes_the_gap() -> Result<(), String> {
    let (evidence, seam, _index) = wrongval_seam_evidence(
        r#"
#[test]
fn boundary_asserts_true_value() {
    assert_eq!(discounted_total(5_000, 5_000), 3_500);
}
"#,
    )?;
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "the correct boundary assert must still discriminate: {}",
            evidence.discriminate.summary
        ));
    }
    let class = crate::analysis::seam_classification::classify_seam(&seam, &evidence);
    if class != SeamGripClass::StronglyGripped {
        return Err(format!(
            "the correct assert must close the gap, got {class:?}"
        ));
    }
    let related = evidence
        .related_tests
        .iter()
        .find(|test| test.test_name == "boundary_asserts_true_value")
        .ok_or_else(|| "the control test must stay related".to_string())?;
    assert_eq!(related.oracle_strength, OracleStrength::Strong);
    assert_eq!(related.evidence_summary, "exact value assertion");
    Ok(())
}

/// #7007: the issue's exact composition — a consistent happy-path test
/// keeps its strong oracle while the wrong-valued boundary assert stays in
/// the evidence set. The contradiction must withhold the wrong test's
/// call-site credit: its `5_000` argument completes the equality boundary
/// only in the mutant's favor (`>=` -> `>` makes the assert pass), so
/// counting it would close the gap the single-test fold already keeps open.
#[test]
fn wrongval_assert_beside_consistent_test_keeps_gap_open() -> Result<(), String> {
    let (evidence, seam, _index) = wrongval_seam_evidence(
        r#"
#[test]
fn happy_path_returns_undiscounted_total() {
    assert_eq!(discounted_total(1_000, 5_000), 1_000);
}

#[test]
fn boundary_asserts_flipped_value() {
    assert_eq!(discounted_total(5_000, 5_000), 5_000);
}
"#,
    )?;
    let class = crate::analysis::seam_classification::classify_seam(&seam, &evidence);
    if class == SeamGripClass::StronglyGripped {
        return Err(
            "the wrongval assert beside a consistent test must not close the gap".to_string(),
        );
    }
    // The wrong test's 5_000 call argument must not count toward the seam's
    // observed activation values: only the consistent test's 1_000 remains.
    let observed = evidence
        .observed_values
        .iter()
        .map(|fact| fact.value.replace('_', ""))
        .collect::<Vec<_>>();
    assert!(
        !observed.iter().any(|value| value == "5000"),
        "the contradicted test's 5_000 argument must not be credited as observed: {observed:?}"
    );
    assert!(
        observed.iter().any(|value| value == "1000"),
        "the consistent test's 1_000 argument keeps its activation credit: {observed:?}"
    );
    // The equality boundary the wrong test appeared to cover stays missing.
    assert!(
        evidence
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.contains("equality boundary")),
        "the equality boundary must stay missing: {:?}",
        evidence.missing_discriminators
    );
    let related = evidence
        .related_tests
        .iter()
        .find(|test| test.test_name == "boundary_asserts_flipped_value")
        .ok_or_else(|| "the wrongval test must stay related to the seam".to_string())?;
    assert!(
        related
            .evidence_summary
            .contains("contradicts static evaluation"),
        "the composition must name the contradiction: {}",
        related.evidence_summary
    );
    Ok(())
}

/// #7007 review: the per-test grip names only the test's BEST oracle, so a
/// test carrying both a consistent strong assertion and a contradicted one
/// renders no contradiction at all. The producer-owned count over the full
/// assertion set is the completeness authority the receipt's gate reads.
#[test]
fn contradiction_count_counts_a_test_beside_its_best_oracle() -> Result<(), String> {
    let (evidence, _seam, _index) = wrongval_seam_evidence(
        r#"
#[test]
fn consistent_oracle_beside_a_flipped_assert() {
    assert_eq!(discounted_total(5_000, 5_000), 3_500);
    assert_eq!(discounted_total(1_000, 5_000), 999);
}
"#,
    )?;
    assert_eq!(
        evidence.statically_contradicted_related_tests, 1,
        "the producer count sees the contradicted assertion beside the strong one"
    );
    let related = evidence
        .related_tests
        .iter()
        .find(|test| test.test_name == "consistent_oracle_beside_a_flipped_assert")
        .ok_or_else(|| "the two-oracle test must stay related".to_string())?;
    assert_eq!(
        related.oracle_strength,
        OracleStrength::Strong,
        "the best oracle stays strong"
    );
    assert_eq!(
        related.evidence_summary, "exact value assertion",
        "the rendered summary carries no contradiction: this lossy channel is why the count exists"
    );
    Ok(())
}

/// #7007 review: a value-insensitive seam (ReturnValue) whose only related
/// test carries a statically contradicted exact-value assertion gains no
/// activation credit from that test's bare owner call — in the full path or
/// the compact path. The baseline-failing call is the inverted repair
/// attempt, not established activation.
#[test]
fn wrongval_only_test_grants_no_activation_credit_on_value_insensitive_seam() -> Result<(), String>
{
    let prod = PathBuf::from("src/main.rs");
    let prod_src = r#"
pub fn capped_charge(cents: u64) -> u64 {
    cents * 2
}
"#;
    let tests = PathBuf::from("tests/main_tests.rs");
    let index = index_from_files(&[
        (prod.clone(), prod_src),
        (
            tests,
            r#"
#[test]
fn charge_asserts_flipped_value() {
    assert_eq!(capped_charge(2_000), 4_001);
}
"#,
        ),
    ])?;
    let seams = inventory_seams_from_index(&[prod], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::ReturnValue)
        .ok_or_else(|| "expected a return value seam for the pure tail owner".to_string())?
        .clone();
    let evidence = evidence_for_seam(&seam, &index);
    if evidence.activate.state == StageState::Yes {
        return Err(format!(
            "a contradicted-only test must not grant activation credit on a value-insensitive seam: {}",
            evidence.activate.summary
        ));
    }
    assert!(
        evidence.activate.summary.contains("withheld"),
        "the activation stage must disclose the withholding: {}",
        evidence.activate.summary
    );
    let compact = compact_evidence_for_seam(&seam, &CompactGripContext::new(&index));
    if compact.activate.state == StageState::Yes {
        return Err(format!(
            "the compact path must not grant activation credit either: {}",
            compact.activate.summary
        ));
    }
    assert_eq!(
        evidence.statically_contradicted_related_tests, 1,
        "the producer count names the contradicted test"
    );
    Ok(())
}

/// The limitation stays honest in the other direction: when the owner is not
/// statically evaluable, the wrong-valued assert keeps today's credit and
/// the gap closes. No fabrication either way.
#[test]
fn non_evaluable_owner_keeps_the_prior_credit() -> Result<(), String> {
    let prod = PathBuf::from("src/main.rs");
    let prod_src = r#"
pub fn discounted_total(amount_cents: u64, discount_threshold_cents: u64) -> u64 {
    if amount_cents >= discount_threshold_cents {
        discount_factor(amount_cents)
    } else {
        amount_cents
    }
}
fn discount_factor(amount_cents: u64) -> u64 { amount_cents * 70 / 100 }
"#;
    let tests = PathBuf::from("tests/main_tests.rs");
    let tests_src = r#"
#[test]
fn boundary_asserts_flipped_value() {
    assert_eq!(discounted_total(5_000, 5_000), 5_000);
}
"#;
    let index = index_from_files(&[(prod, prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/main.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    if evidence.discriminate.state != StageState::Yes {
        return Err(format!(
            "a non-evaluable owner keeps the prior oracle credit: {}",
            evidence.discriminate.summary
        ));
    }
    Ok(())
}

/// Pilot accuracy (mutation spot check, humantime `item_plural`): a boundary
/// reached only through trait dispatch has no observed activation value. The
/// boundary hint stays as guidance, but the seam is `activation_unknown`, not
/// a `weakly_gripped` gap pilot would rank first. Real mutants were caught.
#[test]
fn boundary_with_unobserved_activation_is_activation_unknown_and_keeps_its_hint()
-> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = r#"
use std::fmt;
pub struct Plural(pub u64);
fn suffix(value: u64) -> &'static str {
    if value > 1 { "s" } else { "" }
}
impl fmt::Display for Plural {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "item{}", suffix(self.0))
    }
}
#[cfg(test)]
mod tests {
    use super::Plural;
    #[test]
    fn plural_suffix() {
        assert_eq!(Plural(3).to_string(), "items");
    }
}
"#;
    let index = index_from_files(&[(path.clone(), source)])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "boundary seam must be inventoried".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    let class = crate::analysis::seam_classification::classify_seam(seam, &evidence);
    if evidence.activate.state != StageState::Unknown
        || evidence.missing_discriminators.is_empty()
        || class != SeamGripClass::ActivationUnknown
    {
        return Err(format!(
            "unobserved activation must keep the hint but not grade a weak grip: class={class:?}, activate={:?}, missing={:?}",
            evidence.activate.state, evidence.missing_discriminators
        ));
    }
    Ok(())
}

/// #5577: a `Debug` impl of the `amount > 100` shape, plus `tests/amount.rs`
/// with `test_body` as the body of its one test.
fn debug_impl_case(test_body: &str) -> Result<(StageEvidence, SeamGripClass), String> {
    let test_source =
        format!("use ripr_fixture::Amount;\n#[test] fn renders() {{ {test_body} }}\n");
    unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl Amount { pub fn new(n: u32) -> Self { Amount(n) } pub fn get(&self) -> u32 { self.0 } }\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        ("tests/amount.rs", test_source.as_str()),
    ])
    .map(|(evidence, class)| (evidence.reach, class))
}

#[test]
fn debug_impl_of_a_type_tests_never_debug_format_stays_ungripped() -> Result<(), String> {
    // The test builds and reads `Amount` but never formats it with `{:?}`;
    // `assert_eq!` formats its operands only when it fails.
    let (reach, class) =
        debug_impl_case("let value = Amount::new(150); assert_eq!(value.get(), 150);")?;
    assert_eq!(reach.state, StageState::No, "{reach:?}");
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn debug_impl_of_a_type_a_test_debug_formats_is_opaque() -> Result<(), String> {
    let (reach, class) = debug_impl_case(
        "let text = format!(\"{:?}\", Amount::new(150)); assert_eq!(text, \"large\");",
    )?;
    assert_eq!(reach.state, StageState::Opaque, "{reach:?}");
    assert!(
        reach
            .summary
            .contains("and `renders` (tests/amount.rs:2) uses `{:?}`, which runs `Debug`"),
        "the trait syntax is named: {}",
        reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn display_impl_names_the_syntax_that_runs_it() -> Result<(), String> {
    let (evidence, _) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Display for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test] fn renders() { assert_eq!(Amount(150).to_string(), \"large\"); }\n",
        ),
    ])?;
    assert!(
        evidence
            .reach
            .summary
            .contains("uses `to_string`, which runs `Display`"),
        "{}",
        evidence.reach.summary
    );
    Ok(())
}

#[test]
fn display_delegation_does_not_reach_an_unused_debug_impl() -> Result<(), String> {
    // `Outer::fmt` calls `.fmt(f)`. Name matching reaches every `fmt`, but
    // nothing test-reached debug-formats, so `Inner`'s `Debug` stays a gap.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "struct Inner(u32);\n\
             impl std::fmt::Debug for Inner {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub struct Outer { label: String }\n\
             impl Outer { pub fn new() -> Self { Outer { label: String::new() } } }\n\
             impl std::fmt::Display for Outer {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     self.label.fmt(f)\n\
                 }\n\
             }\n",
        ),
        (
            "tests/outer.rs",
            "use ripr_fixture::Outer;\n\
             #[test] fn renders() { assert_eq!(Outer::new().to_string(), \"\"); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn trait_impl_for_a_primitive_is_opaque_when_test_reached_code_names_the_trait()
-> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub trait Encode { fn encode(&self) -> u8; }\n\
             impl Encode for u32 {\n\
                 fn encode(&self) -> u8 { let amount = *self; if amount > 100 { 1 } else { 0 } }\n\
             }\n\
             pub fn encode_all<T: Encode>(items: &[T]) -> Vec<u8> { items.iter().map(Encode::encode).collect() }\n",
        ),
        (
            "tests/encode.rs",
            "#[test] fn bulk() { let items: [u32; 1] = [150]; assert_eq!(ripr_fixture::encode_all(&items), vec![1]); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence.reach.summary.contains("trait method of `u32`"),
        "{}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn trait_impl_for_a_primitive_stays_ungripped_when_nothing_names_the_trait() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub trait Encode { fn encode(&self) -> u8; }\n\
             impl Encode for u32 {\n\
                 fn encode(&self) -> u8 { let amount = *self; if amount > 100 { 1 } else { 0 } }\n\
             }\n\
             pub fn double(n: u32) -> u32 { n * 2 }\n",
        ),
        (
            "tests/double.rs",
            "#[test] fn doubles() { assert_eq!(ripr_fixture::double(2u32), 4); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn a_test_does_not_call_a_helper_that_shares_its_name() -> Result<(), String> {
    // The test `check`'s own signature is not a call to the helper `check`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub fn check(amount: u32) -> bool { surcharge(amount) }\n\
             fn surcharge(amount: u32) -> bool { amount > 100 }\n\
             pub fn total(n: u32) -> u32 { n + 1 }\n",
        ),
        (
            "tests/total.rs",
            "#[test] fn check() { assert_eq!(ripr_fixture::total(1), 2); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn display_impl_run_through_a_generic_helper_is_opaque() -> Result<(), String> {
    // #6662 review: `render<T: Display>` names no `Amount`, but runs its
    // `Display` for whatever type the test passes.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl Amount { pub fn new(n: u32) -> Self { Amount(n) } }\n\
             impl std::fmt::Display for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub fn render<T: std::fmt::Display>(value: &T) -> String { value.to_string() }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::{Amount, render};\n\
             #[test] fn renders() { let value = Amount::new(150); assert_eq!(render(&value), \"large\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("`render` (src/lib.rs:9) uses `to_string`"),
        "{}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn debug_impl_a_snapshot_macro_formats_is_opaque() -> Result<(), String> {
    let (reach, class) = debug_impl_case("insta::assert_debug_snapshot!(Amount::new(150));")?;
    assert_eq!(reach.state, StageState::Opaque, "{reach:?}");
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn serde_impl_a_test_file_imports_a_format_crate_for_is_opaque() -> Result<(), String> {
    // The test body says only `to_string`; the file's `use` says serde.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl Amount { pub fn new(n: u32) -> Self { Amount(n) } }\n\
             impl serde::Serialize for Amount {\n\
                 fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {\n\
                     let amount = self.0;\n\
                     if amount > 100 { s.serialize_str(\"large\") } else { s.serialize_str(\"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             use serde_json::to_string;\n\
             #[test] fn encodes() { assert_eq!(to_string(&Amount::new(150)).ok(), Some(\"\\\"large\\\"\".into())); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn serde_impl_no_test_serializes_stays_ungripped() -> Result<(), String> {
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl Amount { pub fn new(n: u32) -> Self { Amount(n) } pub fn get(&self) -> u32 { self.0 } }\n\
             impl serde::Serialize for Amount {\n\
                 fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {\n\
                     let amount = self.0;\n\
                     if amount > 100 { s.serialize_str(\"large\") } else { s.serialize_str(\"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test] fn reads() { assert_eq!(Amount::new(150).get(), 150); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn display_impl_a_method_runs_on_self_is_opaque() -> Result<(), String> {
    // #6662 review: `render` calls `self.to_string()` and names no type, but
    // runs `Amount`'s own `Display`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl Amount { pub fn new(n: u32) -> Self { Amount(n) } pub fn render(&self) -> String { self.to_string() } }\n\
             impl std::fmt::Display for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test] fn renders() { assert_eq!(Amount::new(150).render(), \"large\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert!(
        evidence
            .reach
            .summary
            .contains("`render` (src/lib.rs:2) uses `to_string`"),
        "{}",
        evidence.reach.summary
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn debug_impl_of_a_field_type_a_method_formats_is_opaque() -> Result<(), String> {
    // #6662 review: `describe` formats `self.inner`, an `Amount`, without
    // naming it; `Wrapper`'s fields say what it holds.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub struct Wrapper { inner: Amount }\n\
             impl Wrapper { pub fn new(inner: Amount) -> Self { Wrapper { inner } } pub fn describe(&self) -> String { format!(\"{:?}\", self.inner) } }\n",
        ),
        (
            "tests/wrapper.rs",
            "use ripr_fixture::{Amount, Wrapper};\n\
             #[test] fn renders() { assert_eq!(Wrapper::new(Amount(150)).describe(), \"large\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn debug_impl_of_a_parameters_field_type_is_opaque() -> Result<(), String> {
    // #6662 review: `describe` formats `item.inner`, an `Amount`, through a
    // parameter; only `Wrapper` is named.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub struct Wrapper { pub inner: Amount }\n\
             pub fn describe(item: &Wrapper) -> String { format!(\"{:?}\", item.inner) }\n",
        ),
        (
            "tests/wrapper.rs",
            "use ripr_fixture::{Amount, Wrapper, describe};\n\
             #[test] fn renders() { assert_eq!(describe(&Wrapper { inner: Amount(150) }), \"large\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

fn held_depth_case(levels: usize) -> Result<(StageEvidence, SeamGripClass), String> {
    // `Wrapper` holds `Amount` through `levels - 1` intermediate structs;
    // `describe` formats `self.inner` without naming `Amount`.
    let mut source = String::from(
        "pub struct Amount(pub u32);\n\
         impl std::fmt::Debug for Amount {\n\
             fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                 let amount = self.0;\n\
                 if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
             }\n\
         }\n",
    );
    let mut held = String::from("Amount");
    let mut value = String::from("Amount(150)");
    for level in 1..levels {
        source.push_str(&format!(
            "pub struct Level{level} {{ pub inner: {held} }}\n"
        ));
        held = format!("Level{level}");
        value = format!("{held} {{ inner: {value} }}");
    }
    source.push_str(&format!(
        "pub struct Wrapper {{ inner: {held} }}\n\
         impl Wrapper {{ pub fn new(inner: {held}) -> Self {{ Wrapper {{ inner }} }} pub fn describe(&self) -> String {{ format!(\"{{:?}}\", self.inner) }} }}\n"
    ));
    let test = format!(
        "use ripr_fixture::*;\n\
         #[test] fn renders() {{ assert_eq!(Wrapper::new({value}).describe(), \"large\"); }}\n"
    );
    unresolved_reach_case(&[
        ("src/lib.rs", source.as_str()),
        ("tests/wrapper.rs", test.as_str()),
    ])
    .map(|(evidence, class)| (evidence.reach, class))
}

#[test]
fn debug_impl_of_a_type_held_three_levels_down_is_opaque() -> Result<(), String> {
    let (reach, class) = held_depth_case(3)?;
    assert_eq!(reach.state, StageState::Opaque, "{reach:?}");
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

/// #6292: repo mode shares the diff-mode call-identity rule. The only test
/// calls `b::render`, so it neither relates to nor grips the never-called
/// `a::render`, while `b::render` keeps it as a direct owner call.
#[test]
fn a_qualified_call_to_another_modules_function_does_not_grip_the_owner() -> Result<(), String> {
    let source = "pub mod a {\n    pub fn render(x: i32) -> i32 {\n        x + 1\n    }\n}\n\npub mod b {\n    pub fn render(x: i32) -> i32 {\n        x * 2\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn doubles_two() {\n        assert_eq!(b::render(2), 4);\n    }\n}\n";
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), source)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let related_for = |owner_suffix: &str| -> Result<Vec<(String, RelationReason)>, String> {
        let seam = seams
            .iter()
            .find(|seam| seam.owner().ends_with(owner_suffix))
            .ok_or_else(|| format!("seam for {owner_suffix} must be inventoried"))?;
        Ok(evidence_for_seam(seam, &index)
            .related_tests
            .iter()
            .map(|related| (related.test_name.clone(), related.relation_reason))
            .collect())
    };
    let changed = related_for("::a::render")?;
    if changed.iter().any(|(name, _)| name == "doubles_two") {
        return Err(format!(
            "a test of b::render must not relate to a::render: {changed:?}"
        ));
    }
    let rival = related_for("::b::render")?;
    if rival != vec![("doubles_two".to_string(), RelationReason::DirectOwnerCall)] {
        return Err(format!("b::render must keep its direct test: {rival:?}"));
    }
    Ok(())
}

#[test]
fn given_crate_root_owner_when_grip_associates_then_only_its_own_inline_tests_relate()
-> Result<(), String> {
    // #5395: a crate root has no module stem, so `lib.rs` must not pair
    // with another crate's `lib.rs` by name, yet its own inline tests
    // still relate by exact path. Test bodies stay free of owner
    // identifiers so SameTestFile is the only reason that can fire.
    let own_src = "pub fn apply_discount(amount: i32, threshold: i32) -> i32 \
                       { if amount >= threshold { amount - 10 } else { amount } }\n\
                   #[cfg(test)] mod tests { #[test] fn own_smoke() { assert_eq!(1, 1); } }\n";
    let other_src = "#[cfg(test)] mod tests { #[test] fn other_smoke() { assert_eq!(2, 2); } }\n";
    // The owner is the workspace-root crate, so no package prefix scopes
    // the candidates: only module identity keeps the member crate's
    // `lib.rs` tests out.
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/lib.rs"), own_src),
        (PathBuf::from("crates/b/src/lib.rs"), other_src),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let same_file: Vec<&str> = evidence
        .related_tests
        .iter()
        .filter(|grip| grip.relation_reason == RelationReason::SameTestFile)
        .map(|grip| grip.test_name.as_str())
        .collect();
    if same_file != ["own_smoke"] {
        return Err(format!(
            "expected only own_smoke by SameTestFile; got {same_file:?}"
        ));
    }
    Ok(())
}

/// #5335: grade one seam from `files` with both the full and the compact
/// evidence builders, and return the full evidence, its class, and the
/// compact reach state (badges and reports must agree on reach).
fn proximity_reach_case(
    files: &[(&str, &str)],
    production: &str,
    kind: SeamKind,
    expression: &str,
) -> Result<(TestGripEvidence, SeamGripClass, StageState), String> {
    let files: Vec<(PathBuf, &str)> = files
        .iter()
        .map(|(path, source)| (PathBuf::from(path), *source))
        .collect();
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from(production)], &index);
    let seam = seams
        .iter()
        .find(|s| s.kind() == kind && s.expression().contains(expression))
        .ok_or_else(|| format!("{kind:?} seam `{expression}` present in {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    let class = crate::analysis::seam_classification::classify_seam(seam, &evidence);
    let context = CompactGripContext::new(&index);
    let compact = compact_evidence_for_seam(seam, &context);
    Ok((evidence, class, compact.reach.state))
}

const UNCALLED_SIBLING_LIB: &str = "pub struct Size(pub u64);\n\
     impl Size {\n\
         pub fn as_kb(&self) -> f64 {\n\
             self.0 as f64 / 1000.0\n\
         }\n\
         pub fn as_kib(&self) -> f64 {\n\
             self.0 as f64 / 1024.0\n\
         }\n\
     }\n\
     #[cfg(test)]\n\
     mod tests {\n\
         use super::*;\n\
         #[test]\n\
         fn conversions() {\n\
             assert_eq!(Size(2048).as_kib(), 2.0);\n\
         }\n\
         #[test]\n\
         fn zero_size() {\n\
             assert_eq!(Size(0).0, 0);\n\
         }\n\
     }\n";

#[test]
fn called_sibling_stays_strongly_gripped_beside_an_uncalled_one() -> Result<(), String> {
    let (evidence, class, compact_reach) = proximity_reach_case(
        &[("src/lib.rs", UNCALLED_SIBLING_LIB)],
        "src/lib.rs",
        SeamKind::ReturnValue,
        "1024.0",
    )?;
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.test_name == "conversions"
                && test.relation_reason == RelationReason::DirectOwnerCall),
        "fixture: `conversions` calls `as_kib`: {:?}",
        evidence.related_tests
    );
    assert_eq!(
        evidence.reach.state,
        StageState::Yes,
        "{:?}",
        evidence.reach
    );
    assert_eq!(compact_reach, StageState::Yes);
    assert_eq!(class, SeamGripClass::StronglyGripped, "{evidence:?}");
    // #5335 review round 2: the Yes summary names only tests whose relation
    // establishes reach; the same-file `zero_size` test must not be listed
    // as reaching `as_kib`.
    assert!(
        evidence.reach.summary.contains("conversions"),
        "{}",
        evidence.reach.summary
    );
    assert!(
        !evidence.reach.summary.contains("zero_size"),
        "{}",
        evidence.reach.summary
    );
    Ok(())
}

#[test]
fn debug_impl_of_a_type_held_four_levels_down_stays_ungripped() -> Result<(), String> {
    // #6662 review: `HELD_TYPE_DEPTH` stops at three levels, a narrowing the
    // spec names.
    let (reach, class) = held_depth_case(4)?;
    assert_eq!(reach.state, StageState::No, "{reach:?}");
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn given_mod_rs_owner_when_grip_associates_then_module_identity_decides_same_test_file()
-> Result<(), String> {
    // #5395: `serialize/mod.rs` is module `serialize`. Its companion
    // `tests/serialize.rs` relates; another module's `tokenizer/mod.rs`
    // inline tests do not, although both files are named `mod.rs`.
    let owner_src = "pub fn apply_discount(amount: i32, threshold: i32) -> i32 \
                         { if amount >= threshold { amount - 10 } else { amount } }\n";
    let tokenizer_src =
        "#[cfg(test)] mod tests { #[test] fn tokenizer_smoke() { assert_eq!(2, 2); } }\n";
    let companion_src = "#[test] fn companion_smoke() { assert_eq!(3, 3); }\n";
    let files: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from("src/serialize/mod.rs"), owner_src),
        (PathBuf::from("src/tokenizer/mod.rs"), tokenizer_src),
        (PathBuf::from("tests/serialize.rs"), companion_src),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/serialize/mod.rs")], &index);
    let predicate = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    let same_file: Vec<&str> = evidence
        .related_tests
        .iter()
        .filter(|grip| grip.relation_reason == RelationReason::SameTestFile)
        .map(|grip| grip.test_name.as_str())
        .collect();
    if same_file != ["companion_smoke"] {
        return Err(format!(
            "expected only companion_smoke by SameTestFile; got {same_file:?}"
        ));
    }
    Ok(())
}

#[test]
fn uncalled_sibling_with_only_same_file_tests_has_no_static_path() -> Result<(), String> {
    let (evidence, class, compact_reach) = proximity_reach_case(
        &[("src/lib.rs", UNCALLED_SIBLING_LIB)],
        "src/lib.rs",
        SeamKind::ReturnValue,
        "1000.0",
    )?;
    // The same-file tests carry exact-value oracles, so before #5335 they
    // supplied `reach: yes` and the strong oracle to a function none of
    // them calls.
    assert!(
        !evidence.related_tests.is_empty()
            && evidence
                .related_tests
                .iter()
                .all(|test| test.relation_reason == RelationReason::SameTestFile),
        "fixture: only same-file tests relate to `as_kb`: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert!(
        evidence
            .reach
            .summary
            .contains("No test is seen calling as_kb"),
        "{}",
        evidence.reach.summary
    );
    assert_eq!(compact_reach, StageState::No);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn debug_callee_deferred_until_a_later_root_uses_its_syntax_is_opaque() -> Result<(), String> {
    // #6662 review: `Outer`'s `.fmt(f)` reaches `Hidden`'s `Debug::fmt`
    // before any `{:?}` is seen, so it waits; `Second`'s `Display`, reached
    // in the same round, formats its `Hidden` field with `{:?}`, and the
    // retry then reaches it. No reached body names `Hidden`, so it never
    // becomes a dispatch root itself.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Hidden(pub u32);\n\
             impl std::fmt::Debug for Hidden {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub struct Second { hidden: Hidden }\n\
             impl std::fmt::Display for Second {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, \"{:?}\", self.hidden) }\n\
             }\n\
             pub struct Outer(pub u32);\n\
             impl std::fmt::Display for Outer {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { self.0.fmt(f) }\n\
             }\n",
        ),
        (
            "tests/outer.rs",
            "use ripr_fixture::Outer;\n\
             #[test] fn renders() { assert_eq!(Outer(150).to_string(), \"150\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn uncalled_sibling_named_by_a_doctest_keeps_weak_reach() -> Result<(), String> {
    // A doc example may call `as_kb`; ripr does not index doctests, so the
    // shared diff-mode rule keeps reach undecided rather than claiming a gap.
    let lib = format!(
        "//! ```\n//! assert_eq!(Size(2000).as_kb(), 2.0);\n//! ```\n{UNCALLED_SIBLING_LIB}"
    );
    let (evidence, class, compact_reach) = proximity_reach_case(
        &[("src/lib.rs", lib.as_str())],
        "src/lib.rs",
        SeamKind::ReturnValue,
        "1000.0",
    )?;
    assert_eq!(
        evidence.reach.state,
        StageState::Weak,
        "{:?}",
        evidence.reach
    );
    assert_eq!(compact_reach, StageState::Weak);
    assert_ne!(class, SeamGripClass::StronglyGripped);
    assert_ne!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn debug_impl_a_method_does_not_hold_stays_ungripped() -> Result<(), String> {
    // Negative control: `describe` formats a `u32` field, so building an
    // `Amount` elsewhere does not run `Amount`'s `Debug`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub struct Counter { count: u32 }\n\
             impl Counter { pub fn new(count: u32) -> Self { Counter { count } } pub fn describe(&self) -> String { format!(\"{:?}\", self.count) } }\n",
        ),
        (
            "tests/counter.rs",
            "use ripr_fixture::{Amount, Counter};\n\
             #[test] fn renders() { let _amount = Amount(150); assert_eq!(Counter::new(3).describe(), \"3\"); }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn display_impl_another_display_impl_delegates_to_is_opaque() -> Result<(), String> {
    // #6662 review: `Outer`'s `Display` passes its gate through `to_string`
    // and delegates to `Inner`'s, which no test-reached body names.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Inner(pub u32);\n\
             impl std::fmt::Display for Inner {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub struct Outer(pub Inner);\n\
             impl std::fmt::Display for Outer {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { self.0.fmt(f) }\n\
             }\n\
             pub fn describe(outer: &Outer) -> String { outer.to_string() }\n",
        ),
        (
            "tests/outer.rs",
            "use ripr_fixture::{describe, Outer};\n\
             #[test] fn renders() { assert_eq!(describe(&Outer(ripr_fixture::Inner(150))), \"large\"); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn partial_ord_impl_a_test_compares_without_spaces_is_opaque() -> Result<(), String> {
    // #6662 review: `Amount(1)<Amount(2)` runs `PartialOrd` as much as a
    // spaced `<` does.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "#[derive(PartialEq)]\n\
             pub struct Amount(pub u32);\n\
             impl PartialOrd for Amount {\n\
                 fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {\n\
                     let amount = self.0;\n\
                     if amount > 100 { None } else { Some(amount.cmp(&other.0)) }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test] fn ordered() { assert!(Amount(1)<Amount(2)); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn partial_eq_impl_a_test_looks_up_in_a_hash_map_is_opaque() -> Result<(), String> {
    // #6662 review: a `HashMap` lookup compares keys with `PartialEq`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "#[derive(Hash, Eq)]\n\
             pub struct Amount(pub u32);\n\
             impl PartialEq for Amount {\n\
                 fn eq(&self, other: &Self) -> bool {\n\
                     let amount = self.0;\n\
                     if amount > 100 { false } else { amount == other.0 }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             use std::collections::HashMap;\n\
             #[test] fn found() { let mut m = HashMap::new(); m.insert(Amount(1), 1); assert!(m.get(&Amount(1)).is_some()); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn debug_impl_a_should_panic_test_formats_in_its_panic_is_opaque() -> Result<(), String> {
    // #6662 review: a `#[should_panic]` test passes by panicking, so its
    // panic message formats `Amount` with `Debug`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test]\n\
             #[should_panic]\n\
             fn reports() { panic!(\"{:?}\", Amount(150)); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn debug_impl_a_passing_test_formats_only_in_its_panic_stays_ungripped() -> Result<(), String> {
    // Negative control: without `#[should_panic]` the panic message formats
    // only when the test fails.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl Amount { pub fn get(&self) -> u32 { self.0 } }\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test]\n\
             fn reports() { let a = Amount(150); if a.get() != 150 { panic!(\"{:?}\", a); } }\n",
        ),
    ])?;
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

#[test]
fn debug_impl_a_catch_unwind_test_formats_in_its_panic_is_opaque() -> Result<(), String> {
    // #6662 review: a comment line above `catch_unwind` must not hide it,
    // and the caught panic formats `Amount` with `Debug`.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::Amount;\n\
             #[test]\n\
             fn reports() {\n\
                 // the panic below is expected\n\
                 let caught = std::panic::catch_unwind(|| panic!(\"{:?}\", Amount(150)));\n\
                 assert!(caught.is_err());\n\
             }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn debug_impl_production_code_a_should_panic_test_reaches_formats_is_opaque() -> Result<(), String>
{
    // A `#[should_panic]` test passes through `check`'s panic, whose message
    // formats `Amount` with `Debug`; the test's own body formats nothing.
    let (evidence, class) = unresolved_reach_case(&[
        (
            "src/lib.rs",
            "pub struct Amount(pub u32);\n\
             impl std::fmt::Debug for Amount {\n\
                 fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n\
                     let amount = self.0;\n\
                     if amount > 100 { write!(f, \"large\") } else { write!(f, \"small\") }\n\
                 }\n\
             }\n\
             pub fn check(value: &Amount) { if value.0 != 0 { panic!(\"bad {:?}\", value as &Amount); } }\n",
        ),
        (
            "tests/amount.rs",
            "use ripr_fixture::{check, Amount};\n\
             #[test]\n\
             #[should_panic]\n\
             fn rejects() { check(&Amount(150)); }\n",
        ),
    ])?;
    assert_eq!(
        evidence.reach.state,
        StageState::Opaque,
        "{:?}",
        evidence.reach
    );
    assert_eq!(class, SeamGripClass::Opaque);
    Ok(())
}

#[test]
fn asserted_token_affinity_alone_does_not_reach_a_function_owner() -> Result<(), String> {
    // atuin `context.rs:72`-shaped: an unrelated test asserts a field the
    // predicate also reads, but never calls `history_allowed`.
    let (evidence, class, compact_reach) = proximity_reach_case(
        &[
            (
                "src/capability.rs",
                "pub struct Capabilities { pub enable_history_output: bool }\n\
                 pub fn history_allowed(daemon_enabled: bool, caps: &Capabilities) -> bool {\n\
                     daemon_enabled && caps.enable_history_output\n\
                 }\n",
            ),
            (
                "tests/settings.rs",
                "use ripr_fixture::capability::Capabilities;\n\
                 #[test]\n\
                 fn defaults_enable_history_output() {\n\
                     let caps = Capabilities { enable_history_output: true };\n\
                     assert_eq!(caps.enable_history_output, true);\n\
                 }\n",
            ),
        ],
        "src/capability.rs",
        SeamKind::PredicateBoundary,
        "daemon_enabled && caps.enable_history_output",
    )?;
    assert!(
        !evidence.related_tests.is_empty()
            && evidence
                .related_tests
                .iter()
                .all(|test| { test.relation_reason == RelationReason::AssertionTargetAffinity }),
        "fixture: the test relates only by asserted-token affinity: {:?}",
        evidence.related_tests
    );
    assert_eq!(evidence.reach.state, StageState::No, "{:?}", evidence.reach);
    assert_eq!(compact_reach, StageState::No);
    assert_eq!(class, SeamGripClass::Ungripped);
    Ok(())
}

/// #7415: repository and compact evidence cannot promote unique inherent
/// method names without a real, still-visible receiver declaration.
#[test]
fn unique_inherent_receiver_refuses_decoys_in_full_and_compact_repo_evidence() -> Result<(), String>
{
    let owner = r#"use std::collections::BTreeMap;
pub(crate) enum JsonValue { Object(BTreeMap<String, i32>), Null }
impl JsonValue {
    pub(crate) fn as_object(&self) -> Option<&BTreeMap<String, i32>> {
        match self { Self::Object(value) => Some(value), _ => None }
    }
}
trait ForeignView { fn as_object(&self) -> Option<()> { None } }
impl<T> ForeignView for T {}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn actual_object() {
        let value = JsonValue::Object(BTreeMap::from([("key".to_owned(), 1)]));
        assert_eq!(value.as_object().unwrap().len(), 1);
    }
    #[test] fn actual_null() {
        let value = JsonValue::Null;
        assert_eq!(value.as_object(), None);
    }
    #[test] fn actual_null_after_expired_shadow() {
        let value = JsonValue::Null;
        { let value = serde_json::Value::Null; let _ = value; }
        assert_eq!(value.as_object(), None);
    }
    #[test] fn wrong_json_type() {
        let value = serde_json::json!({"key": 1});
        DECOY
    }
    fn actual_reader_as_object() -> usize {
        let value = JsonValue::Object(BTreeMap::from([("key".to_owned(), 1)]));
        value.as_object().unwrap().len()
    }
    #[test] fn mixed_valid_helper_and_wrong_direct() {
        let serialized = serde_json::json!({"key": 1});
        assert_eq!(serialized.as_object().unwrap().len(), 1);
        assert_eq!(actual_reader_as_object(), 1);
    }
}
"#;
    let foreign = r#"fn main() {}
#[cfg(test)] mod tests {
    #[test] fn unrelated_main_json_object() {
        let serialized = serde_json::json!({"key": 1});
        assert_eq!(serialized.as_object().unwrap().len(), 1);
    }
}
"#;
    for decoy in [
        "let value = JsonValue::Null;\n        assert_eq!({ struct value; value.as_object() }, None);",
        "let value = JsonValue::Null;\n        assert_eq!({ struct value(); value.as_object() }, None);",
        "let value = JsonValue::Null;\n        assert_eq!({ enum JsonValue { Null } JsonValue::Null.as_object() }, None);",
        "let value = JsonValue::Null;\n        assert_eq!({ type JsonValue = serde_json::Value; JsonValue::Null.as_object() }, None);",
        "let value = JsonValue::Null;\n        assert_eq!({ fn ripr_receiver_operand(value: serde_json::Value) -> Option<()> { value.as_object(); None } None::<()> }, None);",
        "let value = JsonValue::Null;\n        assert_eq!({ struct value; impl value { fn as_object(&self) -> Option<()> { None } } value.as_object() }, None);",
        "assert_eq!(value.as_object().unwrap().len(), 1);",
        "assert_eq!(value.as_object().unwrap().len(), 1); // JsonValue::as_object()",
        "{ let value = JsonValue::Null; assert!(matches!(value, JsonValue::Null)); }\n        assert_eq!(value.as_object().unwrap().len(), 1);",
        "let value = JsonValue::Null;\n        let mut values = Some(serde_json::json!({\"key\": 1}));\n        while let Some(value) = values.take() { assert_eq!(value.as_object().unwrap().len(), 1); }",
        "let value = JsonValue::Null;\n        { const value: serde_json::Value = serde_json::Value::Null; assert_eq!(value.as_object(), None); }",
        "let value = JsonValue::Null;\n        mod foreign { pub static value: serde_json::Value = serde_json::Value::Null; }\n        { use foreign::value; assert_eq!(value.as_object(), None); }",
        "let value = JsonValue::Null;\n        assert_eq!({ const value: serde_json::Value = serde_json::Value::Null; value.as_object() }, None);",
    ] {
        let source = owner.replace("DECOY", decoy);
        let path = PathBuf::from("src/reader.rs");
        let index = index_from_files(&[
            (path.clone(), source.as_str()),
            (PathBuf::from("src/main.rs"), foreign),
            (
                PathBuf::from("xtask/main.rs"),
                "#[path = \"../src/reader.rs\"] mod reader; fn main() {}",
            ),
        ])?;
        let seams: Vec<_> = inventory_seams_from_index(&[path], &index)
            .into_iter()
            .filter(|seam| seam.owner() == "src/reader.rs::impl JsonValue::as_object")
            .collect();
        assert_eq!(seams.len(), 4, "private seams stay nonempty and complete");
        let context = CompactGripContext::new(&index);
        for seam in &seams {
            assert!(seam.owner().ends_with("::as_object"));
            let full = evidence_for_seam(seam, &index);
            let compact = find_related_tests_with_context(seam, &context);
            let full_rows: BTreeMap<_, _> = full
                .related_tests
                .iter()
                .map(|test| (test.test_name.as_str(), test.relation_reason))
                .collect();
            let compact_rows: BTreeMap<_, _> = compact
                .iter()
                .map(|(test, reason)| (test.test.name.as_str(), *reason))
                .collect();
            assert_eq!(full_rows, compact_rows, "full/compact relationship parity");
            for actual in [
                "actual_object",
                "actual_null",
                "actual_null_after_expired_shadow",
            ] {
                assert_eq!(
                    full_rows.get(actual),
                    Some(&RelationReason::DirectOwnerCall),
                    "{decoy}: {full_rows:?}"
                );
            }
            assert!(
                full_rows.contains_key("wrong_json_type"),
                "retain the operand decoy: {full_rows:?}"
            );
            for wrong in ["wrong_json_type", "unrelated_main_json_object"] {
                assert!(
                    !matches!(
                        full_rows.get(wrong),
                        Some(RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall)
                    ),
                    "{decoy}: {full_rows:?}"
                );
            }
            assert_eq!(
                full_rows.get("mixed_valid_helper_and_wrong_direct"),
                Some(&RelationReason::HelperOwnerCall),
                "the genuine helper survives its caller's wrong direct receiver"
            );
            let compact_evidence = compact_evidence_for_seam(seam, &context);
            assert_eq!(full.reach.state, compact_evidence.reach.state);
        }
    }
    Ok(())
}

#[test]
fn public_inherent_receiver_keeps_cross_target_full_and_compact_repo_evidence() -> Result<(), String>
{
    let source = "pub struct PublicReader { pub size: u32 }\nimpl PublicReader {\n    pub fn object_size(&self) -> u32 { self.size + 1 }\n}\n";
    let test = "use memory_fixture::PublicReader;\n#[test]\nfn public_inherent_owner_call() {\n    let value = PublicReader { size: 1 };\n    assert_eq!(value.object_size(), 2);\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[
        (path.clone(), source),
        (PathBuf::from("tests/public_library.rs"), test),
    ])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.owner().ends_with("::object_size") && seam.kind() == SeamKind::ReturnValue
        })
        .ok_or("public inherent method return seam must exist")?;
    let full = evidence_for_seam(seam, &index);
    assert!(
        full.related_tests
            .iter()
            .any(|test| test.test_name == "public_inherent_owner_call"
                && test.relation_reason == RelationReason::DirectOwnerCall)
    );
    let context = CompactGripContext::new(&index);
    let compact = find_related_tests_with_context(seam, &context);
    assert!(compact.iter().any(
        |(test, reason)| test.test.name == "public_inherent_owner_call"
            && *reason == RelationReason::DirectOwnerCall
    ));
    Ok(())
}

/// #7966: the real fixture's manifest/source authority survives observation
/// binding, and both detailed and compact producers keep the same decision.
#[test]
fn field_projected_collection_repo_seam_retains_indexed_target() -> Result<(), String> {
    for (case, expected) in [
        ("tuple", StageState::Yes),
        ("named", StageState::Yes),
        ("plain", StageState::Yes),
        ("wrong_field", StageState::Weak),
        ("wrong_receiver", StageState::Weak),
        ("rebound", StageState::Weak),
        ("mutated", StageState::Weak),
        ("raw_mutated", StageState::Weak),
        ("raw_rebound", StageState::Weak),
        ("alias", StageState::Weak),
        ("ambiguous", StageState::Weak),
        ("guarded", StageState::Weak),
        ("unrelated", StageState::Weak),
        ("computed_expected", StageState::Weak),
        ("custom_equality", StageState::Weak),
        ("coerced_equality", StageState::Weak),
        ("constructor_shadow", StageState::Weak),
        ("qualified_vec", StageState::Yes),
        ("root_shadow", StageState::Weak),
        ("raw_type_alias", StageState::Weak),
        ("raw_imported_vec", StageState::Weak),
        ("imported_constructor", StageState::Weak),
        ("macro_constructor", StageState::Weak),
        ("proc_constructor", StageState::Weak),
    ] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../fixtures/collection_argument_{case}/input"));
        let file = PathBuf::from("src/lib.rs");
        let index = build_index(&root, std::slice::from_ref(&file))?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&file), &index);
        let seam = seams
            .iter()
            .find(|seam| {
                seam.kind() == SeamKind::SideEffect
                    && seam.expression().trim().trim_end_matches(';') == "v.push(x * 1)"
            })
            .ok_or_else(|| format!("{case}: missing actual push seam"))?;
        let evidence = evidence_for_seam(seam, &index);
        // Negative fixtures still contain a strong literal equality. It must
        // never become a matching collection oracle through another projection.
        assert_eq!(
            evidence.discriminate.state, expected,
            "{case}: {evidence:?}"
        );
        assert_eq!(evidence.related_tests.len(), 1, "{case}");
        let related = &evidence.related_tests[0];
        let target = related
            .test_target
            .as_ref()
            .ok_or_else(|| format!("{case}: indexed test target was lost"))?;
        assert_eq!(
            target.symbol_id().0,
            "src/lib.rs::tests::records_into_the_bag",
            "{case}"
        );
        assert_eq!(target.file(), Path::new("src/lib.rs"), "{case}");
        assert_eq!(target.test_kind(), TestKind::InlineUnit, "{case}");
        assert_eq!(target.relation(), RelationReason::DirectOwnerCall, "{case}");
        let context = CompactGripContext::new(&index);
        let compact = compact_evidence_for_seam(seam, &context);
        assert_eq!(
            compact.discriminate.state, expected,
            "{case}: compact consumer"
        );
    }
    Ok(())
}

#[test]
fn named_call_scan_sees_calls_after_an_earlier_line_comment() {
    // The single-line stripper truncated a whole body at its first `//`.
    for (body, expected) in [
        ("// delegates\nfn wrapper() {\n    compute(1);\n}\n", true),
        ("fn wrapper() {\n    // compute(1);\n}\n", false),
        ("fn wrapper() {\n    let s = \"compute(1)\";\n}\n", false),
        ("fn compute() {}\n", false),
    ] {
        assert_eq!(
            call_text_contains_named_call(body, "compute"),
            expected,
            "{body}"
        );
    }
}

// #7415: index-backed oracles for the bounded inherent-receiver rule.
fn receiver_rule_parts(source: &str, call: &str) -> Result<(FixtureIndex, String), String> {
    let source = format!("{source}\n#[test]\nfn t() {{\n    {call}\n}}\n");
    Ok((
        index_from_files(&[(PathBuf::from("src/lib.rs"), &source)])?,
        source,
    ))
}

fn receiver_resolves(source: &str, call: &str) -> Result<bool, String> {
    let (index, _) = receiver_rule_parts(source, call)?;
    let find = |name: &str| {
        index
            .functions()
            .iter()
            .find(|f| f.name == name && f.item.has_self_param)
    };
    let owner = find("area").ok_or("missing owner")?;
    let caller = index
        .tests()
        .iter()
        .find(|t| t.name == "t")
        .ok_or("missing test")?;
    Ok(crate::analysis::classify::inherent_owner_call_resolves(
        caller, owner, &index,
    ))
}

/// `Site { v }` with `area(&self)`, then `$items` inside the same impl.
macro_rules! site {
    ($items:literal) => {
        concat!(
            "pub struct Site { v: u32 }\npub struct Cache;\npub struct Foreign;\n",
            "impl Site { pub fn area(&self) -> u32 { self.v } ",
            $items
        )
    };
}

#[test]
#[rustfmt::skip]
fn inherent_receiver_constructors_need_indexed_declarations() -> Result<(), String> {
    let bound = "let s = Site::make();\n    assert_eq!(s.area(), 1);";
    for (source, call, expected) in [
        // Factory return type: Self/Site admit; wrappers, async, self, foreign
        // types, a type parameter named Site and where/inline bounds refuse.
        (site!("pub fn make() -> Self { Site { v: 1 } } }"), bound, true),
        (site!("pub fn make() -> Site { Site { v: 1 } } }"), bound, true),
        (site!("pub fn make() -> Result<Self, ()> { todo!() } }"), bound, false),
        (site!("pub async fn make() -> Self { Site { v: 1 } } }"), bound, false),
        (site!("pub fn make(&self) -> Self { Site { v: 1 } } }"), bound, false),
        (site!("pub fn make() -> Foreign { Foreign } }"), bound, false),
        (site!("pub fn make<Site>() -> Site { todo!() } }"), bound, false),
        (site!("pub fn make<F>(f: F) -> Foreign where F: Fn() -> Self { f(); Foreign } }"), bound, false),
        (site!("pub fn make<F: Fn() -> Self>(f: F) -> Foreign { f(); Foreign } }"), bound, false),
        (site!("pub fn make() -> Self { Site { v: 1 } } } impl Site { pub fn make() -> Foreign { Foreign } }"), bound, false),
        (site!("pub fn make() -> Self { Site { v: 1 } } }"), "assert_eq!(Other::make().area(), 1);", false),
        // Constructor-sounding names return a foreign type; qualified paths.
        (site!("pub fn new() -> Self { Site { v: 1 } } pub fn with_x() -> Self { Site { v: 1 } } pub fn from_parts(v: u32) -> Site { Site { v } } pub fn with_cache() -> Cache { Cache } pub fn new_cache() -> Cache { Cache } pub fn from_cache(_v: u32) -> Cache { Cache } }"), "assert_eq!(Site::new().area(), 1);", true),
        (site!("pub fn with_x() -> Self { Site { v: 1 } } }"), "assert_eq!(Site::with_x().area(), 1);", true),
        (site!("pub fn from_parts(v: u32) -> Site { Site { v } } }"), "assert_eq!(Site::from_parts(1).area(), 1);", true),
        (site!("}"), "assert_eq!(Site { v: 1 }.area(), 1);", true),
        (site!("pub fn with_cache() -> Cache { Cache } }"), "assert_eq!(Site::with_cache().area(), 1);", false),
        (site!("pub fn new_cache() -> Cache { Cache } }"), "assert_eq!(Site::new_cache().area(), 1);", false),
        (site!("pub fn from_cache(_v: u32) -> Cache { Cache } }"), "assert_eq!(Site::from_cache(1).area(), 1);", false),
        (site!("pub fn new() -> Self { Site { v: 1 } } }"), "assert_eq!(foreign::Site::new().area(), 1);", false),
        (site!("}"), "assert_eq!(foreign::Site { v: 1 }.area(), 1);", false),
        (site!("pub fn with_x() -> Self { Site { v: 1 } } }"), "assert_eq!(crate::foreign::Site::with_x().area(), 1);", false),
        (site!("}"), "assert_eq!(Site::missing().area(), 1);", false),
        // Default / From need positive impl or derive evidence.
        ("#[derive(Default)]\npub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }", "assert_eq!(Site::default().area(), 1);", true),
        ("pub struct Site { v: u32 }\nimpl Default for Site { fn default() -> Self { Site { v: 1 } } }\nimpl Site { pub fn area(&self) -> u32 { self.v } }", "assert_eq!(Site::default().area(), 1);", true),
        ("pub struct Site { v: u32 }\nimpl From<u8> for Site { fn from(v: u8) -> Self { Site { v: v.into() } } }\nimpl Site { pub fn area(&self) -> u32 { self.v } }", "assert_eq!(Site::from(1).area(), 1);", true),
        (site!("}"), "assert_eq!(Site::default().area(), 1);", false),
        (site!("}"), "assert_eq!(Site::from(1).area(), 1);", false),
        (site!("pub fn default() -> Cache { Cache } }"), "assert_eq!(Site::default().area(), 1);", false),
        (site!("pub fn default() -> Self { Site { v: 1 } } }"), "assert_eq!(Site::default().area(), 1);", true),
        ("#[derive(Default)]\npub struct Cache;\npub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }", "assert_eq!(Site::default().area(), 1);", false),
        ("pub struct Cache;\nimpl From<u8> for Cache { fn from(_v: u8) -> Self { Cache } }\npub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }", "assert_eq!(Site::from(1).area(), 1);", false),
        ("#[derive(Default)]\npub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }", "assert_eq!(foreign::Site::default().area(), 1);", false),
        // Generic owner: turbofish and inherent factory on `Site<T>`.
        ("pub struct Site<T> { v: T }\nimpl<T> Site<T> { pub fn new(v: T) -> Self { Site { v } } pub fn area(&self) -> u32 { 1 } }", "assert_eq!(Site::<u8>::new(1).area(), 1);", true),
        ("pub struct Site<T> { v: T }\nimpl<T> Site<T> { pub fn new(v: T) -> Self { Site { v } } pub fn area(&self) -> u32 { 1 } }", "assert_eq!(Site::new(1).area(), 1);", true),
        // Free fixture function returning the owner type, and its refusals.
        (concat!(site!("}"), "\nfn fixture() -> Site { Site { v: 1 } }"), "assert_eq!(fixture().area(), 1);", true),
        (concat!(site!("}"), "\nfn fixture() -> Site { Site { v: 1 } }"), "let s = fixture();\n    assert_eq!(s.area(), 1);", true),
        (concat!(site!("}"), "\nfn fixture() -> Cache { Cache }"), "assert_eq!(fixture().area(), 1);", false),
        (concat!(site!("}"), "\nasync fn fixture() -> Site { Site { v: 1 } }"), "assert_eq!(fixture().area(), 1);", false),
        (site!("}"), "assert_eq!(fixture().area(), 1);", false),
        (concat!(site!("}"), "\nfn fixture() -> Site { Site { v: 1 } }\nmod other { pub fn fixture() -> super::Cache { super::Cache } }"), "assert_eq!(fixture().area(), 1);", false),
        (concat!(site!("}"), "\nfn fixture() -> Site { Site { v: 1 } }"), "let fixture = || 0;\n    assert_eq!(fixture().area(), 1);", false),
        // Bare unit struct is a value only when verified; a constant is not.
        ("pub struct Site;\nimpl Site { pub fn area(&self) -> u32 { 1 } }", "assert_eq!(Site.area(), 1);", true),
        ("pub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }\npub struct Cache;\nimpl Cache { pub fn area(&self) -> u32 { 1 } }\npub const Site: Cache = Cache;", "assert_eq!(Site.area(), 1);", false),
        ("pub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }\npub struct Cache;\npub const Site: Cache = Cache;", "let s = Site;\n    assert_eq!(s.area(), 1);", false),
        ("pub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }\npub enum E { Site }", "use E::Site;\n    assert_eq!(Site.area(), 1);", false),
        ("pub struct Site;\nimpl Site { pub fn area(&self) -> u32 { 1 } }", "use ext::Other as Site;\n    assert_eq!(Site.area(), 1);", false),
        // A `use` in the test body can rebind the free-fixture head.
        (concat!(site!("}"), "\nfn fixture() -> Site { Site { v: 1 } }"), "use ext::fixture;\n    assert_eq!(fixture().area(), 1);", false),
        (concat!(site!("}"), "\nfn fixture() -> Site { Site { v: 1 } }"), "use ext::*;\n    assert_eq!(fixture().area(), 1);", false),
    ] {
        assert_eq!(receiver_resolves(source, call)?, expected, "{call} over {source}");
    }
    Ok(())
}

/// An injected rstest fixture reaches the test as a typed parameter. Only a
/// plain, unqualified, unshadowed owner type is the nominal owner.
#[test]
fn inherent_receiver_typed_parameter_names_the_owner_only_for_a_plain_type() -> Result<(), String> {
    let used = "assert_eq!(s.area(), 1);";
    for (params, call, expected) in [
        ("s: Site", used, true),
        ("mut s: Site", used, true),
        ("s: &Site", used, true),
        ("s: &mut Site", used, true),
        // One borrow level only: stacked borrows and lifetimes are refused.
        ("s: &&Site", used, false),
        ("s: &mut &Site", used, false),
        ("s: &'static Site", used, false),
        ("s: Cache", used, false),
        ("s: foreign::Site", used, false),
        ("s: Box<Site>", used, false),
        ("s: impl Into<Site>", used, false),
        ("other: Site", used, false),
        (
            "s: Site",
            "let s = Foreign;\n    assert_eq!(s.area(), 1);",
            false,
        ),
        (
            "s: Site",
            "if let Some(s) = ext() {\n        assert_eq!(s.area(), 1);\n    }",
            false,
        ),
        (
            "s: Site",
            "let f = |s: Cache| s.area();\n    f(Cache);",
            false,
        ),
        // `prefix|params`: a type parameter named like the owner, or an
        // import that rebinds the owner name, is not the nominal owner.
        ("<Site: Tr>|s: Site", used, false),
        ("use ext::Site;|s: Site", used, false),
        ("use ext::Other as Site;|s: Site", used, false),
        ("use ext::*;|s: Site", used, false),
        ("mod inner { pub struct Site; }|s: Site", used, false),
        ("trait Site {}|s: Site", used, false),
        ("mod tests { use super::*; }|s: Site", used, true),
        ("mod a { mod b { use super::*; } }|s: Site", used, false),
    ] {
        let (prefix, params) = params.split_once('|').unwrap_or(("", params));
        let (imports, generics) = if !prefix.starts_with('<') {
            (prefix, "")
        } else {
            ("", prefix)
        };
        let source = format!(
            "{}\n{imports}\n#[test]\nfn t{generics}({params}) {{\n    {call}\n}}\n",
            site!("}")
        );
        let index = index_from_files(&[(PathBuf::from("src/lib.rs"), &source)])?;
        let owner = index
            .functions()
            .iter()
            .find(|f| f.name == "area" && f.item.has_self_param)
            .ok_or("missing owner")?;
        let caller = index
            .tests()
            .iter()
            .find(|t| t.name == "t")
            .ok_or("missing test")?;
        assert_eq!(
            crate::analysis::classify::inherent_owner_call_resolves(caller, owner, &index),
            expected,
            "{prefix} {params} / {call}"
        );
    }
    Ok(())
}

/// `Site::default()` is credited by a `#[derive(Default)]` declared once in
/// the test's own file even when sibling files also spell the type, but not
/// when that file lacks the derive, declares the type twice or imports it.
#[test]
fn inherent_receiver_default_derive_is_read_from_the_test_file() -> Result<(), String> {
    let owner_file = |declaration: &str| {
        format!(
            "{declaration}\nimpl Site {{ pub fn area(&self) -> u32 {{ 1 }} }}\n\
             #[test]\nfn t() {{\n    assert_eq!(Site::default().area(), 1);\n}}\n"
        )
    };
    let derived = "#[derive(Default)]\npub struct Site { v: u32 }";
    for (own, sibling, expected) in [
        (owner_file(derived), derived, true),
        (owner_file(derived), "pub struct Site;", true),
        (owner_file("pub struct Site { v: u32 }"), derived, false),
        (
            owner_file(&format!("{derived}\nmod inner {{ {derived} }}")),
            derived,
            false,
        ),
        (
            owner_file(&format!("use ext::Site;\n{derived}")),
            derived,
            false,
        ),
        (
            owner_file(&format!("use ext::*;\n{derived}")),
            derived,
            false,
        ),
        (
            owner_file(&format!(
                "type Site = ext::Real;\nmod inner {{ {derived} }}"
            )),
            derived,
            false,
        ),
        (
            owner_file(&format!("mod fixtures {{ {derived} }}")),
            derived,
            false,
        ),
    ] {
        let index = index_from_files(&[
            (PathBuf::from("src/lib.rs"), &own),
            (PathBuf::from("src/other.rs"), sibling),
        ])?;
        let owner = index
            .functions()
            .iter()
            .find(|f| f.name == "area" && f.item.has_self_param)
            .ok_or("missing owner")?;
        let caller = index
            .tests()
            .iter()
            .find(|t| t.name == "t")
            .ok_or("missing test")?;
        assert_eq!(
            crate::analysis::classify::inherent_owner_call_resolves(caller, owner, &index),
            expected,
            "{own} / {sibling}"
        );
    }
    Ok(())
}

/// The file-local claims speak of the test file's root type, so they bind the
/// probed owner only when its `impl` is a root item of that file (#11000).
#[test]
fn inherent_receiver_file_local_credit_needs_a_root_owner_impl() -> Result<(), String> {
    let nested_owner = "mod other { impl super::Site { pub fn area(&self) -> u32 { 1 } } }";
    for (source, expected) in [
        (
            "#[derive(Default)]\npub struct Site { v: u32 }\n\
             mod other { #[derive(Default)] pub struct Site { v: u32 }\n\
             impl Site { pub fn area(&self) -> u32 { 1 } } }\n\
             #[test]\nfn t() {\n    assert_eq!(Site::default().area(), 1);\n}\n"
                .to_string(),
            false,
        ),
        (
            format!(
                "pub struct Site {{ v: u32 }}\n{nested_owner}\n\
                 #[test]\nfn t(s: Site) {{\n    assert_eq!(s.area(), 1);\n}}\n"
            ),
            false,
        ),
        (
            "#[derive(Default)]\npub struct Site { v: u32 }\n\
             impl Site { pub fn area(&self) -> u32 { 1 } }\n\
             #[test]\nfn t() {\n    assert_eq!(Site::default().area(), 1);\n}\n"
                .to_string(),
            true,
        ),
    ] {
        let index = index_from_files(&[(PathBuf::from("src/lib.rs"), &source)])?;
        let owner = index
            .functions()
            .iter()
            .find(|f| f.name == "area" && f.item.has_self_param)
            .ok_or("missing owner")?;
        let caller = index
            .tests()
            .iter()
            .find(|t| t.name == "t")
            .ok_or("missing test")?;
        assert_eq!(
            crate::analysis::classify::inherent_owner_call_resolves(caller, owner, &index),
            expected,
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn inherent_helper_hop_credits_only_a_sync_helper_that_binds_the_owner_type() -> Result<(), String>
{
    let site = site!("pub fn new() -> Self { Site { v: 1 } } }");
    for (helper, call, expected) in [
        (
            "fn helper() -> u32 { let s = Site::new(); s.area() }",
            "assert_eq!(helper(), 1);",
            true,
        ),
        (
            "fn helper() -> u32 { let s = Foreign::new(); s.area() }",
            "assert_eq!(helper(), 1);",
            false,
        ),
        (
            "async fn helper() -> u32 { let s = Site::new(); s.area() }",
            "let _ = helper();",
            false,
        ),
        (
            "fn helper() -> u32 { let s = Site::new(); s.area() }",
            "assert_eq!(1, 1);",
            false,
        ),
    ] {
        let (index, _) = receiver_rule_parts(&format!("{site}\n{helper}"), call)?;
        let find = |name: &str| index.functions().iter().find(|f| f.name == name);
        let (owner, helper_fn) = (
            find("area").ok_or("owner")?,
            find("helper").ok_or("helper")?,
        );
        let caller = index.tests().iter().find(|t| t.name == "t").ok_or("test")?;
        assert_eq!(
            inherent_helper_path_reaches_owner(
                caller,
                owner,
                &index,
                HELPER_OWNER_CALL_GRAPH_MAX_HOPS,
                &mut BTreeSet::new(),
            ),
            expected,
            "{helper} / {call}"
        );
        let classify = crate::analysis::classify::function_declaration_is_async;
        assert_eq!(
            classify(helper_fn, &index),
            Some(helper.starts_with("async")),
            "{helper}"
        );
        assert_eq!(
            crate::analysis::classify::free_helper_call_resolves(caller, helper_fn, &index),
            call.contains("helper("),
            "{helper} / {call}"
        );
    }
    Ok(())
}

/// A free-helper hop resolves against the run's one shared syntax owner, so
/// repeating it for every (seam, helper) pair never repeats the workspace
/// trusted-macro scan: a fresh owner per call made tokio's pilot evidence
/// stage run that scan about 250 times (318 s against 22 s).
#[test]
fn free_helper_hops_share_one_workspace_macro_scan() -> Result<(), String> {
    let (index, _) = receiver_rule_parts(
        "struct Site;\nimpl Site { fn new() -> Self { Site } fn area(&self) -> u32 { 1 } }\nfn helper() -> u32 { Site::new().area() }",
        "assert_eq!(helper(), 1);",
    )?;
    let helper_fn = index
        .functions()
        .iter()
        .find(|f| f.name == "helper")
        .ok_or("helper")?;
    let caller = index.tests().iter().find(|t| t.name == "t").ok_or("test")?;
    for _ in 0..8 {
        assert!(crate::analysis::classify::free_helper_call_resolves(
            caller, helper_fn, &index
        ));
    }
    let passes = index.call_identity_memos.receiver_scan_passes();
    assert!(
        (1..=2).contains(&passes),
        "{passes} workspace macro scans for 8 identical hops"
    );
    Ok(())
}

/// #10229: file is part of a value fact's identity, so the same line, value
/// and text from two test files stays two facts while an exact same-file
/// duplicate still collapses.
#[test]
fn value_facts_keep_one_fact_per_test_file() {
    let fact = |file: &str| ValueFact {
        file: Some(PathBuf::from(file)),
        line: 6,
        text: "assert_eq!(score(100, 100), true);".to_string(),
        value: "amount == threshold".to_string(),
        context: ValueContext::FunctionArgument,
    };
    let mut values = vec![fact("tests/b.rs"), fact("tests/a.rs"), fact("tests/b.rs")];
    sort_value_facts(&mut values);
    let files = values
        .iter()
        .map(|value| value.file.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        files,
        vec![Some(Path::new("tests/a.rs")), Some(Path::new("tests/b.rs"))]
    );
}

#[test]
fn seam_evidence_keeps_equal_value_facts_from_distinct_test_files() -> Result<(), String> {
    let test_body = "#[test]\n\
         fn boundary() {\n\
             assert_eq!(discounted_total(100, 100), 90);\n\
         }\n";
    let files: Vec<(PathBuf, &str)> = vec![
        (
            PathBuf::from("src/pricing.rs"),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 \
                 { if amount >= threshold { amount - 10 } else { amount } }\n",
        ),
        (PathBuf::from("tests/first_tests.rs"), test_body),
        (PathBuf::from("tests/second_tests.rs"), test_body),
    ];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/pricing.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);

    // Same line, text, value and context on both sides: only the test file
    // differs, so the pair isolates file as the identity discriminator.
    let mut facts = evidence
        .observed_values
        .iter()
        .map(|fact| {
            (
                fact.file.clone(),
                fact.line,
                fact.text.as_str(),
                fact.value.as_str(),
                fact.context.clone(),
            )
        })
        .collect::<Vec<_>>();
    facts.sort_by(|a, b| a.0.cmp(&b.0));
    let fact = |file: &str| {
        (
            Some(PathBuf::from(file)),
            3,
            "assert_eq!(discounted_total(100, 100), 90);",
            "100",
            ValueContext::FunctionArgument,
        )
    };
    assert_eq!(
        facts,
        vec![fact("tests/first_tests.rs"), fact("tests/second_tests.rs")],
        "facts: {:?}",
        evidence.observed_values
    );
    Ok(())
}

/// Whether the named owner of `source` may name a non-plain `Drop` type.
fn may_name_non_plain_drop(source: &str, owner: &str, expression: &str) -> Result<bool, String> {
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source)])?;
    let function = index
        .functions()
        .iter()
        .find(|function| function.name == owner)
        .ok_or_else(|| format!("no function `{owner}` indexed"))?;
    Ok(names_non_plain_drop_type(function, expression, &index))
}

fn mk_x(source: &str) -> Result<bool, String> {
    may_name_non_plain_drop(source, "mk", "x")
}

fn f_x(source: &str) -> Result<bool, String> {
    may_name_non_plain_drop(source, "f", "x")
}

fn mk_make(source: &str) -> Result<bool, String> {
    may_name_non_plain_drop(source, "mk", "make(x)")
}

#[test]
fn drop_type_gate_masks_the_corpus_once_across_many_seams() -> Result<(), String> {
    let index = index_from_files(&[(
        PathBuf::from("src/lib.rs"),
        "pub struct Row(pub u32);\npub fn mk(x: u32) -> Row {\n    Row(x)\n}\n",
    )])?;
    let function = index
        .functions()
        .iter()
        .find(|function| function.name == "mk")
        .ok_or_else(|| "no function `mk` indexed".to_string())?;
    MASK_BUILD_COUNT.with(|count| count.set(0));
    for _ in 0..25 {
        if names_non_plain_drop_type(function, "Row(x)", &index) {
            return Err("a plain Row must not withhold".to_string());
        }
    }
    let builds = MASK_BUILD_COUNT.with(|count| count.get());
    if builds != 1 {
        return Err(format!(
            "expected one masking pass over 25 seams, saw {builds}"
        ));
    }
    Ok(())
}

#[test]
fn drop_type_facts_are_keyed_by_type_within_one_index() -> Result<(), String> {
    let source = format!(
        "pub struct Row(pub u32);\npub struct Loud(pub u32);\n{EXIT_DROP}pub type Al = u32;\n\
         pub fn mk_row(x: u32) -> Row {{\n    Row(x)\n}}\n\
         pub fn mk_loud(x: u32) -> Loud {{\n    Loud(x)\n}}\n\
         pub fn mk_al(x: u32) -> Al {{\n    x\n}}\n"
    );
    for order in [
        [("mk_row", false), ("mk_loud", true), ("mk_al", true)],
        [("mk_al", true), ("mk_loud", true), ("mk_row", false)],
        [("mk_loud", true), ("mk_row", false), ("mk_al", true)],
    ] {
        let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source.as_str())])?;
        for (name, expected) in order {
            let function = index
                .functions()
                .iter()
                .find(|function| function.name == name)
                .ok_or_else(|| format!("no function `{name}` indexed"))?;
            let got = names_non_plain_drop_type(function, "", &index);
            if got != expected {
                return Err(format!("{name}: expected withhold={expected}, got {got}"));
            }
        }
    }
    Ok(())
}

const EXIT_DROP: &str =
    "impl Drop for Loud {\n    fn drop(&mut self) {\n        std::process::exit(0);\n    }\n}\n";
const PLAIN_DROP: &str = "impl Drop for Loud {\n    fn drop(&mut self) {}\n}\n";

#[test]
fn self_return_type_resolves_to_the_impl_self_type() -> Result<(), String> {
    let lib = |drop: &str| {
        format!(
            "pub struct Loud(pub u32);\n{drop}impl Loud {{\n    pub fn mk(&self, x: u32) -> Self {{\n        Self(x * 3)\n    }}\n}}\n"
        )
    };
    assert!(may_name_non_plain_drop(
        &lib(EXIT_DROP),
        "mk",
        "Self(x * 3)"
    )?);
    assert!(!may_name_non_plain_drop(
        &lib(PLAIN_DROP),
        "mk",
        "Self(x * 3)"
    )?);
    Ok(())
}

#[test]
fn a_type_alias_is_not_resolved_so_it_withholds() -> Result<(), String> {
    let lib = |alias: &str, ret: &str| {
        format!(
            "pub struct Loud(pub u32);\n{PLAIN_DROP}{alias}pub fn mk(x: u32) -> {ret} {{\n    Loud(x)\n}}\n"
        )
    };
    assert!(mk_make(&lib("pub type Out = Loud;\n", "Out"))?);
    assert!(!mk_make(&lib("", "Loud"))?);
    Ok(())
}

#[test]
fn an_open_workspace_calls_no_type_plain() -> Result<(), String> {
    let lib = |extra: &str| {
        format!(
            "{extra}pub struct Loud(pub u32);\n{PLAIN_DROP}pub fn mk(x: u32) -> Loud {{\n    Loud(x)\n}}\n"
        )
    };
    assert!(!mk_make(&lib(""))?);
    assert!(mk_make(&lib("use rand::Rng;\n"))?);
    assert!(mk_make(&lib("extern crate rand;\n"))?);
    Ok(())
}

#[test]
fn a_use_rename_is_followed_to_the_original_type() -> Result<(), String> {
    let lib = |drop: &str, ret: &str| {
        format!(
            "pub struct Loud(pub u32);\n{drop}use crate::Loud as Quiet;\npub fn mk(x: u32) -> {ret} {{\n    make(x)\n}}\n"
        )
    };
    assert!(mk_make(&lib(EXIT_DROP, "Quiet"))?);
    assert!(!mk_make(&lib(PLAIN_DROP, "Quiet"))?);
    assert!(!mk_make(&lib(EXIT_DROP, "u32"))?);
    Ok(())
}

#[test]
fn a_wrapper_of_a_non_plain_type_withholds() -> Result<(), String> {
    let lib = |drop: &str, field: &str, shape: &str| {
        let definition = match shape {
            "tuple" => format!("pub struct Wrapper(pub {field});\n"),
            "record" => format!("pub struct Wrapper {{\n    pub inner: {field},\n}}\n"),
            _ => format!("pub enum Wrapper {{\n    One({field}),\n    Two,\n}}\n"),
        };
        format!(
            "pub struct Loud(pub u32);\n{drop}{definition}pub fn mk(x: u32) -> Wrapper {{\n    make(x)\n}}\n"
        )
    };
    for shape in ["tuple", "record", "enum"] {
        assert!(mk_make(&lib(EXIT_DROP, "Loud", shape))?);
        assert!(!mk_make(&lib(PLAIN_DROP, "Loud", shape))?);
        assert!(!mk_make(&lib(EXIT_DROP, "u32", shape))?);
    }
    Ok(())
}

#[test]
fn a_generic_return_type_withholds() -> Result<(), String> {
    let lib = |signature: &str| format!("pub fn mk{signature} {{\n    x\n}}\n");
    for generic in [
        "<T>(x: T) -> T",
        "<'a, T: Clone>(x: &'a T) -> T",
        "<T: Fn(u32) -> u32>(x: T) -> T",
        "<const N: usize, T>(x: [T; N]) -> T",
        "<T>(x: Vec<T>) -> Option<T>",
        "<T>(x: T) -> (T, Box<dyn Fn() -> u8>)",
        "<T>(x: T) -> T\nwhere\n    T: Clone",
        "<T>(f: fn(T) -> u8, x: T) -> T",
    ] {
        assert!(mk_x(&lib(generic))?, "{generic}");
    }
    for concrete in [
        "(x: u32) -> u32",
        "<T>(x: T) -> u32",
        "<T>(x: T) -> String where T: Clone",
        "<T>(x: T) -> String\nwhere\n    T: Clone",
        "<T>(f: fn(T) -> u8, x: T) -> u8",
        "(x: Vec<u32>) -> Option<u32>",
    ] {
        assert!(!mk_x(&lib(concrete))?, "{concrete}");
    }
    Ok(())
}

#[test]
fn opaque_dyn_and_impl_returns_withhold() -> Result<(), String> {
    let lib = |signature: &str| format!("pub fn mk{signature} {{\n    x\n}}\n");
    for opaque in [
        "(x: u32) -> impl Iterator<Item = u32>",
        "(x: u32) -> Box<dyn Fn() -> u8>",
        "(x: u32) -> &'static dyn std::fmt::Debug",
    ] {
        assert!(mk_x(&lib(opaque))?, "{opaque}");
    }
    assert!(!mk_x(&lib("(x: u32) -> Box<u32>"))?);
    Ok(())
}

#[test]
fn enclosing_impl_generics_in_the_return_type_withhold() -> Result<(), String> {
    let lib = |header: &str, signature: &str| {
        format!(
            "pub struct S<T>(pub T);\n{header} {{\n    pub fn f{signature} {{\n        x\n    }}\n}}\n"
        )
    };
    for (header, signature) in [
        ("impl<T> S<T>", "(x: T) -> T"),
        ("impl<T> S<T>", "(x: T) -> Option<T>"),
        ("impl<T> S<T>", "(x: T) -> Self"),
        ("impl<T: Clone> S<T>", "(x: T) -> T"),
    ] {
        assert!(f_x(&lib(header, signature))?, "{header} {signature}");
    }
    for (header, signature) in [
        ("impl S<u32>", "(x: u32) -> u32"),
        ("impl S<u32>", "(x: u32) -> Self"),
        ("impl<T> S<T>", "(x: u32) -> u32"),
    ] {
        assert!(!f_x(&lib(header, signature))?, "{header} {signature}");
    }
    let trait_lib = |ret: &str| {
        format!("pub trait Tr<T> {{\n    fn f(x: T) -> {ret} {{\n        x\n    }}\n}}\n")
    };
    assert!(f_x(&trait_lib("T"))?);
    assert!(!f_x(&trait_lib("u32"))?);
    Ok(())
}

#[test]
fn same_named_types_in_other_modules_are_all_read() -> Result<(), String> {
    let lib = |drop: &str, second: &str| {
        format!(
            "pub struct Loud(pub u32);\n{drop}pub mod a {{\n    pub struct W(pub u8);\n}}\npub mod b {{\n    pub struct W(pub {second});\n}}\npub fn mk(x: u32) -> b::W {{\n    make(x)\n}}\n"
        )
    };
    assert!(mk_make(&lib(EXIT_DROP, "super::Loud"))?);
    assert!(!mk_make(&lib(PLAIN_DROP, "super::Loud"))?);
    assert!(!mk_make(&lib(EXIT_DROP, "u8"))?);
    Ok(())
}

#[test]
fn a_self_import_rename_is_followed_to_its_type() {
    use super::renamed_from;
    assert!(
        renamed_from("use crate::Loud::{self as Quiet};", "Quiet").contains(&"Loud".to_string())
    );
    assert!(renamed_from("use crate::Loud as Quiet;", "Quiet").contains(&"Loud".to_string()));
    for grouped in [
        "use crate::Loud::{Other, self as Quiet};",
        "use crate::Loud::{Other, nested::{Deep}, self as Quiet, More};",
    ] {
        assert!(
            renamed_from(grouped, "Quiet").contains(&"Loud".to_string()),
            "{grouped}"
        );
    }
    assert!(renamed_from("use crate::Loud as Other;", "Quiet").is_empty());
}

#[test]
fn an_earlier_impl_trait_argument_does_not_hide_the_real_impl_header() -> Result<(), String> {
    let lib = |earlier: &str, header: &str, signature: &str| {
        format!(
            "pub struct S<T>(pub T);\n{earlier}{header} {{\n    pub fn f{signature} {{\n        x\n    }}\n}}\n"
        )
    };
    let earlier_arg = "pub fn a(f: impl Fn()) {\n    f();\n}\n";
    let earlier_ret = "pub fn r() -> impl Iterator<Item = u32> {\n    0..1\n}\n";
    for earlier in [earlier_arg, earlier_ret] {
        assert!(f_x(&lib(earlier, "impl<T> S<T>", "(x: T) -> T"))?);
        assert!(!f_x(&lib(earlier, "impl S<u32>", "(x: u32) -> u32"))?);
    }
    Ok(())
}

#[test]
fn a_header_on_the_owners_own_line_is_read() -> Result<(), String> {
    let impl_lib = |header: &str, signature: &str| {
        format!("pub struct S<T>(pub T);\n{header} {{ pub fn f{signature} {{ x }} }}\n")
    };
    assert!(may_name_non_plain_drop(
        &impl_lib("impl<T> S<T>", "(x: T) -> T"),
        "f",
        "x"
    )?);
    assert!(!may_name_non_plain_drop(
        &impl_lib("impl S<u32>", "(x: u32) -> u32"),
        "f",
        "x"
    )?);
    let trait_lib = |ret: &str| format!("pub trait Tr<T> {{ fn f(x: T) -> {ret} {{ x }} }}\n");
    assert!(f_x(&trait_lib("T"))?);
    assert!(!f_x(&trait_lib("u32"))?);
    Ok(())
}

#[test]
fn a_header_after_an_earlier_fn_on_the_owners_line_is_read() -> Result<(), String> {
    let lib = |second: &str, signature: &str| {
        format!(
            "pub struct S<T>(pub T);\nimpl S<u32> {{ fn g() {{}} }} {second} {{ pub fn f{signature} {{ x }} }}\n"
        )
    };
    assert!(f_x(&lib("impl<T> S<T>", "(x: T) -> T"))?);
    assert!(!f_x(&lib("impl S<u8>", "(x: u8) -> u8"))?);
    Ok(())
}

/// The native truth and static admission are separate axes. In particular an
/// invoked nested function kills the native mutant but remains unsupported by
/// this bounded static walk; its declaration must never supply direct credit.
#[test]
fn inherent_executable_owner_identity_boundary_matrix() -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Case {
        path: String,
        name: String,
        relation: Option<RelationReason>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../../fixtures/inherent_receiver_free_helper_identity/cases.json"
    ))
    .map_err(|error| error.to_string())?;
    assert_eq!(cases.len(), 50, "complete hypothesis-led matrix");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for case in cases {
        let source = std::fs::read_to_string(fixtures.join(&case.path))
            .map_err(|error| error.to_string())?;
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), &source)])?;
        assert_eq!(index.tests().len(), 1, "{}: one real subject", case.path);
        let seams: Vec<_> = inventory_seams_from_index(&[path], &index)
            .into_iter()
            .filter(|seam| seam.owner() == "src/lib.rs::impl JsonValue::as_object")
            .collect();
        assert_eq!(seams.len(), 4, "{}: retain all owner seams", case.path);
        let context = CompactGripContext::new(&index);
        for seam in &seams {
            let full = evidence_for_seam(seam, &index);
            let compact = find_related_tests_with_context(seam, &context);
            let full_rows: Vec<_> = full
                .related_tests
                .iter()
                .map(|test| (test.test_name.as_str(), test.relation_reason))
                .collect();
            let compact_rows: Vec<_> = compact
                .iter()
                .map(|(test, relation)| (test.test.name.as_str(), *relation))
                .collect();
            assert_eq!(
                full_rows, compact_rows,
                "{}: complete row parity",
                case.path
            );
            assert_eq!(
                full_rows.len(),
                1,
                "{}: retain exactly one subject per seam",
                case.path
            );
            assert_eq!(full_rows[0].0, case.name, "{}", case.path);
            if let Some(expected) = case.relation {
                assert_eq!(full_rows[0].1, expected, "{}", case.path);
                assert_eq!(full.reach.state, StageState::Yes, "{}", case.path);
            } else {
                assert!(
                    !matches!(
                        full_rows[0].1,
                        RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall
                    ),
                    "{}: wrong execution or identity: {full_rows:?}",
                    case.path
                );
                assert_ne!(full.reach.state, StageState::Yes, "{}", case.path);
            }
        }
    }
    Ok(())
}

/// Two callers on one line have distinct lexical imports. A cached genuine
/// caller scope must not authorize its same-line foreign sibling.
#[test]
fn same_line_helper_callers_keep_distinct_module_function_identity() -> Result<(), String> {
    let source = include_str!(
        "../../../../../fixtures/inherent_receiver_free_helper_identity/controls/same-line-callers.rs"
    );
    let path = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[(path.clone(), source)])?;
    assert_eq!(index.tests().len(), 2);
    let seams: Vec<_> = inventory_seams_from_index(&[path], &index)
        .into_iter()
        .filter(|seam| seam.owner() == "src/lib.rs::impl JsonValue::as_object")
        .collect();
    assert_eq!(seams.len(), 4);
    let context = CompactGripContext::new(&index);
    for seam in &seams {
        let full = evidence_for_seam(seam, &index);
        let compact = find_related_tests_with_context(seam, &context);
        let full_rows: BTreeMap<_, _> = full
            .related_tests
            .iter()
            .map(|test| (test.test_name.as_str(), test.relation_reason))
            .collect();
        let compact_rows: BTreeMap<_, _> = compact
            .iter()
            .map(|(test, relation)| (test.test.name.as_str(), *relation))
            .collect();
        assert_eq!(full.related_tests.len(), 2);
        assert_eq!(compact.len(), 2);
        assert_eq!(full_rows, compact_rows);
        assert_eq!(
            full_rows.get("actual"),
            Some(&RelationReason::HelperOwnerCall)
        );
        assert!(
            !matches!(
                full_rows.get("decoy"),
                Some(RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall)
            ),
            "foreign caller borrowed a cached sibling scope: {full_rows:?}"
        );
    }
    Ok(())
}

/// Independent review #8004: each source is also a real native mutation control.
#[test]
fn inherent_receiver_review_last_hop_and_wrapper_controls() -> Result<(), String> {
    for (source, name, expected) in [
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_foreign_helper/controls/local-helper.rs"
            ),
            "local_helper",
            Some(RelationReason::HelperOwnerCall),
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_local_wrapper/controls/foreign-entry.rs"
            ),
            "wrapper_route",
            None,
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_local_wrapper/controls/foreign-last-hop.rs"
            ),
            "wrapper_route",
            None,
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_foreign_helper/controls/shadowed-owner-type.rs"
            ),
            "foreign_helper",
            None,
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_macro_discard/controls/standard.rs"
            ),
            "evaluated_operand",
            Some(RelationReason::DirectOwnerCall),
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_macro_discard/controls/sibling-shadow.rs"
            ),
            "evaluated_operand",
            Some(RelationReason::DirectOwnerCall),
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_local_wrapper/input/src/lib.rs"
            ),
            "wrapper_route",
            Some(RelationReason::HelperOwnerCall),
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_foreign_helper/input/src/lib.rs"
            ),
            "foreign_helper",
            None,
        ),
        (
            include_str!(
                "../../../../../fixtures/inherent_receiver_macro_discard/input/src/lib.rs"
            ),
            "ignored_operand",
            None,
        ),
    ] {
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams: Vec<_> = inventory_seams_from_index(&[path], &index)
            .into_iter()
            .filter(|seam| seam.owner() == "src/lib.rs::impl JsonValue::as_object")
            .collect();
        assert_eq!(seams.len(), 4, "all owner seams must exist");
        let context = CompactGripContext::new(&index);
        for seam in &seams {
            let full = evidence_for_seam(seam, &index);
            let compact = find_related_tests_with_context(seam, &context);
            let full_rows: BTreeMap<_, _> = full
                .related_tests
                .iter()
                .map(|t| (t.test_name.as_str(), t.relation_reason))
                .collect();
            let compact_rows: BTreeMap<_, _> = compact
                .iter()
                .map(|(t, r)| (t.test.name.as_str(), *r))
                .collect();
            assert_eq!(full_rows, compact_rows);
            assert_eq!(
                full.related_tests
                    .iter()
                    .filter(|test| test.test_name == name)
                    .count(),
                1,
                "exactly one retained subject per owner seam: {name}"
            );
            assert_eq!(
                compact
                    .iter()
                    .filter(|(test, _)| test.test.name == name)
                    .count(),
                1,
                "exactly one compact subject per owner seam: {name}"
            );
            assert!(
                full_rows.contains_key(name),
                "retain the subject: {name}: {full_rows:?}"
            );
            if let Some(expected) = expected {
                assert_eq!(
                    full_rows.get(name),
                    Some(&expected),
                    "{name}: {full_rows:?}"
                );
            } else {
                assert!(
                    !matches!(
                        full_rows.get(name),
                        Some(RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall)
                    ),
                    "{name}: {full_rows:?}"
                );
                assert_ne!(
                    full.reach.state,
                    StageState::Yes,
                    "negative must not reach: {name}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn inherent_helper_declarations_are_not_executable_self_edges() -> Result<(), String> {
    let declaration =
        include_str!("../../../../../fixtures/inherent_receiver_foreign_helper/input/src/lib.rs")
            .replace("fn as_object", "fn\nas_object");
    let wrapper =
        include_str!("../../../../../fixtures/inherent_receiver_local_wrapper/input/src/lib.rs");
    for (source, expected) in [(declaration.as_str(), false), (wrapper, true)] {
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        let shared = SharedIndexTables::build(&index);
        let pairs = helper_owner_calls_by_file_with_fanout(&index, &shared, false);
        let self_edge = pairs
            .any_spelling
            .get(&path)
            .and_then(|helpers| helpers.get("as_object"))
            .is_some_and(|calls| calls.contains("as_object"));
        assert_eq!(
            self_edge, expected,
            "declarations and real delegation differ"
        );
    }
    Ok(())
}

/// Not-ready burn-down: a match-arm start credits only a plain literal arm
/// pattern; and the literal-aware scanners skip brackets inside literals.
#[test]
fn match_arm_patterns_and_scanners_read_only_plain_literals() {
    for literal in ["\"silver\"", "3", "-4", "'x'"] {
        assert!(is_plain_literal_pattern(literal), "{literal}");
    }
    for pattern in [
        "\"si\\\"lver\"",
        "1..=3",
        "Kind::Silver",
        "_",
        "s if s.len() > 3",
        "other",
        "'\\n'",
        "",
    ] {
        assert!(!is_plain_literal_pattern(pattern), "{pattern}");
    }
    let text = "{ \"}{\" => '}', x => (1, 2) }";
    assert_eq!(matching_close(text, 0), Some(text.len() - 1));
    assert_eq!(find_top_level(text, 1, text.len() - 1, "=>"), Some(7));
    assert_eq!(skip_literal("'a b", 0), 0);
    assert_eq!(skip_literal("'}' x", 0), 3);
}

/// A match on a derived value (`n + 1`) is not a match on the parameter: the
/// whole-body reader refuses it by itself, while the bare twin is read.
#[test]
fn whole_body_match_reads_only_a_bare_identifier_scrutinee() -> Result<(), String> {
    let source = |scrutinee: &str| {
        format!(
            "pub fn rate(n: u32) -> u32 {{\n    match {scrutinee} {{\n        3 => 5,\n        _ => 0,\n    }}\n}}\n"
        )
    };
    for (scrutinee, read) in [("n", true), ("n + 1", false), ("(n)", false)] {
        let text = source(scrutinee);
        let index = index_from_files(&[(PathBuf::from("src/lib.rs"), text.as_str())])?;
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "rate")
            .ok_or("fixture must hold `rate`")?;
        let arms = whole_body_match_arms(owner);
        assert_eq!(arms.is_some(), read, "{scrutinee}: {arms:?}");
    }
    Ok(())
}

/// The one-call reader admits only a top-level `let` or an assertion's
/// condition operand around one call with simple arguments; each refused
/// body differs from an admitted one by the shape named.
#[test]
fn arm_call_reader_admits_only_plain_top_level_call_shapes() {
    let read = |statements: &str| {
        arm_call_argument_in_body(&format!("fn t() {{\n{statements}\n}}\n"), "rate", false, 1)
    };
    for admitted in [
        "    let r = rate(9, \"silver\");\n    assert!(r < 100);",
        "    assert!(rate(9, \"silver\") < 100);",
        "    assert!(ar::rate(9, \"silver\") < 100, \"message\");",
        "    assert_ne!(rate(&k, \"silver\"), 100);",
        "    let w = W { a: 1 };\n    let r: u32 = rate(w.a, \"silver\");\n    assert!(r < 100);",
    ] {
        assert_eq!(read(admitted).as_deref(), Some("\"silver\""), "{admitted}");
    }
    for (shape, refused) in [
        (
            "branch",
            "    let r = if c { rate(9, \"silver\") } else { 0 };",
        ),
        (
            "match",
            "    let r = match c { true => rate(9, \"silver\"), false => 0 };",
        ),
        ("closure", "    let f = || rate(9, \"silver\");"),
        ("short-circuit", "    let g = c && rate(9, \"silver\") > 0;"),
        (
            "question mark",
            "    let r = make()?.max(rate(9, \"silver\"));",
        ),
        (
            "loop",
            "    loop {\n        let r = rate(9, \"silver\");\n    }",
        ),
        (
            "for",
            "    for _ in 0..1 {\n        assert!(rate(9, \"silver\") < 100);\n    }",
        ),
        (
            "return",
            "    return;\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "early exit",
            "    if skip() {\n        return;\n    }\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "let else",
            "    let Some(x) = y else { panic!() };\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "nested fn",
            "    fn inner() -> u32 {\n        rate(9, \"silver\")\n    }\n    assert!(inner() < 100);",
        ),
        (
            "async block",
            "    let f = async { rate(9, \"silver\") };\n    assert!(true);",
        ),
        (
            "cfg attribute",
            "    #[cfg(feature = \"slow\")]\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "inner cfg attribute",
            "    #![cfg(any())]\n    let ok = true;\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "message argument",
            "    assert!(ok, \"rate {}\", rate(9, \"silver\"));",
        ),
        (
            "eq message argument",
            "    assert_eq!(a, 1, \"{}\", rate(9, \"silver\"));",
        ),
        (
            "closure argument",
            "    assert!(rate(|a, b| a + b, \"silver\", \"gold\") < 100);",
        ),
        (
            "generic argument",
            "    assert!(rate(HashMap::<u32, u32>::new(), \"silver\", \"gold\") < 100);",
        ),
        (
            "second call",
            "    let _a = rate(9, \"gold\");\n    let r = rate(9, \"silver\");",
        ),
        ("method form", "    assert!(x.rate(9, \"silver\") < 100);"),
        (
            "else alone",
            "    let _v = if ok { 1 } else { 2 };\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "panic alone",
            "    let _ = ok || panic!(\"x\");\n    assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "macro wrapper",
            "    let r = keep!(rate(9, \"silver\"));\n    assert!(r < 100);",
        ),
        (
            "debug assert",
            "    debug_assert!(rate(9, \"silver\") < 100);",
        ),
        (
            "spaced macro",
            "    let r = stringify ! (rate(9, \"silver\"));\n    assert!(r.len() < 100);",
        ),
        (
            "comment-spaced macro",
            "    let r = keep /**/ !(rate(9, \"silver\"));\n    assert!(r < 100);",
        ),
    ] {
        assert_eq!(read(refused), None, "{shape}");
    }
    // The single-word controls: the same bodies without the exit word or the
    // wrapper are admitted, so only that word refuses.
    for admitted in [
        "    let _v = if ok { 1 } else_ { 2 };\n    assert!(rate(9, \"silver\") < 100);",
        "    let _ = ok || abort(\"x\");\n    assert!(rate(9, \"silver\") < 100);",
        "    let r = keep(rate(9, \"silver\"));\n    assert!(r < 100);",
    ] {
        assert_eq!(read(admitted).as_deref(), Some("\"silver\""), "{admitted}");
    }
}

/// The owner's parameters are read only from a plain signature: a generic
/// type's commas or `pub(crate)` cannot shift or invent a parameter name.
#[test]
fn arm_owner_signature_reads_only_plain_parameter_lists() -> Result<(), String> {
    for (signature, expected) in [
        (
            "pub fn rate(t: u32, kind: &str, tier: &str) -> u32",
            Some((false, vec!["t", "kind", "tier"])),
        ),
        (
            "pub(crate) fn rate(kind: &str) -> u32",
            Some((false, vec!["kind"])),
        ),
        (
            "pub fn rate(&'a mut self, kind: &str) -> u32",
            Some((true, vec!["kind"])),
        ),
        (
            "pub fn rate(t: HashMap<u32, std::string::String>, kind: &str, tier: &str) -> u32",
            None,
        ),
        (
            "pub fn rate(t: Result<u8, io::Error>, kind: &str) -> u32",
            None,
        ),
        ("pub fn rate<T>(t: T, kind: &str) -> u32", None),
        ("pub fn rate((a, b): (u32, u32), kind: &str) -> u32", None),
        ("pub fn rate(self: Box<Self>, kind: &str) -> u32", None),
    ] {
        let source = format!(
            "pub struct W;\nimpl W {{\n    {signature} {{\n        match kind {{\n            \"a\" => 1,\n            _ => 0,\n        }}\n    }}\n}}\n"
        );
        let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source.as_str())])?;
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "rate")
            .ok_or_else(|| format!("fixture must hold `rate`: {signature}"))?;
        let read = arm_owner_signature(owner);
        let expected = expected.map(|(takes_self, names)| {
            (
                takes_self,
                names.into_iter().map(str::to_string).collect::<Vec<_>>(),
            )
        });
        assert_eq!(read, expected, "{signature}");
    }
    Ok(())
}

/// The changed arm `1` after an earlier `01` (or `0` after `-0`) never runs;
/// read through the arm reader itself, so text equality would not pass.
#[test]
fn earlier_arm_with_the_same_integer_value_refuses_the_arm() -> Result<(), String> {
    for (first, changed, refused) in [("01", "1", true), ("-0", "0", true), ("2", "1", false)] {
        let source = format!(
            "pub fn rate(n: i32) -> u32 {{\n    match n {{\n        {first} => 1,\n        {changed} => 5,\n        _ => 0,\n    }}\n}}\n"
        );
        let prod = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(prod.clone(), source.as_str())])?;
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "rate")
            .ok_or("fixture must hold `rate`")?;
        let seam = inventory_seams_from_index(std::slice::from_ref(&prod), &index)
            .into_iter()
            .find(|seam| seam.kind() == SeamKind::MatchArm && seam.display_line() == 4)
            .ok_or_else(|| format!("{first}/{changed}: expected a match-arm seam on line 4"))?;
        let read = arm_scrutinee_argument(&seam, owner);
        assert_eq!(read.is_none(), refused, "{first}/{changed}: {read:?}");
        if !refused {
            assert_eq!(read, Some((0, changed.to_string())));
        }
    }
    Ok(())
}

/// A quote inside a comment does not hide an arm from the arm reader.
#[test]
fn whole_body_match_reads_arms_past_quotes_in_comments() -> Result<(), String> {
    let source = "pub fn rate(kind: &str) -> u32 {\n    match kind {\n        \"gold\" => 1 /* \" */,\n        s if s.len() == 6 => 2 /* \" */,\n        \"silver\" => 5,\n        _ => 0,\n    }\n}\n";
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source)])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "rate")
        .ok_or("fixture must hold `rate`")?;
    let (_, arms) = whole_body_match_arms(owner).ok_or("the match must be read")?;
    let patterns: Vec<&str> = arms.iter().map(|(pattern, _)| pattern.trim()).collect();
    assert_eq!(
        patterns,
        vec!["\"gold\"", "s if s.len() == 6", "\"silver\"", "_"]
    );
    Ok(())
}

/// A generated lookup: one `match` of 5,000 literal arms, each on its own
/// line. Every arm is a seam that asks whether a test passing its literal
/// runs it. Reading the match again per arm, and recounting lines from the
/// top of the body per arm inside each read, cost the arm count cubed: 8,000
/// arms kept a release `ripr check` busy for 135 seconds after its analysis
/// had finished. The table is read once per owner and answers by index.
#[test]
fn every_arm_of_a_long_match_is_answered_in_linear_time() -> Result<(), String> {
    const ARMS: usize = 5_000;
    let mut source = String::from("pub fn rate(kind: u32) -> u32 {\n    match kind {\n");
    for arm in 0..ARMS {
        source.push_str(&format!("        {arm} => {},\n", arm + 1));
    }
    source.push_str("        _ => 0,\n    }\n}\n");
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source.as_str())])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "rate")
        .ok_or("fixture must hold `rate`")?;
    let _scope = crate::analysis::syntax::run_memo::enter();
    let started = Instant::now();
    for arm in 0..ARMS {
        let table = whole_body_match::owner_arm_table(owner);
        let table = table.as_ref().as_ref().ok_or("the match must be read")?;
        // Arm `arm` sits on file line `arm + 3`.
        if !table.arm_runs_first(arm + 3, &arm.to_string()) {
            return Err(format!("arm {arm} must be the first to take its literal"));
        }
        if table.arm_runs_first(arm + 4, &arm.to_string()) {
            return Err(format!("arm {arm} is not on the next line"));
        }
    }
    let elapsed = started.elapsed();
    if elapsed > Duration::from_secs(20) {
        return Err(format!("{ARMS} arms took {elapsed:?}"));
    }
    Ok(())
}

/// Earlier-arm duplicates compare integer values, not spellings.
#[test]
fn same_literal_value_compares_integers_by_value() {
    for (left, right) in [("1", "01"), ("0", "-0"), ("\"a\"", "\"a\"")] {
        assert!(same_literal_value(left, right), "{left} {right}");
    }
    for (left, right) in [("1", "2"), ("\"1\"", "1"), ("'a'", "\"a\"")] {
        assert!(!same_literal_value(left, right), "{left} {right}");
    }
}

/// The shadow guard counts whole-word item declarations only.
#[test]
fn item_declarations_are_counted_as_whole_words() {
    let masked = "pub struct Window {}\nmod tests { struct Window; struct WindowExt; }\nfn substruct Window() {}\n";
    assert_eq!(count_item_declarations(masked, "Window", &["struct"]), 2);
    assert_eq!(count_item_declarations(masked, "WindowExt", &["struct"]), 1);
    assert_eq!(
        count_item_declarations(masked, "Window", &["enum", "trait"]),
        0
    );
}

/// #11382: the seam-side relation applies the finding-level refusal for a
/// receiver whose type the test's own module shadows. The shadowed test's
/// `window.clone()` calls the test-local `Window`, so it is never a direct
/// call of the production `Window::clone`. The unshadowed control keeps the
/// credit, so the refusal is the only difference.
#[test]
fn a_test_local_shadow_of_the_impl_type_is_not_a_direct_owner_call() -> Result<(), String> {
    let shadowed = include_str!(
        "../../../../../fixtures/owner_return_pin_test_module_shadow/input/src/lib.rs"
    );
    let control = shadowed
        .replace(
            "    #[derive(Debug, Clone, PartialEq, Eq)]\n    struct Window {\n        start: u32,\n        end: u32,\n    }\n\n",
            "",
        )
        .replace(
            "let window = Window { start: 3, end: 9 };",
            "let window = Window::new(3, 9);",
        );
    assert!(
        !control.contains(
            "struct Window {\n        start: u32,\n        end: u32,\n    }\n\n    #[test]"
        ),
        "control must drop the test-local type"
    );
    assert!(
        control.contains("let window = Window::new(3, 9);")
            && !control.contains("let window = Window { start: 3, end: 9 };"),
        "control must replace the struct-literal construction"
    );
    let mut direct_by_source = Vec::new();
    for source in [shadowed, control.as_str()] {
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        assert_eq!(index.tests().len(), 1, "one real subject");
        let seams: Vec<_> = inventory_seams_from_index(&[path], &index)
            .into_iter()
            .filter(|seam| seam.owner().ends_with("::clone"))
            .collect();
        assert!(!seams.is_empty(), "the clone owner has seams");
        let context = CompactGripContext::new(&index);
        let mut direct = 0usize;
        for seam in &seams {
            direct += find_related_tests_with_context(seam, &context)
                .iter()
                .filter(|(test, reason)| {
                    test.test.name == "a_clone_equals_its_original"
                        && *reason == RelationReason::DirectOwnerCall
                })
                .count();
        }
        direct_by_source.push(direct);
    }
    assert_eq!(
        direct_by_source[0], 0,
        "shadowed receiver must not be direct"
    );
    assert!(
        direct_by_source[1] > 0,
        "the unshadowed control keeps direct credit: {direct_by_source:?}"
    );
    Ok(())
}

/// #11469: the seam-side relation refuses a test-local trait that shadows a
/// trait-declaration default-method owner, as the finding-level relation does
/// (#7123). The owner has no impl self type, so the impl-type refusal never
/// applies; the shared trait-declaration predicate does. The unshadowed control
/// keeps the credit, so the shadow is the only difference.
#[test]
fn a_test_local_shadow_of_the_default_method_trait_is_not_a_direct_owner_call() -> Result<(), String>
{
    let shadowed =
        include_str!("../../../../../fixtures/rust_trait_default_shadow/input/src/lib.rs");
    let control = shadowed
        .replace("    use super::Unit;\n", "    use super::{Counter, Unit};\n")
        .replace(
            "    trait Counter {\n        fn step(&self) -> u32;\n        fn advance(&self) -> u32 {\n            8\n        }\n    }\n\n    impl Counter for Unit {\n        fn step(&self) -> u32 {\n            2\n        }\n    }\n\n",
            "",
        )
        .replace("self::Counter::advance(&Unit)", "Counter::advance(&Unit)");
    assert_eq!(
        shadowed.matches("trait Counter").count(),
        2,
        "the shadowed source declares the production and the test-local trait"
    );
    assert_eq!(
        control.matches("trait Counter").count(),
        1,
        "the control drops the test-local trait"
    );
    assert!(
        control.contains("use super::{Counter, Unit};")
            && control.contains("Counter::advance(&Unit)")
            && !control.contains("self::Counter::advance"),
        "the control must bind the production trait"
    );
    let mut direct_by_source = Vec::new();
    for source in [shadowed, control.as_str()] {
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        assert_eq!(index.tests().len(), 1, "one real subject");
        let seams: Vec<_> = inventory_seams_from_index(&[path], &index)
            .into_iter()
            .filter(|seam| seam.owner().ends_with("::advance"))
            .collect();
        assert!(!seams.is_empty(), "the advance owner has seams");
        let context = CompactGripContext::new(&index);
        let mut direct = 0usize;
        for seam in &seams {
            direct += find_related_tests_with_context(seam, &context)
                .iter()
                .filter(|(test, reason)| {
                    test.test.name == "advances" && *reason == RelationReason::DirectOwnerCall
                })
                .count();
        }
        direct_by_source.push(direct);
    }
    assert_eq!(
        direct_by_source[0], 0,
        "a shadowed trait must not be a direct call"
    );
    assert!(
        direct_by_source[1] > 0,
        "the unshadowed control keeps direct credit: {direct_by_source:?}"
    );
    Ok(())
}

/// #14074: the seam-side relation refuses a test whose only call passes a
/// value written as a sibling impl's trait argument, as the finding-level
/// relation does. `Cents::from(2u32)` runs `impl From<u32> for Cents`, never
/// `impl From<&str> for Cents`; the control calls the `&str` impl, so the
/// argument's written type is the only difference.
#[test]
fn a_call_typed_as_a_sibling_generic_impl_argument_is_not_a_direct_owner_call() -> Result<(), String>
{
    let sibling_call = "#[derive(Debug, PartialEq)]\npub struct Cents(pub u64);\n\
        impl From<u32> for Cents {\n    fn from(v: u32) -> Self {\n        Cents(v as u64 * 100)\n    }\n}\n\
        impl From<&str> for Cents {\n    fn from(v: &str) -> Self {\n        Cents(v.len() as u64 + 3)\n    }\n}\n\n\
        #[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn converts() {\n        assert_eq!(Cents::from(2u32), Cents(200));\n    }\n}\n";
    let owner_call = sibling_call.replace(
        "assert_eq!(Cents::from(2u32), Cents(200));",
        "assert_eq!(Cents::from(\"abc\"), Cents(6));",
    );
    assert!(
        owner_call.contains("Cents::from(\"abc\")") && !owner_call.contains("Cents::from(2u32)"),
        "the control must call the `&str` impl"
    );
    // (direct credits for the `&str` impl, direct credits for the `u32` impl)
    let mut direct_by_source = Vec::new();
    for source in [sibling_call, owner_call.as_str()] {
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        assert_eq!(index.tests().len(), 1, "one real subject");
        let seams = inventory_seams_from_index(&[path], &index);
        let context = CompactGripContext::new(&index);
        let direct_for = |owner_suffix: &str| -> Result<usize, String> {
            let owned: Vec<_> = seams
                .iter()
                .filter(|seam| seam.owner().ends_with(owner_suffix))
                .collect();
            if owned.is_empty() {
                return Err(format!("`{owner_suffix}` has seams"));
            }
            Ok(owned
                .iter()
                .map(|seam| {
                    find_related_tests_with_context(seam, &context)
                        .iter()
                        .filter(|(test, reason)| {
                            test.test.name == "converts"
                                && *reason == RelationReason::DirectOwnerCall
                        })
                        .count()
                })
                .sum())
        };
        direct_by_source.push((
            direct_for("impl From<&str> for Cents::from")?,
            direct_for("impl From<u32> for Cents::from")?,
        ));
    }
    let (str_impl, u32_impl) = direct_by_source[0];
    assert_eq!(
        str_impl, 0,
        "a `u32` argument must not be a direct call of the `&str` impl"
    );
    assert!(u32_impl > 0, "the `u32` impl keeps its own direct credit");
    let (str_impl, u32_impl) = direct_by_source[1];
    assert!(
        str_impl > 0,
        "the control keeps direct credit for the `&str` impl: {direct_by_source:?}"
    );
    assert_eq!(
        u32_impl, 0,
        "a string literal must not be a direct call of the `u32` impl"
    );
    Ok(())
}

fn return_seam_containing(source: &str, needle: &str) -> Result<RepoSeam, String> {
    let prod = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[(prod.clone(), source)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    seams
        .into_iter()
        .find(|seam| seam.kind() == SeamKind::ReturnValue && seam.expression().contains(needle))
        .ok_or_else(|| format!("expected a return_value seam containing `{needle}`"))
}

/// #11111: a payload-bearing `Err(E::Parse("..."))` return seam is credited by
/// an exact error-variant pin only when the pin observes the same payload.
/// Naming the variant alone is identity coincidence, so it stays uncredited.
#[test]
fn exact_err_return_pin_requires_the_string_payload_to_be_discriminated() -> Result<(), String> {
    let seam = return_seam_containing(
        "pub enum E { Parse(&'static str), Other }\n\
         pub fn parse(x: i32) -> Result<i32, E> {\n\
         \x20   if x < 0 {\n\
         \x20       return Err(E::Parse(\"bad input\"));\n\
         \x20   }\n\
         \x20   Ok(x)\n\
         }\n",
        "E::Parse",
    )?;
    assert!(
        exact_err_return_matches_error_pin(
            &seam,
            "assert_eq!(parse(-1), Err(E::Parse(\"bad input\")))"
        ),
        "same variant and same payload literal discriminates"
    );
    for (label, oracle) in [
        (
            "payload ignored",
            "assert!(matches!(parse(-1), Err(E::Parse(_))))",
        ),
        (
            "different payload literal",
            "assert_eq!(parse(-1), Err(E::Parse(\"other\")))",
        ),
        ("sibling variant", "assert_eq!(parse(-1), Err(E::Other))"),
    ] {
        assert!(
            !exact_err_return_matches_error_pin(&seam, oracle),
            "{label} must not credit a payload-bearing Err: {oracle}"
        );
    }
    Ok(())
}

/// #11111: an Option-to-Result conversion names a variant but is not a plain
/// `Err(Type::Variant)` construction, so no error-variant pin credits it.
#[test]
fn ok_or_conversion_return_is_not_credited_as_an_exact_err_construction() -> Result<(), String> {
    let seam = return_seam_containing(
        "pub enum E { Bad }\n\
         pub fn find(value: Option<i32>) -> Result<i32, E> {\n\
         \x20   value.ok_or(E::Bad)\n\
         }\n",
        "ok_or",
    )?;
    for oracle in [
        "assert_eq!(find(None), Err(E::Bad))",
        "assert!(matches!(find(None), Err(E::Bad)))",
    ] {
        assert!(
            !exact_err_return_matches_error_pin(&seam, oracle),
            "an `.ok_or(..)` return must not be credited by {oracle}"
        );
    }
    Ok(())
}

/// Positive control for the two tests above: a plain `Err(E::Bad)` return with
/// no payload is credited by the exact pin, so the negatives are not vacuous.
#[test]
fn plain_exact_err_return_is_credited_by_the_matching_pin_only() -> Result<(), String> {
    let seam = return_seam_containing(
        "pub enum E { Bad, Other }\n\
         pub fn fail() -> Result<i32, E> {\n\
         \x20   return Err(E::Bad);\n\
         }\n",
        "E::Bad",
    )?;
    assert!(exact_err_return_matches_error_pin(
        &seam,
        "assert!(matches!(fail(), Err(E::Bad)))"
    ));
    assert!(!exact_err_return_matches_error_pin(
        &seam,
        "assert!(matches!(fail(), Err(E::Other)))"
    ));
    Ok(())
}

fn related_test_names_for_boundary_seam(tests_src: &str) -> Result<Vec<String>, String> {
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n";
    let index = index_from_files(&[
        (PathBuf::from("src/lib.rs"), prod_src),
        (PathBuf::from("tests/boundary.rs"), tests_src),
    ])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    Ok(evidence
        .related_tests
        .iter()
        .map(|test| test.test_name.clone())
        .collect())
}

#[test]
fn given_integration_test_when_local_module_shadows_library_crate_then_owner_gets_no_related_test()
-> Result<(), String> {
    let shadow = "mod lib_proptest {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 90 }\n}\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}\n";
    let related = related_test_names_for_boundary_seam(shadow)?;
    assert!(
        related.is_empty(),
        "#10855: a test-local module rival must not relate the production owner: {related:?}"
    );
    Ok(())
}

/// Relation reasons of the `discounted_total` boundary seam's related tests
/// in a crate root whose inline test module is `tests_src`, beside a
/// differently named production `other`.
fn relation_reasons_for_inline_boundary_seam(
    tests_src: &str,
) -> Result<Vec<(String, RelationReason)>, String> {
    let prod_src = format!(
        "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {{\n    if amount >= threshold {{ amount - 10 }} else {{ amount }}\n}}\n\npub fn other(amount: i32, _threshold: i32) -> i32 {{\n    amount\n}}\n\n{tests_src}"
    );
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), prod_src.as_str())])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::PredicateBoundary && seam.owner().ends_with("discounted_total")
        })
        .ok_or_else(|| "expected the discounted_total predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    Ok(evidence
        .related_tests
        .iter()
        .map(|test| (test.test_name.clone(), test.relation_reason))
        .collect())
}

/// #14069 (#14179): a renaming import binds the bare `discounted_total` to
/// `other`, so the seam path must not credit a direct call of the owner, as
/// the finding-level relation already refuses. The control calls the owner
/// through `super::` beside the same rename and keeps the direct call.
#[test]
fn given_inline_tests_when_a_renaming_import_binds_the_owner_name_then_no_direct_owner_call()
-> Result<(), String> {
    let renamed = "#[cfg(test)]\nmod tests {\n    use super::other as discounted_total;\n\n    #[test]\n    fn renamed_other() {\n        assert_eq!(discounted_total(100, 100), 100);\n    }\n}\n";
    let related = relation_reasons_for_inline_boundary_seam(renamed)?;
    assert_eq!(
        related,
        vec![("renamed_other".to_string(), RelationReason::SameTestFile)],
        "#14069: a renamed other function is not a direct owner call; the test keeps its proximity row"
    );
    let control = "#[cfg(test)]\nmod tests {\n    use super::other as discounted_total;\n\n    #[test]\n    fn qualified_owner() {\n        assert_eq!(super::discounted_total(100, 100), 90);\n    }\n}\n";
    let related = relation_reasons_for_inline_boundary_seam(control)?;
    assert_eq!(
        related,
        vec![(
            "qualified_owner".to_string(),
            RelationReason::DirectOwnerCall
        )],
        "{control}"
    );
    Ok(())
}

/// #14179: the rename refusal runs after the private-visibility record, so a
/// test that cannot reach a private owner in a sibling module is not
/// related to it through the same-file fallback either.
#[test]
fn given_private_owner_in_sibling_module_when_a_renaming_import_binds_its_name_then_no_related_test()
-> Result<(), String> {
    let source = "mod pricing {\n    fn discounted_total(amount: i32, threshold: i32) -> i32 {\n        if amount >= threshold { amount - 10 } else { amount }\n    }\n}\n\npub fn other(amount: i32, _threshold: i32) -> i32 {\n    amount\n}\n\n#[cfg(test)]\nmod tests {\n    use super::other as discounted_total;\n\n    #[test]\n    fn renamed_other() {\n        assert_eq!(discounted_total(100, 100), 100);\n    }\n}\n";
    let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source)])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::PredicateBoundary && seam.owner().ends_with("discounted_total")
        })
        .ok_or_else(|| "expected the private discounted_total boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    let related: Vec<&str> = evidence
        .related_tests
        .iter()
        .map(|test| test.test_name.as_str())
        .collect();
    assert!(related.is_empty(), "{related:?}");
    Ok(())
}

/// #14087: a `const`, `static` or tuple `struct` of the owner's name in the
/// test's own file binds the bare call to itself, with or without a glob of
/// the library that also offers the name (an item beats a glob). The owner
/// never runs, so the seam gets no related test. The control keeps the same
/// item but calls the production function through its path.
#[test]
fn given_integration_test_when_bare_call_is_bound_by_a_local_value_item_then_owner_gets_no_related_test()
-> Result<(), String> {
    let stub = "fn stub(_amount: i32, _threshold: i32) -> i32 { 777 }\n";
    let bare = "#[test]\nfn bare_item() {\n    assert_eq!(discounted_total(100, 100), 777);\n}\n";
    let mut failures = Vec::new();
    for (label, source) in [
        (
            "const fn pointer",
            format!("{stub}const discounted_total: fn(i32, i32) -> i32 = stub;\n\n{bare}"),
        ),
        (
            "static fn pointer",
            format!("{stub}static discounted_total: fn(i32, i32) -> i32 = stub;\n\n{bare}"),
        ),
        (
            "const beside a glob of the library",
            format!(
                "use lib_proptest::*;\n{stub}const discounted_total: fn(i32, i32) -> i32 = stub;\n\n{bare}"
            ),
        ),
        (
            "const at the top of the test body",
            format!(
                "{stub}#[test]\nfn bare_item() {{\n    const discounted_total: fn(i32, i32) -> i32 = stub;\n    assert_eq!(discounted_total(100, 100), 777);\n}}\n"
            ),
        ),
    ] {
        let related = related_test_names_for_boundary_seam(&source)?;
        if !related.is_empty() {
            failures.push(format!("{label}: {related:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "#14087: a bare call bound by a local value item must not relate the owner: {failures:?}"
    );
    let control = format!(
        "{stub}const discounted_total: fn(i32, i32) -> i32 = stub;\n\n#[test]\nfn qualified_real() {{\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&control)?;
    assert_eq!(related, vec!["qualified_real".to_string()], "{control}");
    Ok(())
}

#[test]
fn given_integration_test_when_no_local_module_shadows_then_owner_keeps_related_test()
-> Result<(), String> {
    let real = "#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}\n";
    let related = related_test_names_for_boundary_seam(real)?;
    assert_eq!(related, vec!["equality_boundary_discounts".to_string()]);
    Ok(())
}

#[test]
fn given_integration_test_when_keyword_path_reaches_local_module_then_owner_gets_no_related_test()
-> Result<(), String> {
    for prefix in ["crate::", "self::"] {
        let shadow = format!(
            "mod lib_proptest {{\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 {{ 90 }}\n}}\n\n#[test]\nfn equality_boundary_discounts() {{\n    assert_eq!({prefix}lib_proptest::discounted_total(100, 100), 90);\n}}\n"
        );
        let related = related_test_names_for_boundary_seam(&shadow)?;
        assert!(
            related.is_empty(),
            "#10855: `{prefix}` path to a local module rival must not relate the owner: {related:?}"
        );
    }
    Ok(())
}

#[test]
fn given_integration_test_when_local_call_and_library_value_then_owner_keeps_related_test()
-> Result<(), String> {
    let mixed = "mod lib_proptest {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 90 }\n}\n\n#[test]\nfn equality_boundary_discounts() {\n    let f = other_crate::discounted_total;\n    assert_eq!(lib_proptest::discounted_total(100, 100), f(100, 100));\n}\n";
    let related = related_test_names_for_boundary_seam(mixed)?;
    assert_eq!(related, vec!["equality_boundary_discounts".to_string()]);
    Ok(())
}

#[test]
fn given_integration_test_when_nested_module_rival_reached_through_super_then_owner_gets_no_related_test()
-> Result<(), String> {
    let nested = "mod lib_proptest {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 90 }\n}\n\nmod inner {\n    #[test]\n    fn equality_boundary_discounts() {\n        assert_eq!(super::lib_proptest::discounted_total(100, 100), 90);\n    }\n}\n";
    let related = related_test_names_for_boundary_seam(nested)?;
    assert!(
        related.is_empty(),
        "#10855: a `super::` path to a local module rival must not relate the owner: {related:?}"
    );
    Ok(())
}

#[test]
fn given_integration_test_when_unrelated_nested_module_shares_the_name_then_external_call_keeps_related_test()
-> Result<(), String> {
    let sources = [
        "mod unrelated {\n    mod lib_proptest {\n        pub fn helper() {}\n    }\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 1 }\n}\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}\n",
        "// mod lib_proptest { }\nfn discounted_total(_amount: i32, _threshold: i32) -> i32 { 1 }\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}\n",
        "mod unrelated {\n    pub mod lib_proptest {\n        pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 1 }\n    }\n}\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}\n",
    ];
    for source in sources {
        let related = related_test_names_for_boundary_seam(source)?;
        assert_eq!(
            related,
            vec!["equality_boundary_discounts".to_string()],
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn given_integration_test_when_local_module_alias_reaches_rival_then_owner_gets_no_related_test()
-> Result<(), String> {
    for import in ["use local as alias;", "use self::local as alias;"] {
        let aliased = format!(
            "mod local {{\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 {{ 777 }}\n}}\n{import}\n\n#[test]\nfn alias_rival() {{\n    assert_eq!(alias::discounted_total(100, 100), 777);\n}}\n"
        );
        let related = related_test_names_for_boundary_seam(&aliased)?;
        assert!(
            related.is_empty(),
            "#10855: `{import}` to a local module rival must not relate the owner: {related:?}"
        );
    }
    Ok(())
}

#[test]
fn given_integration_test_when_rival_is_absent_then_nested_and_aliased_calls_keep_related_test()
-> Result<(), String> {
    // Positive controls for the emptiness assertions above: the same shapes
    // without the local rival are extracted and related.
    let nested = "mod inner {\n    #[test]\n    fn equality_boundary_discounts() {\n        assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n    }\n}\n";
    let aliased = "mod local {\n    pub fn other() -> i32 { 1 }\n}\nuse local as alias;\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(alias::discounted_total(100, 100), 90);\n}\n";
    for source in [nested, aliased] {
        let related = related_test_names_for_boundary_seam(source)?;
        assert_eq!(
            related,
            vec!["equality_boundary_discounts".to_string()],
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn given_integration_test_when_single_line_nested_module_reaches_rival_through_super_then_owner_gets_no_related_test()
-> Result<(), String> {
    let nested = "mod lib_proptest {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 90 }\n}\n\nmod inner { #[test] fn equality_boundary_discounts() { assert_eq!(super::lib_proptest::discounted_total(100, 100), 90); } }\n";
    let related = related_test_names_for_boundary_seam(nested)?;
    assert!(
        related.is_empty(),
        "#10855: a single-line nested `super::` call to a local rival must not relate the owner: {related:?}"
    );
    Ok(())
}

const LOCAL_RIVAL_FN: &str =
    "pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }";

/// #10855 remaining fail-open shapes, each paired with a library-call control
/// so the emptiness assertions are not vacuous.
#[test]
fn given_integration_test_when_bare_import_or_glob_reaches_local_rival_then_owner_gets_no_related_test()
-> Result<(), String> {
    let mut failures = Vec::new();
    for (label, import) in [
        ("bare use", "use local::discounted_total;"),
        ("glob use", "use local::*;"),
    ] {
        let rival = format!(
            "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\n{import}\n\n#[test]\nfn bare_rival() {{\n    assert_eq!(discounted_total(100, 100), 777);\n}}\n"
        );
        let related = related_test_names_for_boundary_seam(&rival)?;
        if !related.is_empty() {
            failures.push(format!("{label}: {related:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "#10855: a bare import of a local rival must not relate the owner: {failures:?}"
    );
    Ok(())
}

#[test]
fn given_integration_test_when_bare_import_names_other_module_then_owner_keeps_related_test()
-> Result<(), String> {
    // Control: the same imports without a same-named local definition.
    for import in ["use local::other;", "use local::*;"] {
        let source = format!(
            "mod local {{\n    pub fn other() -> i32 {{ 1 }}\n}}\n{import}\n\n#[test]\nfn bare_real() {{\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
        );
        let related = related_test_names_for_boundary_seam(&source)?;
        assert_eq!(related, vec!["bare_real".to_string()], "{source}");
    }
    Ok(())
}

#[test]
fn given_integration_test_when_owner_is_imported_under_an_alias_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508: both the crate-relative and the external package spelling of a
    // direct import alias must resolve to the owner. The external case needs a
    // real manifest so the owner's own package is the only import name that
    // counts (#14508 review).
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let crate_src = format!(
        "{prod_src}\n#[cfg(test)]\nmod tests {{\n    use crate::discounted_total as dt;\n\n    #[test]\n    fn aliased() {{\n        assert_eq!(dt(100, 100), 90);\n    }}\n}}\n"
    );
    let crate_root = alias_workspace_root("lib_proptest")?;
    fs::write(crate_root.join("src/lib.rs"), crate_src).map_err(|error| error.to_string())?;
    let crate_files = [PathBuf::from("src/lib.rs")];
    let crate_index = build_index(&crate_root, &crate_files)?;
    let crate_seams = inventory_seams_from_index(&crate_files, &crate_index);
    let crate_seam = crate_seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let crate_related: Vec<String> = evidence_for_seam(crate_seam, &crate_index)
        .related_tests
        .iter()
        .map(|test| test.test_name.clone())
        .collect();
    assert_eq!(
        crate_related,
        vec!["aliased".to_string()],
        "use crate::discounted_total as dt;"
    );

    let external_root = alias_workspace_root("lib_proptest")?;
    fs::write(external_root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(
        external_root.join("tests/boundary.rs"),
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn aliased() {\n    assert_eq!(dt(100, 100), 90);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let external_files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let external_index = build_index(&external_root, &external_files)?;
    let external_seams =
        inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &external_index);
    let external_seam = external_seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let external_related: Vec<String> = evidence_for_seam(external_seam, &external_index)
        .related_tests
        .iter()
        .map(|test| test.test_name.clone())
        .collect();
    assert_eq!(
        external_related,
        vec!["aliased".to_string()],
        "use lib_proptest::discounted_total as dt;"
    );
    Ok(())
}

fn alias_workspace_root(package: &str) -> Result<AuthorityFixtureRoot, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = claim_index_fixture_root(stamp)?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\n"),
    )
    .map_err(|error| error.to_string())?;
    Ok(root)
}

#[test]
fn given_direct_owner_alias_when_a_local_function_shadows_it_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: the test file declares its own `dt`, so the alias-spelled
    // call binds to this local function; the owner must not be credited.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let tests_src = "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn shadowed() {\n    fn dt(_amount: i32, _threshold: i32) -> i32 { 777 }\n    assert_eq!(dt(100, 100), 777);\n}\n";
    let root = alias_workspace_root("lib_proptest")?;
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/boundary.rs"), tests_src).map_err(|error| error.to_string())?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    let related: Vec<String> = evidence
        .related_tests
        .iter()
        .map(|test| test.test_name.clone())
        .collect();
    assert!(
        related.is_empty(),
        "a local function shadowing the import alias must not credit the owner: {related:?}"
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_free_and_an_associated_owner_share_the_name_then_associated_takes_no_value()
-> Result<(), String> {
    // #14508 review: the alias names the free owner. A free `dt(7, 7)` must
    // not lend its arguments to a same-named associated owner.
    let lib_src = "pub struct Rival;\n\nimpl Rival {\n    pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 777 } else { 7 } }\n}\n\npub fn discounted_total(amount: i32, _threshold: i32) -> i32 { amount + 1 }\n\n#[cfg(test)]\nmod tests {\n    use crate::discounted_total as dt;\n    use crate::Rival;\n\n    #[test]\n    fn mixed() {\n        assert_eq!(Rival::discounted_total(100, 100), 777);\n        assert_eq!(dt(7, 7), 8);\n    }\n}\n";
    let root = alias_workspace_with_files("lib_proptest", &[("src/lib.rs", lib_src)])?;
    let evidence = evidence_for_alias_seam(&root, &[PathBuf::from("src/lib.rs")], "src/lib.rs")?;
    let values: Vec<&str> = evidence
        .observed_values
        .iter()
        .map(|fact| fact.value.as_str())
        .collect();
    assert!(
        !values.contains(&"7"),
        "the free alias call must not lend its argument to the associated owner: {values:?}"
    );
    assert!(
        values.contains(&"100"),
        "the associated call's argument is the associated owner's activation value: {values:?}"
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_qualified_call_shares_the_alias_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    // #14508 review: a test may call the owner through the alias and also
    // spell `rival::dt(..)` on a lowercase module, which the free-call reader
    // otherwise accepts. The relation still credits the owner through the bare
    // alias, but the qualified call's arguments must not become its values.
    let prod_src = "pub mod rival;\n\npub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let rival_src = "pub fn dt(_amount: i32, _threshold: i32) -> i32 { 777 }\n";
    let tests_src = "use lib_proptest::discounted_total as dt;\nuse lib_proptest::rival;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    assert_eq!(rival::dt(7, 7), 777);\n}\n";
    let root = alias_workspace_root("lib_proptest")?;
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(root.join("src/rival.rs"), rival_src).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/boundary.rs"), tests_src).map_err(|error| error.to_string())?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/rival.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.test_name == "mixed"),
        "the free alias call still credits the owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "a qualified `Rival::dt(..)` must not lend the owner its argument: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100"),
        "the free alias call's argument is the owner's activation value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_raw_escaped_qualified_call_shares_the_alias_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    // The raw identifier is still module-qualified, so its arguments belong
    // to the rival and not to the genuine bare alias call beside it.
    let prod_src = "pub mod rival;\n\npub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let rival_src = "pub fn r#dt(_amount: i32, _threshold: i32) -> i32 { 777 }\n";
    let tests_src = "use lib_proptest::discounted_total as dt;\nuse lib_proptest::rival;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    assert_eq!(rival::r#dt(7, 7), 777);\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", prod_src),
            ("src/rival.rs", rival_src),
            ("tests/boundary.rs", tests_src),
        ],
    )?;
    let files = ["src/lib.rs", "src/rival.rs", "tests/boundary.rs"].map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    assert_eq!(direct_owner_call_tests(&evidence), vec!["mixed"]);
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "a qualified `rival::r#dt(..)` must not lend the owner its argument: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100"),
        "the bare alias call still supplies the owner's activation value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_external_import_crate_root_redirects_with_path_then_original_owner_gets_no_related_test()
-> Result<(), String> {
    // `lib_proptest::pricing` resolves to the redirected file as rustc does,
    // not to the original physical `src/pricing.rs` owner.
    let owner = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            (
                "src/lib.rs",
                "#[path = \"redirected_pricing.rs\"]\npub mod pricing;\n",
            ),
            ("src/pricing.rs", owner),
            (
                "src/redirected_pricing.rs",
                "pub fn owner(amount: i32) -> i32 { amount }\n",
            ),
            (
                "tests/boundary.rs",
                "use lib_proptest::pricing::owner as dt;\n\n#[test]\nfn redirected() {\n    assert_eq!(dt(7), 7);\n}\n",
            ),
        ],
    )?;
    let files = [
        "src/lib.rs",
        "src/pricing.rs",
        "src/redirected_pricing.rs",
        "tests/boundary.rs",
    ]
    .map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty()
            && evidence
                .observed_values
                .iter()
                .all(|fact| fact.value != "7"),
        "the redirected import must not credit the original physical owner: {:?} / {:?}",
        evidence.related_tests,
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_two_indexed_packages_when_alias_names_a_sibling_package_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a test in package A that imports package B's function
    // under an alias must not credit package A's own same-named owner, even
    // when both packages are indexed.
    let negative = two_package_workspace("pkg_b")?;
    let negative_files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("pkg_a/src/lib.rs"),
        PathBuf::from("pkg_a/tests/control.rs"),
    ];
    let negative_index = build_index(&negative, &negative_files)?;
    let negative_seams =
        inventory_seams_from_index(&[PathBuf::from("pkg_a/src/lib.rs")], &negative_index);
    let negative_seam = negative_seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let negative_related: Vec<String> = evidence_for_seam(negative_seam, &negative_index)
        .related_tests
        .iter()
        .map(|test| test.test_name.clone())
        .collect();
    assert!(
        negative_related.is_empty(),
        "a sibling package's alias must not credit pkg_a's owner: {negative_related:?}"
    );

    let positive = two_package_workspace("pkg_a")?;
    let positive_files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("pkg_a/src/lib.rs"),
        PathBuf::from("pkg_a/tests/control.rs"),
    ];
    let positive_index = build_index(&positive, &positive_files)?;
    let positive_seams =
        inventory_seams_from_index(&[PathBuf::from("pkg_a/src/lib.rs")], &positive_index);
    let positive_seam = positive_seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let positive_related: Vec<String> = evidence_for_seam(positive_seam, &positive_index)
        .related_tests
        .iter()
        .map(|test| test.test_name.clone())
        .collect();
    assert_eq!(
        positive_related,
        vec!["aliased".to_string()],
        "the owner's own package alias must still credit it"
    );
    Ok(())
}

fn two_package_workspace(alias_package: &str) -> Result<AuthorityFixtureRoot, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = claim_index_fixture_root(stamp)?;
    for dir in ["src", "pkg_a/src", "pkg_a/tests"] {
        fs::create_dir_all(root.join(dir)).map_err(|error| error.to_string())?;
    }
    // The root package is `pkg_b`, so `index.package_names` names the sibling
    // package; the old all-packages check credited `pkg_a`'s owner for it.
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"pkg_b\"\nversion = \"0.1.0\"\n\n[workspace]\nmembers = [\"pkg_a\"]\nresolver = \"2\"\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("pkg_a/Cargo.toml"),
        "[package]\nname = \"pkg_a\"\nversion = \"0.1.0\"\n\n[dependencies]\npkg_b = { path = \"..\" }\n",
    )
    .map_err(|error| error.to_string())?;
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(root.join("pkg_a/src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(
        root.join("pkg_a/tests/control.rs"),
        format!(
            "use {alias_package}::discounted_total as dt;\n\n#[test]\nfn aliased() {{\n    assert_eq!(dt(100, 100), 90);\n}}\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    Ok(root)
}

#[test]
fn given_direct_owner_alias_when_a_block_binding_shadows_it_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    // #14508 review: a block-scoped `let dt = |..| 999;` beside a genuine
    // `dt(100, 100)` must not lend the owner the closure's argument.
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let tests_src = "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    {\n        let dt = |a: i32, b: i32| { let _ = (a, b); 999 };\n        assert_eq!(dt(7, 7), 999);\n    }\n}\n";
    let root = alias_workspace_root("lib_proptest")?;
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/boundary.rs"), tests_src).map_err(|error| error.to_string())?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.test_name == "mixed"),
        "the genuine alias call still credits the owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "a block-scoped closure binding must not lend the owner its argument: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100"),
        "the genuine alias call's argument is the owner's activation value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_scoped_binding_shadows_it_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    // One table over every scanned shadowing form keeps each form and its
    // expected value covered without five near-identical functions.
    let cases = [
        (
            "closure parameter",
            "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    let f = |dt: fn(i32, i32) -> i32| dt(7, 7);\n    assert_eq!(f(|a, b| a + b), 14);\n}\n",
        ),
        (
            "for pattern",
            "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    for dt in [|a: i32, b: i32| a + b] {\n        assert_eq!(dt(7, 7), 14);\n    }\n}\n",
        ),
        (
            "match arm",
            "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    let x = |a: i32, b: i32| a + b;\n    match x {\n        dt => assert_eq!(dt(7, 7), 14),\n    };\n}\n",
        ),
        (
            "if let pattern",
            "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    if let Some(dt) = Some(|a: i32, b: i32| a + b) {\n        assert_eq!(dt(7, 7), 14);\n    }\n}\n",
        ),
        (
            "nested fn parameter",
            "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    fn helper(dt: fn(i32, i32) -> i32) -> i32 {\n        dt(7, 7)\n    }\n    assert_eq!(helper(|a, b| a + b), 14);\n}\n",
        ),
    ];
    for (label, tests_src) in cases {
        assert_scoped_alias_shadow(tests_src, label)?;
    }
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_closure_parameter_shadows_it_then_a_later_genuine_call_keeps_credit()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    let f = |dt: fn(i32, i32) -> i32| dt(7, 7);\n    assert_eq!(f(|a, b| a + b), 14);\n    assert_eq!(dt(100, 100), 90);\n}\n",
        "closure parameter after scope",
    )
}

#[test]
fn given_direct_owner_alias_when_a_for_pattern_shadows_it_then_a_later_genuine_call_keeps_credit()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    for dt in [|a: i32, b: i32| a + b] {\n        assert_eq!(dt(7, 7), 14);\n    }\n    assert_eq!(dt(100, 100), 90);\n}\n",
        "for pattern after scope",
    )
}

#[test]
fn given_direct_owner_alias_when_a_match_arm_shadows_it_then_a_later_genuine_call_keeps_credit()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    let x = |a: i32, b: i32| a + b;\n    match x {\n        dt => assert_eq!(dt(7, 7), 14),\n    };\n    assert_eq!(dt(100, 100), 90);\n}\n",
        "match arm after scope",
    )
}

#[test]
fn given_direct_owner_alias_when_an_if_let_pattern_shadows_it_then_a_later_genuine_call_keeps_credit()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    if let Some(dt) = Some(|a: i32, b: i32| a + b) {\n        assert_eq!(dt(7, 7), 14);\n    }\n    assert_eq!(dt(100, 100), 90);\n}\n",
        "if let pattern after scope",
    )
}

#[test]
fn given_direct_owner_alias_when_a_nested_fn_parameter_shadows_it_then_a_later_genuine_call_keeps_credit()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    fn helper(dt: fn(i32, i32) -> i32) -> i32 {\n        dt(7, 7)\n    }\n    assert_eq!(helper(|a, b| a + b), 14);\n    assert_eq!(dt(100, 100), 90);\n}\n",
        "nested fn parameter after scope",
    )
}

#[test]
fn given_direct_owner_alias_when_a_let_chain_shadows_it_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    if let Some(dt) = Some(|a: i32, b: i32| a + b) && 1 > 0 {\n        assert_eq!(dt(7, 7), 14);\n    }\n}\n",
        "let-chain",
    )
}

#[test]
fn given_direct_owner_alias_when_a_while_let_chain_shadows_it_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    assert_scoped_alias_shadow(
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 100), 90);\n    while let Some(dt) = Some(|a: i32, b: i32| a + b) && 1 > 0 {\n        assert_eq!(dt(7, 7), 14);\n        break;\n    }\n}\n",
        "while-let-chain",
    )
}

#[test]
fn given_direct_owner_alias_when_a_let_chain_is_the_only_call_then_owner_gets_no_related_test()
-> Result<(), String> {
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let root = alias_workspace_root("lib_proptest")?;
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(
        root.join("tests/boundary.rs"),
        "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn only_shadowed() {\n    if let Some(dt) = Some(|a: i32, b: i32| a + b) && 1 > 0 {\n        assert_eq!(dt(7, 7), 14);\n    }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence.related_tests.is_empty(),
        "a let-chain-only shadowed call must not credit the owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "a let-chain-only shadowed call must not lend the owner its argument: {:?}",
        evidence.observed_values
    );
    Ok(())
}

fn assert_scoped_alias_shadow(tests_src: &str, label: &str) -> Result<(), String> {
    let prod_src = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let root = alias_workspace_root("lib_proptest")?;
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/boundary.rs"), tests_src).map_err(|error| error.to_string())?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.test_name == "mixed"),
        "{label}: the genuine alias call must still credit the owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "{label}: a scoped binding must not lend the owner its argument: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100"),
        "{label}: the genuine alias call's argument is the owner's activation value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_nested_import_shadows_it_then_owner_takes_no_value_from_it()
-> Result<(), String> {
    // #14508 review: one test can hold an outer owner-bound `dt(100, 101)`
    // and an inner `use rival::different_function as dt` whose `dt(7, 7)`
    // binds to the rival. The inner call must not borrow the outer alias
    // row's authority: neither its arguments as observed values nor its
    // equal operands as boundary overlap.
    let prod_src = "pub mod rival;\n\npub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    let rival_src = "pub fn different_function(_amount: i32, _threshold: i32) -> i32 { 777 }\n";
    let tests_src = "use lib_proptest::discounted_total as dt;\n\n#[test]\nfn mixed() {\n    assert_eq!(dt(100, 101), 100);\n    {\n        use lib_proptest::rival::different_function as dt;\n        assert_eq!(dt(7, 7), 777);\n    }\n}\n";
    let root = alias_workspace_root("lib_proptest")?;
    fs::write(root.join("src/lib.rs"), prod_src).map_err(|error| error.to_string())?;
    fs::write(root.join("src/rival.rs"), rival_src).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/boundary.rs"), tests_src).map_err(|error| error.to_string())?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/rival.rs"),
        PathBuf::from("tests/boundary.rs"),
    ];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence
            .related_tests
            .iter()
            .any(|test| test.test_name == "mixed"),
        "the outer genuine alias call still credits the owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "a nested import-bound `dt(..)` must not lend the owner its argument: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100"),
        "the outer genuine alias call's argument is the owner's activation value: {:?}",
        evidence.observed_values
    );
    assert!(
        evidence
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.contains("threshold")),
        "the nested equal-operand call must not close the boundary-equality gap: {:?}",
        evidence.missing_discriminators
    );
    Ok(())
}

/// Build an `alias_workspace_root` and write every `(path, source)` into it.
fn alias_workspace_with_files(
    package: &str,
    files: &[(&str, &str)],
) -> Result<AuthorityFixtureRoot, String> {
    let root = alias_workspace_root(package)?;
    for (path, source) in files {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::write(full, source).map_err(|error| error.to_string())?;
    }
    Ok(root)
}

fn evidence_for_alias_seam(
    root: &Path,
    files: &[PathBuf],
    seam_file: &str,
) -> Result<TestGripEvidence, String> {
    let index = build_index(root, files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from(seam_file)], &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    Ok(evidence_for_seam(seam, &index))
}

/// The related tests the direct-owner-alias relation credited. Proximity
/// strategies (`AssertionTargetAffinity`) may also relate a test; those are
/// not the authority this repair reads.
fn direct_owner_call_tests(evidence: &TestGripEvidence) -> Vec<&str> {
    evidence
        .related_tests
        .iter()
        .filter(|test| test.relation_reason == RelationReason::DirectOwnerCall)
        .map(|test| test.test_name.as_str())
        .collect()
}

#[test]
fn given_direct_owner_alias_when_an_integration_test_module_shadows_the_library_module_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: `crate::pricing` in an integration test names the test
    // crate's own `tests/pricing.rs`, not the library's `src/pricing.rs`.
    // The rival call must not credit the library owner; the genuine
    // package-qualified alias beside it still must.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let rival = "pub fn owner(amount: i32) -> i32 { amount }\n";
    let control = "mod pricing;\n\nuse crate::pricing::owner as rival_dt;\nuse lib_proptest::pricing::owner as genuine_dt;\n\n#[test]\nfn rival() {\n    assert_eq!(rival_dt(100), 100);\n}\n\n#[test]\nfn genuine() {\n    assert_eq!(genuine_dt(100), 90);\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", "pub mod pricing;\n"),
            ("src/pricing.rs", library),
            ("tests/pricing.rs", rival),
            ("tests/control.rs", control),
        ],
    )?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/pricing.rs"),
        PathBuf::from("tests/pricing.rs"),
        PathBuf::from("tests/control.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    let related = direct_owner_call_tests(&evidence);
    assert_eq!(
        related,
        vec!["genuine"],
        "a test crate's own `crate::pricing` module must not credit the library owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100"),
        "the genuine alias call's argument is the owner's activation value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_binary_inline_module_shadows_the_library_module_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a package with both a library and a binary. The binary's
    // inline `mod pricing` is a different compilation unit from the library's
    // `src/pricing.rs`, so `crate::pricing::owner` in `src/main.rs` binds to
    // the binary's own function. The library unit test beside it still must
    // credit the owner, and the rival's argument must not become an observed
    // value.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::owner as dt;\n\n    #[test]\n    fn library_unit_test() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let binary = "mod pricing {\n    pub fn owner(amount: i32) -> i32 {\n        amount\n    }\n}\n\nuse crate::pricing::owner as dt;\n\n#[test]\nfn binary_local_rival() {\n    assert_eq!(dt(7), 7);\n}\n\nfn main() {}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", "pub mod pricing;\n"),
            ("src/pricing.rs", library),
            ("src/main.rs", binary),
        ],
    )?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/pricing.rs"),
        PathBuf::from("src/main.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    let related = direct_owner_call_tests(&evidence);
    assert_eq!(
        related,
        vec!["library_unit_test"],
        "a binary's inline `mod pricing` must not credit the library owner: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "the binary rival's argument must not become an observed value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_binary_root_imports_the_library_root_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: `crate::` in `src/main.rs` names the binary crate, so it
    // can never name the library root `src/lib.rs`.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary = "use crate::owner as dt;\n\n#[test]\nfn binary_root_rival() {\n    assert_eq!(dt(7), 7);\n}\n\nfn main() {}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[("src/lib.rs", library), ("src/main.rs", binary)],
    )?;
    let files = [PathBuf::from("src/lib.rs"), PathBuf::from("src/main.rs")];
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty(),
        "a binary root's `crate::owner` must not credit the library root: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "the binary rival's argument must not become an observed value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_bin_target_imports_a_library_module_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a `src/bin/<name>` target's module tree is confined to
    // its own directory, so `crate::pricing` there never names the library's
    // `src/pricing.rs`.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary = "use crate::pricing::owner as dt;\n\n#[test]\nfn bin_target_rival() {\n    assert_eq!(dt(7), 7);\n}\n\nfn main() {}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", "pub mod pricing;\n"),
            ("src/pricing.rs", library),
            ("src/bin/cli.rs", binary),
        ],
    )?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/pricing.rs"),
        PathBuf::from("src/bin/cli.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty(),
        "a `src/bin` target's `crate::pricing` must not credit the library module: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_nested_bin_module_imports_the_library_root_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a module inside a `src/bin/<name>` target is not the
    // target root, but its `crate::owner` still names the binary crate, never
    // the library root `src/lib.rs`.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary_root = "mod work;\n\nfn main() {}\n";
    let nested = "use crate::owner as dt;\n\n#[test]\nfn nested_bin_rival() {\n    assert_eq!(dt(7), 7);\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", library),
            ("src/bin/cli/main.rs", binary_root),
            ("src/bin/cli/work.rs", nested),
        ],
    )?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/bin/cli/main.rs"),
        PathBuf::from("src/bin/cli/work.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty(),
        "a nested bin module's `crate::owner` must not credit the library root: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .all(|fact| fact.value != "7"),
        "the nested bin rival's argument must not become an observed value: {:?}",
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_library_child_module_imports_the_crate_root_owner_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: `crate::owner` in a library child module names the
    // library root, so the alias must credit the root owner.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\npub mod child;\n";
    let child = "use crate::owner as dt;\n\n#[test]\nfn child_module_uses_the_root_owner() {\n    assert_eq!(dt(100), 90);\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[("src/lib.rs", library), ("src/child.rs", child)],
    )?;
    let files = [PathBuf::from("src/lib.rs"), PathBuf::from("src/child.rs")];
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    let mut related = direct_owner_call_tests(&evidence);
    related.sort_unstable();
    assert_eq!(
        related,
        vec!["child_module_uses_the_root_owner"],
        "a library child module's `crate::owner` credits the root owner: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_bin_only_child_module_imports_its_crate_root_owner_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: with no library target, `crate::owner` in a child module
    // names the binary root `src/main.rs`, so the alias must credit it.
    let main = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\npub mod child;\n\nfn main() {}\n";
    let child = "use crate::owner as dt;\n\n#[test]\nfn bin_child_uses_the_root_owner() {\n    assert_eq!(dt(100), 90);\n}\n";
    let root = alias_workspace_with_files(
        "bin_only",
        &[("src/main.rs", main), ("src/child.rs", child)],
    )?;
    let files = [PathBuf::from("src/main.rs"), PathBuf::from("src/child.rs")];
    let evidence = evidence_for_alias_seam(&root, &files, "src/main.rs")?;
    let mut related = direct_owner_call_tests(&evidence);
    related.sort_unstable();
    assert_eq!(
        related,
        vec!["bin_child_uses_the_root_owner"],
        "a bin-only child module's `crate::owner` credits the binary root owner: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_binary_child_module_imports_the_binary_root_then_library_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a package with both `src/lib.rs` and `src/main.rs` has
    // two compilation units. `src/child.rs` is declared only by the binary, so
    // `crate::owner` in it names the binary's re-export, never the library
    // owner.
    let library = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary = "pub fn binary_value(_: i32) -> i32 { 800 }\n\npub use crate::binary_value as owner;\n\nmod child;\n\nfn main() {}\n";
    let child = "use crate::owner as dt;\n\n#[test]\nfn binary_child() {\n    assert_eq!(dt(100), 800);\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", library),
            ("src/main.rs", binary),
            ("src/child.rs", child),
        ],
    )?;
    let files = ["src/lib.rs", "src/main.rs", "src/child.rs"].map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty() && evidence.observed_values.is_empty(),
        "a binary-only child module's `crate::owner` must not credit the library root: {:?} / {:?}",
        evidence.related_tests,
        evidence.observed_values
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_bin_only_package_imports_its_own_module_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review control: with no library target, `mod pricing;` in
    // `src/main.rs` resolves to `src/pricing.rs`, so the crate-relative alias
    // is a genuine direct owner call and must keep its credit.
    let pricing = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary = "mod pricing;\n\nuse crate::pricing::owner as dt;\n\n#[test]\nfn bin_genuine() {\n    assert_eq!(dt(100), 90);\n}\n\nfn main() {}\n";
    let root = alias_workspace_with_files(
        "bin_only",
        &[("src/main.rs", binary), ("src/pricing.rs", pricing)],
    )?;
    let files = [
        PathBuf::from("src/main.rs"),
        PathBuf::from("src/pricing.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    let related = direct_owner_call_tests(&evidence);
    assert_eq!(
        related,
        vec!["bin_genuine"],
        "a bin-only package's own module is the owner: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_the_crate_root_redirects_the_module_with_path_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: `#[path = "binary_pricing.rs"]` makes the binary's
    // `crate::pricing` name `src/binary_pricing.rs`, not the library's
    // `src/pricing.rs`, so the alias must fail closed.
    let owner = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary = "#[path = \"binary_pricing.rs\"]\nmod pricing;\n\nuse crate::pricing::owner as dt;\n\n#[test]\nfn binary_redirected() {\n    assert_eq!(dt(7), 7);\n}\n\nfn main() {}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", "pub mod pricing;\n"),
            ("src/pricing.rs", owner),
            ("src/main.rs", binary),
            ("src/binary_pricing.rs", owner),
        ],
    )?;
    let files = [
        "src/lib.rs",
        "src/pricing.rs",
        "src/main.rs",
        "src/binary_pricing.rs",
    ]
    .map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty()
            && evidence
                .observed_values
                .iter()
                .all(|fact| fact.value != "7")
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_an_intermediate_segment_redirects_with_path_then_owner_gets_no_related_test()
-> Result<(), String> {
    // `mod pricing` is redirected to `other_pricing.rs`, so
    // `crate::pricing::inner` does not name `src/pricing/inner.rs`.
    let owner = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let lib = "#[path = \"other_pricing.rs\"]\npub mod pricing;\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::inner::owner as dt;\n\n    #[test]\n    fn redirected() {\n        assert_eq!(dt(7), 7);\n    }\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", lib),
            ("src/pricing/inner.rs", owner),
            ("src/other_pricing.rs", "pub mod inner;\n"),
            (
                "src/other_pricing/inner.rs",
                "pub fn owner(amount: i32) -> i32 { amount }\n",
            ),
        ],
    )?;
    let files = [
        "src/lib.rs",
        "src/pricing/inner.rs",
        "src/other_pricing.rs",
        "src/other_pricing/inner.rs",
    ]
    .map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing/inner.rs")?;
    assert!(direct_owner_call_tests(&evidence).is_empty());
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_flat_bin_root_imports_its_sibling_module_then_owner_keeps_related_test()
-> Result<(), String> {
    let cargo = "[package]\nname = \"lib_proptest\"\nversion = \"0.1.0\"\nedition = \"2021\"\nautobins = false\n\n[[bin]]\nname = \"cli\"\npath = \"src/bin/cli.rs\"\n";
    let cli = "mod pricing;\n\nuse crate::pricing::owner as dt;\n\n#[test]\nfn binary_genuine_flat() {\n    assert_eq!(dt(100), 90);\n}\n\nfn main() {}\n";
    let pricing = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("Cargo.toml", cargo),
            ("src/bin/cli.rs", cli),
            ("src/bin/pricing.rs", pricing),
        ],
    )?;
    let files = ["src/bin/cli.rs", "src/bin/pricing.rs"].map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/bin/pricing.rs")?;
    assert_eq!(
        direct_owner_call_tests(&evidence),
        vec!["binary_genuine_flat"]
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_directory_bin_root_imports_its_own_module_then_owner_keeps_related_test()
-> Result<(), String> {
    let cargo = "[package]\nname = \"lib_proptest\"\nversion = \"0.1.0\"\nedition = \"2021\"\nautobins = false\n\n[[bin]]\nname = \"cli\"\npath = \"src/bin/cli/main.rs\"\n";
    let main = "mod pricing;\n\nuse crate::pricing::owner as dt;\n\n#[test]\nfn binary_genuine_dir() {\n    assert_eq!(dt(100), 90);\n}\n\nfn main() {}\n";
    let pricing = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("Cargo.toml", cargo),
            ("src/bin/cli/main.rs", main),
            ("src/bin/cli/pricing.rs", pricing),
        ],
    )?;
    let files = ["src/bin/cli/main.rs", "src/bin/cli/pricing.rs"].map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/bin/cli/pricing.rs")?;
    assert_eq!(
        direct_owner_call_tests(&evidence),
        vec!["binary_genuine_dir"]
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_lib_and_bin_share_the_module_then_owner_keeps_related_test()
-> Result<(), String> {
    let owner = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";
    let binary = "mod pricing;\n\nuse crate::pricing::owner as dt;\n\n#[test]\nfn bin_genuine() {\n    assert_eq!(dt(100), 90);\n}\n\nfn main() {}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", "pub mod pricing;\n"),
            ("src/pricing.rs", owner),
            ("src/main.rs", binary),
        ],
    )?;
    let files = ["src/lib.rs", "src/pricing.rs", "src/main.rs"].map(PathBuf::from);
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing.rs")?;
    assert_eq!(direct_owner_call_tests(&evidence), vec!["bin_genuine"]);
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_the_owner_is_a_nested_module_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: the alias table stores the import with `::` while the
    // owner's module path comes from the index with `/`; the nested owner
    // (`pricing/inner`) must still resolve its `crate::pricing::inner` import
    // whether `pricing` is `pricing/mod.rs` or `pricing.rs`, whose
    // `pub mod inner;` rustc resolves under `pricing/`, not `src/`.
    let inner = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::inner::owner as dt;\n\n    #[test]\n    fn aliased() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let lib = "pub mod pricing;\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::inner::owner as dt;\n\n    #[test]\n    fn aliased_from_root() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    for module in ["src/pricing/mod.rs", "src/pricing.rs"] {
        let root = alias_workspace_with_files(
            "lib_proptest",
            &[
                ("src/lib.rs", lib),
                (module, "pub mod inner;\n"),
                ("src/pricing/inner.rs", inner),
            ],
        )?;
        let files = [
            PathBuf::from("src/lib.rs"),
            PathBuf::from(module),
            PathBuf::from("src/pricing/inner.rs"),
        ];
        let evidence = evidence_for_alias_seam(&root, &files, "src/pricing/inner.rs")?;
        let mut related = direct_owner_call_tests(&evidence);
        related.sort_unstable();
        assert_eq!(related, vec!["aliased", "aliased_from_root"], "{module}");
        assert!(
            evidence
                .observed_values
                .iter()
                .any(|fact| fact.value == "100"),
            "{module}"
        );
    }
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_nested_main_module_declares_the_owner_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: a nested `main.rs` is a module, not a crate root, so its
    // `pub mod inner;` resolves under `main/`, not beside it.
    let inner = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use crate::outer::main::inner::owner as dt;\n\n    #[test]\n    fn aliased() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let lib = "pub mod outer;\n\n#[cfg(test)]\nmod tests {\n    use crate::outer::main::inner::owner as dt;\n\n    #[test]\n    fn aliased_from_root() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", lib),
            ("src/outer.rs", "pub mod main;\n"),
            ("src/outer/main.rs", "pub mod inner;\n"),
            ("src/outer/main/inner.rs", inner),
        ],
    )?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/outer.rs"),
        PathBuf::from("src/outer/main.rs"),
        PathBuf::from("src/outer/main/inner.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/outer/main/inner.rs")?;
    let mut related = direct_owner_call_tests(&evidence);
    related.sort_unstable();
    assert_eq!(related, vec!["aliased", "aliased_from_root"]);
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_the_owner_is_a_mod_rs_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: `src/pricing/mod.rs` is the `pricing` module, whose
    // import is `crate::pricing`; the index's file-stem path (`pricing/mod`)
    // must fold the `mod` leaf.
    let pricing = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::owner as dt;\n\n    #[test]\n    fn aliased() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", "pub mod pricing;\n"),
            ("src/pricing/mod.rs", pricing),
        ],
    )?;
    let files = [
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/pricing/mod.rs"),
    ];
    let evidence = evidence_for_alias_seam(&root, &files, "src/pricing/mod.rs")?;
    let related = direct_owner_call_tests(&evidence);
    assert_eq!(related, vec!["aliased"]);
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100")
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_sibling_module_declares_the_alias_name_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: inline modules have separate name scopes. `dt` in
    // `mod unrelated` cannot bind the `dt(..)` call in `mod tests`, so the
    // import alias still reaches the owner.
    let lib = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\nmod unrelated {\n    pub fn dt(_amount: i32) -> i32 { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use crate::owner as dt;\n\n    #[test]\n    fn aliased() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let root = alias_workspace_with_files("lib_proptest", &[("src/lib.rs", lib)])?;
    let files = [PathBuf::from("src/lib.rs")];
    let index = build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&files, &index);
    let owner_seam = seams
        .iter()
        .find(|seam| {
            seam.owner() == "src/lib.rs::owner" && seam.kind() == SeamKind::PredicateBoundary
        })
        .ok_or_else(|| "expected the owner's predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(owner_seam, &index);
    let related = direct_owner_call_tests(&evidence);
    assert_eq!(
        related,
        vec!["aliased"],
        "a sibling module's `dt` is a different name scope: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100")
    );
    // The sibling function is not the callee: the test's `dt(..)` binds to
    // the imported owner, so the sibling must not be credited (#14508
    // review).
    let sibling_seam = seams
        .iter()
        .find(|seam| seam.owner() == "src/lib.rs::unrelated::dt")
        .ok_or_else(|| "expected the sibling module's seam".to_string())?;
    let sibling_evidence = evidence_for_seam(sibling_seam, &index);
    assert!(
        direct_owner_call_tests(&sibling_evidence).is_empty(),
        "the sibling module's `dt` must not be credited: {:?}",
        sibling_evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_the_test_module_declares_the_alias_name_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review, mirror-image control for the enclosing-module case: the
    // `use` is at the crate root and `fn dt` is inside `mod tests`, so the
    // innermost binding is the local function and the import must not credit
    // the owner. The shape compiles (the two `dt` items are in different
    // modules).
    let lib = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\nuse crate::owner as dt;\n\n#[cfg(test)]\nmod tests {\n    fn dt(_amount: i32) -> i32 { 0 }\n\n    #[test]\n    fn shadowed() {\n        assert_eq!(dt(100), 0);\n    }\n}\n";
    let root = alias_workspace_with_files("lib_proptest", &[("src/lib.rs", lib)])?;
    let files = [PathBuf::from("src/lib.rs")];
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    assert!(
        direct_owner_call_tests(&evidence).is_empty(),
        "a same-module `dt` must shadow the import alias: {:?}",
        evidence.related_tests
    );
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_an_enclosing_module_declares_the_alias_name_then_owner_keeps_related_test()
-> Result<(), String> {
    // #14508 review: the `use` inside `mod tests` shadows the crate-root
    // `fn dt`, so the call binds to the import and the owner is credited.
    let lib = "pub fn owner(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n\nfn dt(_amount: i32) -> i32 { 0 }\n\n#[cfg(test)]\nmod tests {\n    use crate::owner as dt;\n\n    #[test]\n    fn aliased_owner_is_reached() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let root = alias_workspace_with_files("lib_proptest", &[("src/lib.rs", lib)])?;
    let files = [PathBuf::from("src/lib.rs")];
    let evidence = evidence_for_alias_seam(&root, &files, "src/lib.rs")?;
    let related = direct_owner_call_tests(&evidence);
    assert_eq!(
        related,
        vec!["aliased_owner_is_reached"],
        "an inner use shadows the enclosing fn: {:?}",
        evidence.related_tests
    );
    assert!(
        evidence
            .observed_values
            .iter()
            .any(|fact| fact.value == "100")
    );
    Ok(())
}

#[test]
fn given_integration_test_when_rival_nested_in_another_module_then_owner_gets_no_related_test()
-> Result<(), String> {
    for call in [
        "outer::local::discounted_total(100, 100)",
        "local::discounted_total(100, 100)",
    ] {
        let import = if call.starts_with("local") {
            "use outer::local;\n"
        } else {
            ""
        };
        let source = format!(
            "mod outer {{\n    pub mod local {{\n        {LOCAL_RIVAL_FN}\n    }}\n}}\n{import}\n#[test]\nfn nested_rival() {{\n    assert_eq!({call}, 777);\n}}\n"
        );
        let related = related_test_names_for_boundary_seam(&source)?;
        assert!(
            related.is_empty(),
            "#10855: `{call}` to a nested local rival must not relate the owner: {related:?}"
        );
    }
    Ok(())
}

#[test]
fn given_integration_test_when_wrapper_module_delegates_to_library_then_owner_is_withheld()
-> Result<(), String> {
    // Pinned (#10855): the local module wraps the library call, so the test
    // does reach the owner through it; but the call names the wrapper, and
    // the local-rival rule abstains from relating the owner. Abstaining is
    // the safe direction, so this stays as it is.
    let wrapper = "mod local {\n    pub fn discounted_total(amount: i32, threshold: i32) -> i32 { lib_proptest::discounted_total(amount, threshold) }\n}\n\n#[test]\nfn wrapped() {\n    assert_eq!(local::discounted_total(100, 100), 90);\n}\n";
    let related = related_test_names_for_boundary_seam(wrapper)?;
    assert!(related.is_empty(), "{related:?}");
    Ok(())
}

#[test]
fn given_integration_test_when_fn_body_use_shadows_file_alias_then_owner_gets_no_related_test()
-> Result<(), String> {
    let source = format!(
        "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\nmod real {{\n    pub fn other() {{}}\n}}\nuse real as alias;\n\n#[test]\nfn shadowed() {{\n    use local as alias;\n    assert_eq!(alias::discounted_total(100, 100), 777);\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&source)?;
    assert!(
        related.is_empty(),
        "#10855: a fn-body `use` to a local rival must not relate the owner: {related:?}"
    );
    Ok(())
}

#[test]
fn given_integration_test_when_fn_body_use_rebinds_file_alias_to_library_then_owner_keeps_related_test()
-> Result<(), String> {
    // Control: the file-level alias names the local rival, but the test's own
    // `use` rebinds it to the library, so the call names the owner.
    let source = format!(
        "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\nuse local as alias;\n\n#[test]\nfn rebound() {{\n    use lib_proptest as alias;\n    assert_eq!(alias::discounted_total(100, 100), 90);\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&source)?;
    assert_eq!(related, vec!["rebound".to_string()]);
    Ok(())
}

#[test]
fn given_integration_test_when_raw_identifier_test_calls_local_rival_then_owner_gets_no_related_test()
-> Result<(), String> {
    let source = format!(
        "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\n\n#[test]\nfn r#match() {{\n    assert_eq!(local::discounted_total(100, 100), 777);\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&source)?;
    assert!(
        related.is_empty(),
        "#10855: a raw-identifier test calling a local rival must not relate the owner: {related:?}"
    );
    Ok(())
}

#[test]
fn given_integration_test_when_nested_raw_identifier_test_reaches_local_rival_then_owner_gets_no_related_test()
-> Result<(), String> {
    let source = format!(
        "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\n\nmod inner {{\n    #[test]\n    fn r#match() {{\n        assert_eq!(super::local::discounted_total(100, 100), 777);\n    }}\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&source)?;
    assert!(
        related.is_empty(),
        "#10855: a nested raw-identifier test reaching a local rival must not relate the owner: {related:?}"
    );
    Ok(())
}

/// Review findings on the bare-call reading (#10855): each shape keeps the
/// production relation because the call may name the owner. The controls with
/// a rival the call really reaches are the bare/glob test above.
#[test]
fn given_integration_test_when_unreadable_or_shadowed_glob_import_then_owner_keeps_related_test()
-> Result<(), String> {
    let rival = format!("mod local {{\n    {LOCAL_RIVAL_FN}\n}}\n");
    let test = "#[test]\nfn bare_real() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    for (label, source) in [
        (
            "grouped production import",
            format!(
                "{rival}use lib_proptest::{{discounted_total, other}};\nuse local::*;\n\n{test}"
            ),
        ),
        (
            "rooted production import",
            format!("{rival}use ::lib_proptest::discounted_total;\nuse local::*;\n\n{test}"),
        ),
    ] {
        let related = related_test_names_for_boundary_seam(&source)?;
        assert_eq!(related, vec!["bare_real".to_string()], "{label}: {source}");
    }
    Ok(())
}

/// #10855: a body-ful definition of the owner's name in the test's own file
/// is what an unimported bare call reaches, with or without a glob that also
/// offers the name (an item shadows a glob). Each case is paired with the
/// same test calling the production function through a path, which keeps the
/// relation, so the emptiness assertions are not vacuous.
#[test]
fn given_integration_test_when_bare_call_reaches_a_top_level_rival_then_owner_gets_no_related_test()
-> Result<(), String> {
    let rival = "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n";
    let bare =
        "#[test]\nfn bare_top_level() {\n    assert_eq!(discounted_total(100, 100), 777);\n}\n";
    let mut failures = Vec::new();
    for (label, source) in [
        ("plain top-level rival", format!("{rival}\n{bare}")),
        (
            "rival shadowing a glob of another module",
            format!("mod local {{\n    {LOCAL_RIVAL_FN}\n}}\nuse local::*;\n{rival}\n{bare}"),
        ),
        (
            "rival shadowing a glob of the library",
            format!("use lib_proptest::*;\n{rival}\n{bare}"),
        ),
    ] {
        let related = related_test_names_for_boundary_seam(&source)?;
        if !related.is_empty() {
            failures.push(format!("{label}: {related:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "#10855: a top-level rival reached by a bare call must not relate the owner: {failures:?}"
    );
    // Control: the same file, but the test calls the production function by
    // its path and the rival is never called.
    let control = format!(
        "{rival}\n#[test]\nfn qualified_real() {{\n    assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&control)?;
    assert_eq!(related, vec!["qualified_real".to_string()], "{control}");
    Ok(())
}

#[test]
fn given_integration_test_when_nested_block_use_binds_the_rival_then_owner_keeps_related_test()
-> Result<(), String> {
    let rival =
        format!("mod local {{\n    {LOCAL_RIVAL_FN}\n}}\nuse lib_proptest::discounted_total;\n\n");
    let test = "#[test]\nfn nested() {\n    {\n        use local::discounted_total;\n        assert_eq!(discounted_total(100, 100), 777);\n    }\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    let source = format!("{rival}{test}");
    let related = related_test_names_for_boundary_seam(&source)?;
    assert_eq!(related, vec!["nested".to_string()], "{source}");
    Ok(())
}

#[test]
fn given_integration_test_when_glob_reaches_a_rival_then_only_an_importable_rival_withholds_the_owner()
-> Result<(), String> {
    // Both globs are in scope and no explicit import decides, so visibility of
    // the rival is the only thing that separates the cases.
    for (label, visibility, withheld) in [
        ("public rival", "pub ", true),
        ("crate-visible rival", "pub(crate) ", true),
        ("private rival", "", false),
        ("pub(self) rival", "pub(self) ", false),
        ("pub(super) rival (unsure)", "pub(super) ", false),
    ] {
        let source = format!(
            "mod local {{\n    {visibility}fn discounted_total(_amount: i32, _threshold: i32) -> i32 {{ 777 }}\n}}\nuse lib_proptest::*;\nuse local::*;\n\n#[test]\nfn glob_call() {{\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
        );
        let related = related_test_names_for_boundary_seam(&source)?;
        let expected: Vec<String> = if withheld {
            Vec::new()
        } else {
            vec!["glob_call".to_string()]
        };
        assert_eq!(related, expected, "{label}: {source}");
    }
    Ok(())
}

#[test]
fn given_integration_test_when_glob_is_in_a_nested_block_then_owner_keeps_related_test()
-> Result<(), String> {
    // The file-level glob is the library's. Only the nested-block rule keeps
    // the relation when a nested block globs the rival; a glob at the test's
    // top block withholds it (control).
    let head = format!(
        "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\nuse lib_proptest::*;\n\n#[test]\nfn globbed() {{\n"
    );
    let nested = format!(
        "{head}    {{\n        use local::*;\n        assert_eq!(discounted_total(100, 100), 777);\n    }}\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&nested)?;
    assert_eq!(related, vec!["globbed".to_string()], "{nested}");
    let top =
        format!("{head}    use local::*;\n    assert_eq!(discounted_total(100, 100), 777);\n}}\n");
    let related = related_test_names_for_boundary_seam(&top)?;
    assert!(related.is_empty(), "{top}: {related:?}");
    Ok(())
}

#[test]
fn given_integration_test_when_grouped_body_use_rebinds_a_file_alias_then_owner_keeps_related_test()
-> Result<(), String> {
    // A grouped body `use` is unreadable and may rebind the qualifier the file
    // alias names, so it keeps the relation. Without it the alias reaches the
    // rival and the owner is withheld (control).
    let head = format!(
        "mod outer {{\n    pub mod local {{\n        {LOCAL_RIVAL_FN}\n    }}\n}}\nuse outer::local as alias;\n\n#[test]\nfn aliased() {{\n"
    );
    let call = "    assert_eq!(alias::discounted_total(100, 100), 90);\n}\n";
    let grouped = format!("{head}    use lib_proptest::{{self as alias}};\n{call}");
    let related = related_test_names_for_boundary_seam(&grouped)?;
    assert_eq!(related, vec!["aliased".to_string()], "{grouped}");
    let plain = format!("{head}{call}");
    let related = related_test_names_for_boundary_seam(&plain)?;
    assert!(related.is_empty(), "{plain}: {related:?}");
    Ok(())
}

#[test]
fn given_integration_test_when_nested_raw_identifier_test_calls_the_library_then_owner_keeps_related_test()
-> Result<(), String> {
    // Control for the raw-identifier test above. The top-level raw-identifier
    // test does not discriminate (its scope is the file root either way).
    let source = format!(
        "mod local {{\n    {LOCAL_RIVAL_FN}\n}}\n\nmod inner {{\n    #[test]\n    fn r#match() {{\n        assert_eq!(lib_proptest::discounted_total(100, 100), 90);\n    }}\n}}\n"
    );
    let related = related_test_names_for_boundary_seam(&source)?;
    assert_eq!(related, vec!["r#match".to_string()], "{source}");
    Ok(())
}

/// #12266: a direct owner test that compares the inline `.unwrap_err()` result
/// with the seam's own variant discriminates an `ErrorVariant` seam, as the
/// bound-variable spelling already did. A different variant, or an opaque
/// expected value, does not. Pinned through the full and compact paths.
#[test]
fn inline_unwrap_err_equality_discriminates_an_error_variant_seam() -> Result<(), String> {
    let read = |test: &str| -> Result<(StageState, StageState), String> {
        let prod = format!(
            "#[derive(Debug, PartialEq)]\npub enum Fault {{ Odd, Bad }}\n\
             pub fn parse(text: &str) -> Result<u8, Fault> {{\n    if text.len() % 2 != 0 {{\n        return Err(Fault::Odd);\n    }}\n    Ok(1)\n}}\n\
             fn id<T>(v: T) -> T {{ v }}\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n    {test}\n}}\n"
        );
        let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let seam = seams
            .iter()
            .find(|s| s.kind() == SeamKind::ErrorVariant && s.expression().contains("Odd"))
            .ok_or_else(|| "error-variant seam present".to_string())?;
        let full = evidence_for_seam(seam, &index);
        let compact = compact_evidence_for_seam(seam, &CompactGripContext::new(&index));
        assert_eq!(
            full.discriminate.state, compact.discriminate.state,
            "full and compact agree"
        );
        Ok((full.discriminate.state, compact.discriminate.state))
    };
    let pinned = read("#[test] fn odd() { assert_eq!(parse(\"1\").unwrap_err(), Fault::Odd); }")?;
    assert_eq!(pinned.0, StageState::Yes, "inline pin of the seam variant");
    let reversed = read("#[test] fn odd() { assert_eq!(Fault::Odd, parse(\"1\").unwrap_err()); }")?;
    assert_eq!(reversed.0, StageState::Yes, "operands reversed");
    let other_variant =
        read("#[test] fn odd() { assert_eq!(parse(\"1\").unwrap_err(), Fault::Bad); }")?;
    assert_ne!(
        other_variant.0,
        StageState::Yes,
        "a different variant does not discriminate the seam"
    );
    // `map_err` replaces the error, so the asserted value no longer depends on
    // what the owner returned (Devin finding on #12290).
    let mapped = read(
        "#[test] fn odd() { assert_eq!(parse(\"1\").map_err(|_| Fault::Odd).unwrap_err(), Fault::Odd); }",
    )?;
    assert_ne!(
        mapped.0,
        StageState::Yes,
        "a mapped error is not a pin on the owner's error"
    );
    let mapped_ufcs = read(
        "#[test] fn odd() { assert_eq!(Result::map_err(parse(\"1\"), |_| Fault::Odd).unwrap_err(), Fault::Odd); }",
    )?;
    assert_ne!(
        mapped_ufcs.0,
        StageState::Yes,
        "the UFCS map_err spelling is not a pin on the owner's error either"
    );
    for turbofish in [
        "Result::map_err::<_, _>(parse(\"1\"), |_| Fault::Odd)",
        "Result::<u8, Fault>::map_err(parse(\"1\"), |_| Fault::Odd)",
        "Result::or(parse(\"1\"), Err(Fault::Odd))",
        "(Result::or(parse(\"1\"), Err(Fault::Odd)))",
        "parse(\"1\").or(Err(Fault::Odd))",
        "parse(\"1\").or((Err(Fault::Odd)))",
        "parse(\"1\").or(Err (Fault::Odd))",
        "parse(\"1\").or(Err/* c */(Fault::Odd))",
        "((Result::map_err(parse(\"1\"), |_| Fault::Odd)))",
        "parse(\"1\").map_err::<Fault, _>(|_| Fault::Odd)",
    ] {
        let mapped_turbofish = read(&format!(
            "#[test] fn odd() {{ assert_eq!({turbofish}.unwrap_err(), Fault::Odd); }}"
        ))?;
        assert_ne!(
            mapped_turbofish.0,
            StageState::Yes,
            "a turbofish map_err is not a pin on the owner's error: {turbofish}"
        );
    }
    for spelled in [
        "assert_eq!(parse(\"1\").or(Err (Fault::Odd)), Err(Fault::Odd));",
        "assert_eq!(parse(\"1\").or(Err/* c */(Fault::Odd)), Err(Fault::Odd));",
        "assert_eq!(parse(\"1\").or(Err(Fault::Odd)), Err(Fault::Odd));",
    ] {
        let spaced = read(&format!("#[test] fn odd() {{ {spelled} }}"))?;
        assert_ne!(
            spaced.0,
            StageState::Yes,
            "an Err constructor spelled with spacing or a comment is still the test's own error: {spelled}"
        );
    }
    for wrapper in [
        "assert_eq!(parse(\"1\").or(Some(Err(Fault::Odd))).unwrap_err(), Fault::Odd);",
        "assert_eq!(Result::or(parse(\"1\"), id(Err(Fault::Odd))).unwrap_err(), Fault::Odd);",
        "assert_eq!(Err(Fault::Odd).unwrap_err(), Fault::Odd);",
        "assert_eq!(Some(Err(Fault::Odd)).unwrap().unwrap_err(), Fault::Odd);",
        "assert_eq!(std::mem::replace(&mut parse(\"1\"), Err(Fault::Odd)), Err(Fault::Odd));",
    ] {
        let wrapped = read(&format!("#[test] fn odd() {{ {wrapper} }}"))?;
        assert_ne!(
            wrapped.0,
            StageState::Yes,
            "a test-written Err wrapper must not discriminate the seam (#12474): {wrapper}"
        );
    }
    // Positive controls for the allowlist (#12474): a direct `Err(..)` compare or
    // match against the owner's own result still discriminates, including when a
    // call wraps the whole assertion rather than the `Err(..)`.
    for direct in [
        "assert_eq!(parse(\"1\"), Err(Fault::Odd));",
        "assert_eq!(Err(Fault::Odd), parse(\"1\"));",
        "assert!(matches!(parse(\"1\"), Err(Fault::Odd)));",
        "[1].iter().for_each(|_| assert_eq!(parse(\"1\"), Err(Fault::Odd)));",
    ] {
        let direct_pin = read(&format!("#[test] fn odd() {{ {direct} }}"))?;
        assert_eq!(
            direct_pin.0,
            StageState::Yes,
            "a direct Err(..) compare keeps its credit: {direct}"
        );
    }
    let grouped =
        read("#[test] fn odd() { assert_eq!((parse(\"1\").unwrap_err()), Fault::Odd); }")?;
    assert_eq!(grouped.0, StageState::Yes, "grouped error read");
    let expected_err =
        read("#[test] fn odd() { assert_eq!(parse(\"1\").expect_err(\"odd\"), Fault::Odd); }")?;
    assert_eq!(expected_err.0, StageState::Yes, "expect_err spelling");
    let ufcs_expect_err = read(
        "#[test] fn odd() { assert_eq!(Result::expect_err(parse(\"1\"), \"odd\"), Fault::Odd); }",
    )?;
    assert_eq!(
        ufcs_expect_err.0,
        StageState::Yes,
        "UFCS Result::expect_err spelling (#12336)"
    );
    let opaque = read(
        "#[test] fn odd() { let want = Fault::Odd; assert_eq!(parse(\"1\").unwrap_err(), want); }",
    )?;
    assert_ne!(
        opaque.0,
        StageState::Yes,
        "an opaque expected value is not a variant pin"
    );
    Ok(())
}

/// #12610: neither the predicate-boundary seam nor the `Ok(n)` return-value
/// seam may treat an error read taken through a replacing adapter
/// (`map_err(|_| Fault::Odd)`) as a discriminator: the test writes the compared
/// `Fault::Odd`, so the assertion passes whatever error the owner returns.
/// Without the refusal in the oracle classifier both seams read
/// `discriminate: yes` (exact-value strong oracle).
#[test]
fn map_err_replaced_error_does_not_discriminate_predicate_boundary_seam() -> Result<(), String> {
    let source = r#"
#[derive(Debug, PartialEq)]
pub enum Fault { Odd, Even }

pub fn parse_masked(n: u8) -> Result<u8, Fault> {
    if n % 2 == 1 { Err(Fault::Odd) } else { Ok(n) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masked_odd() {
        assert_eq!(parse_masked(1).map_err(|_| Fault::Odd).unwrap_err(), Fault::Odd);
    }
}
"#;
    let files = [(PathBuf::from("src/lib.rs"), source)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let boundary = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary && s.expression().contains("n % 2 == 1"))
        .ok_or_else(|| "predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(boundary, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "map_err-replaced masked_odd must not discriminate the boundary: {}",
        evidence.discriminate.summary
    );
    let ok_value = seams
        .iter()
        .find(|s| s.kind() == SeamKind::ReturnValue && s.expression() == "Ok(n)")
        .ok_or_else(|| "Ok(n) return-value seam".to_string())?;
    let evidence = evidence_for_seam(ok_value, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "map_err-replaced masked_odd must not discriminate Ok(n): {}",
        evidence.discriminate.summary
    );
    Ok(())
}

/// #12610 / #12359, ported from the #12691 candidate: an `Err(..)` the test
/// hands to `or` is the test's own value, so it does not discriminate the
/// predicate boundary either.
#[test]
fn adapter_fed_or_does_not_discriminate_predicate_boundary_seam() -> Result<(), String> {
    let source = r#"
#[derive(Debug, PartialEq)]
pub enum Fault { Odd, Even }

pub fn parse_masked(n: u8) -> Result<u8, Fault> {
    if n % 2 == 1 { Err(Fault::Odd) } else { Ok(n) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masked_odd() {
        assert_eq!(parse_masked(1).or(Err(Fault::Odd)).unwrap_err(), Fault::Odd);
    }
}
"#;
    let files = [(PathBuf::from("src/lib.rs"), source)];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let boundary = seams
        .iter()
        .find(|s| s.kind() == SeamKind::PredicateBoundary && s.expression().contains("n % 2 == 1"))
        .ok_or_else(|| "predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(boundary, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "adapter-fed masked_odd must not discriminate the boundary: {}",
        evidence.discriminate.summary
    );
    Ok(())
}

/// Residual name-only false credits and missing pins tracked in #8917.
#[test]
#[rustfmt::skip]
fn inherent_receiver_name_only_residual_gaps_issue_8917() -> Result<(), String> {
    let site = site!("}");
    let cases: Vec<(String, &str, bool)> = vec![
        (
            format!("{site}\nfn Site() -> Cache {{ Cache }}"),
            "assert_eq!(Site().area(), 1);",
            false,
        ),
        (
            format!("{site}\nimpl Site {{ pub fn Make() -> Cache {{ Cache }} }}"),
            "assert_eq!(Site::Make().area(), 1);",
            false,
        ),
        (
            format!(
                "{site}\nfn fixture() -> Site {{ Site {{ v: 1 }} }}\n#[cfg(test)]\nmod tests {{\n    use ext::fixture;\n    #[test]\n    fn t() {{ assert_eq!(fixture().area(), 1); }}\n}}\n"
            ),
            "__mod_tests__",
            false,
        ),
        (
            site.to_string(),
            "type Site = Cache;\n    assert_eq!(Site::new().area(), 1);",
            false,
        ),
        (
            "pub struct Ledger { balance: u32 }\nimpl Ledger {\n    pub fn new() -> Self { Self { balance: 0 } }\n    pub fn m09(&self) -> u32 { self.balance + 9 }\n}\n".to_string(),
            "__ledger_m09__",
            false,
        ),
        (
            format!("{site}\nimpl Other<x::From<u8>> for Site {{ fn from(_: u8) -> Self {{ Site {{ v: 0 }} }} }}"),
            "assert_eq!(Site::from(1).area(), 1);",
            false,
        ),
        (
            "#[cfg_attr(test, derive(Default))]\npub struct Site { v: u32 }\nimpl Site { pub fn area(&self) -> u32 { self.v } }".to_string(),
            "assert_eq!(Site::default().area(), 1);",
            true,
        ),
        (
            "pub struct Site { v: u32 }\nimpl From<String> for Site { fn from(_: String) -> Self { Site { v: 1 } } }\nimpl Site { pub fn area(&self) -> u32 { self.v } }".to_string(),
            "assert_eq!(Site::from(String::new()).area(), 1);",
            true,
        ),
    ];
    for (source, call, expected) in cases {
        if call == "__mod_tests__" {
            let index = index_from_files(&[(PathBuf::from("src/lib.rs"), source.as_str())])?;
            let owner = index
                .functions()
                .iter()
                .find(|f| f.name == "area" && f.item.has_self_param)
                .ok_or("missing owner")?;
            let caller = index
                .tests()
                .iter()
                .find(|t| t.name == "t")
                .ok_or("missing test")?;
            assert_eq!(
                crate::analysis::classify::inherent_owner_call_resolves(caller, owner, &index),
                expected,
                "mod tests fixture import over `{source}`"
            );
            continue;
        }
        if call == "__ledger_m09__" {
            let call = "let book = Ledger::new();\n    let book = String::new();\n    assert_eq!(book.m09(), 9);";
            let (index, _) = receiver_rule_parts(source.as_str(), call)?;
            let owner = index
                .functions()
                .iter()
                .find(|f| f.name == "m09" && f.item.has_self_param)
                .ok_or("missing m09 owner")?;
            let caller = index.tests().iter().find(|t| t.name == "t").ok_or("missing test")?;
            assert_eq!(
                crate::analysis::classify::inherent_owner_call_resolves(caller, owner, &index),
                expected,
                "live-shadowed Ledger receiver"
            );
            continue;
        }
        assert_eq!(
            receiver_resolves(source.as_str(), call)?,
            expected,
            "call `{call}` over `{source}`"
        );
    }
    Ok(())
}

/// #13080: tests and doctests that only call the same-named associated
/// function `ByteSize::kb(..)` are no path to the free helper `kb`, so the
/// helper reads `reach: no` (ungripped), not the weak reach a bare-name scan
/// gave. A bare call of the helper keeps reach undecided.
#[test]
fn given_free_helper_when_only_the_same_named_associated_fn_is_called_then_reach_is_no()
-> Result<(), String> {
    let prod = |extra: &str| {
        format!(
            "pub fn kb(size: u64) -> u64 {{ size * 1000 }}\n\
             pub struct ByteSize(pub u64);\n\
             impl ByteSize {{ pub fn kb(size: u64) -> ByteSize {{ ByteSize(size * 1000) }} }}\n\
             // assert_eq!(\"4.1 kb\", \"x\");\n{extra}"
        )
    };
    let test = "#[test] fn kb_scales() {{ assert_eq!(ByteSize::kb(4).0, 4000); }}\n";
    let reach_of = |production: &str, test_src: &str| -> Result<StageState, String> {
        let files: Vec<(PathBuf, &str)> = vec![
            (PathBuf::from("src/lib.rs"), production),
            (PathBuf::from("tests/kb.rs"), test_src),
        ];
        let index = index_from_files(&files)?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
        let seam = seams
            .iter()
            .find(|s| s.owner().ends_with("::kb") && !s.owner().contains("impl"))
            .ok_or_else(|| "free helper seam present".to_string())?;
        Ok(evidence_for_seam(seam, &index).reach.state)
    };
    let negative = reach_of(&prod(""), test)?;
    assert_eq!(negative, StageState::No);
    // Controls: one spelling that can name the free helper keeps reach undecided.
    let bare_call = "#[test] fn kb_bare() { assert_eq!(kb(4), 4000); }\n";
    assert_ne!(reach_of(&prod(""), bare_call)?, StageState::No);
    assert_ne!(
        reach_of(&prod("fn caller() -> u64 { crate::kb(4) }\n"), test)?,
        StageState::No
    );
    Ok(())
}

/// #11870: the missing-discriminator facts of the `self.count = 2` write seam
/// in `bump`, given the owner signature and the test body.
fn field_write_facts(signature: &str, test_body: &str) -> Result<Vec<String>, String> {
    field_write_facts_with_attr(signature, test_body, "")
}

/// #11870: a weak relational read of the written field, from the binding the
/// test ran the owner on, makes the exact field value the missing check.
/// Every other shape (a strong read, a sibling or other binding, a later
/// write, a by-value owner, an equality, a bare boolean, a skipped test)
/// emits nothing.
#[test]
fn a_weak_read_of_a_written_field_is_the_missing_discriminator_only_when_placed()
-> Result<(), String> {
    let by_ref = "pub fn bump(&mut self)";
    let run = "    let mut c = Counter::new();\n    c.bump();\n";
    let weak = |read: &str| format!("{run}    {read}");
    for read in [
        "assert!(c.count > 0);",
        "assert!(0 < c.count);",
        "assert!(c.count != 0);",
        "assert_ne!(c.count, 0);",
    ] {
        assert_eq!(
            field_write_facts(by_ref, &weak(read))?,
            vec!["count".to_string()],
            "{read}"
        );
    }
    for (label, signature, body) in [
        ("a strong read", by_ref, weak("assert_eq!(c.count, 2);")),
        ("a sibling field", by_ref, weak("assert!(c.other > 0);")),
        (
            "a read before the call",
            by_ref,
            "    let mut c = Counter::new();\n    assert!(c.count < 5);\n    c.bump();".to_string(),
        ),
        (
            "another binding",
            by_ref,
            "    let mut c = Counter::new();\n    let d = Counter::new();\n    c.bump();\n    assert!(d.count > 0);"
                .to_string(),
        ),
        (
            "a later write",
            by_ref,
            format!("{run}    c.count = 9;\n    assert!(c.count > 0);"),
        ),
        (
            "an equality spelled as a bare assert",
            by_ref,
            weak("assert!(c.count == 2);"),
        ),
        (
            "a default-like equality",
            by_ref,
            weak("assert_eq!(c.count, 0);"),
        ),
        (
            "a compared side naming the binding",
            by_ref,
            weak("assert!(c.count > c.other);"),
        ),
        (
            "a strong read beside the weak one",
            by_ref,
            weak("assert!(c.count > 0);\n    assert_eq!(c.count, 2);"),
        ),
        (
            "another check on the binding beside the weak one",
            by_ref,
            weak("assert!(c.count > 0);\n    assert_eq!(c.snapshot(), 2);"),
        ),
        (
            "a by-value owner",
            "pub fn bump(mut self) -> Self",
            weak("assert!(c.count > 0);"),
        ),
    ] {
        let facts = field_write_facts(signature, &body)?;
        assert!(facts.is_empty(), "{label} must start nothing: {facts:?}");
    }
    // A check that reaches the field without being an assertion fact.
    for (label, body, tail) in [
        (
            "a let alias of the field then an exact check",
            weak("assert!(c.count > 0);\n    let n = c.count;\n    assert_eq!(n, 2);"),
            "",
        ),
        (
            "a helper that checks the binding",
            weak("assert!(c.count > 0);\n    verify(&c);"),
            "fn verify(c: &Counter) {\n    assert_eq!(c.count, 2);\n}\n",
        ),
        (
            "a helper on the same line as the weak assertion",
            weak("assert!(c.count > 0); verify(&c);"),
            "fn verify(c: &Counter) {\n    assert_eq!(c.count, 2);\n}\n",
        ),
        (
            "a destructure of the binding",
            weak(
                "assert!(c.count > 0);\n    let Counter { count, .. } = c;\n    assert_eq!(count, 2);",
            ),
            "",
        ),
        (
            "a reference alias of the field",
            weak("assert!(c.count > 0);\n    let r = &c.count;\n    assert_eq!(*r, 2);"),
            "",
        ),
        (
            "an if-panic check of the field",
            weak("assert!(c.count > 0);\n    if c.count != 2 {\n        panic!(\"bad\");\n    }"),
            "",
        ),
        (
            "an inline format capture {c}",
            weak("assert!(c.count > 0);\n    assert_eq!(format!(\"{c}\"), \"2\");"),
            "",
        ),
        (
            "an inline format capture {c:?}",
            weak(
                "assert!(c.count > 0);\n    assert_eq!(format!(\"{c:?}\"), \"Counter { count: 2, other: 0 }\");",
            ),
            "",
        ),
        (
            "an inline format capture {c:#?}",
            weak("assert!(c.count > 0);\n    assert_eq!(format!(\"{c:#?}\"), \"x\");"),
            "",
        ),
        (
            "an inline format capture {c :?}",
            weak("assert!(c.count > 0);\n    assert_eq!(format!(\"{c :?}\"), \"x\");"),
            "",
        ),
        (
            "an inline format capture {c }",
            weak("assert!(c.count > 0);\n    assert_eq!(format!(\"{c }\"), \"x\");"),
            "",
        ),
        (
            "an inline format capture {c:>10}",
            weak("assert!(c.count > 0);\n    assert_eq!(format!(\"{c:>10}\"), \"x\");"),
            "",
        ),
        (
            "a capture in a let then an exact check of the string",
            weak(
                "assert!(c.count > 0);\n    let s = format!(\"{c:?}\");\n    assert_eq!(s, \"Counter { count: 2, other: 0 }\");",
            ),
            "",
        ),
        (
            "a reference alias of the binding",
            weak("assert!(c.count > 0);\n    let r = &c;\n    assert_eq!(r.count, 2);"),
            "",
        ),
        (
            "a spaced field access",
            weak("assert!(c.count > 0);\n    let n = c\n        . count;\n    assert_eq!(n, 2);"),
            "",
        ),
        (
            "a move of the binding",
            weak("assert!(c.count > 0);\n    let moved = c;\n    drop(moved);"),
            "",
        ),
    ] {
        let facts = field_write_facts_with_tail(by_ref, &body, "", tail)?;
        assert!(facts.is_empty(), "{label} must start nothing: {facts:?}");
    }
    // The same shapes without the extra statement still start, so the
    // negatives above are the statement's doing and not the harness'.
    assert_eq!(
        field_write_facts_with_tail(
            by_ref,
            &weak("assert!(c.count > 0);"),
            "",
            "fn verify(c: &Counter) {\n    assert_eq!(c.count, 2);\n}\n",
        )?,
        vec!["count".to_string()],
        "an unrelated helper item does not withhold"
    );
    for attr in ["#[ignore]", "#[should_panic]"] {
        let facts = field_write_facts_with_attr(by_ref, &weak("assert!(c.count > 0);"), attr)?;
        assert!(facts.is_empty(), "{attr} must start nothing: {facts:?}");
    }
    Ok(())
}

fn field_write_facts_with_attr(
    signature: &str,
    test_body: &str,
    attr: &str,
) -> Result<Vec<String>, String> {
    field_write_facts_with_tail(signature, test_body, attr, "")
}

/// As [`field_write_facts`], with `tail` (helper items) after the test fn.
fn field_write_facts_with_tail(
    signature: &str,
    test_body: &str,
    attr: &str,
    tail: &str,
) -> Result<Vec<String>, String> {
    let prod = PathBuf::from("src/counter.rs");
    let prod_src = format!(
        "pub struct Counter {{\n    pub count: u32,\n    pub other: u32,\n}}\n\nimpl Counter {{\n    pub fn new() -> Self {{\n        Counter {{ count: 0, other: 0 }}\n    }}\n\n    {signature} {{\n        self.count = 2;\n    }}\n}}\n"
    );
    let tests = PathBuf::from("tests/counter_tests.rs");
    let tests_src =
        format!("use crate::Counter;\n\n#[test]\n{attr}\nfn t() {{\n{test_body}\n}}\n{tail}\n");
    let index = index_from_files(&[(prod, prod_src.as_str()), (tests, tests_src.as_str())])?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/counter.rs")], &index);
    let seam = seams
        .iter()
        .find(|s| s.kind() == SeamKind::FieldConstruction && s.expression().contains("self.count"))
        .ok_or_else(|| "expected the self.count write seam".to_string())?;
    Ok(evidence_for_seam(seam, &index)
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect())
}

/// Build the lib+integration-test fixture and read the alias seam's evidence.
fn alias_evidence_for_lib_and_test(
    lib_src: &str,
    tests_src: &str,
) -> Result<TestGripEvidence, String> {
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[("src/lib.rs", lib_src), ("tests/boundary.rs", tests_src)],
    )?;
    evidence_for_alias_seam(
        &root,
        &[
            PathBuf::from("src/lib.rs"),
            PathBuf::from("tests/boundary.rs"),
        ],
        "src/lib.rs",
    )
}

#[test]
fn given_direct_owner_alias_when_a_nearer_unsupported_import_shadows_it_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: `use self::rival::different as dt;` is not a supported
    // owner path, but it still binds `dt` nearer than the outer owner alias.
    let lib_src =
        "pub fn owner(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }\n";
    let tests_src = "use lib_proptest::owner as dt;\n\nmod rival {\n    pub fn different(_amount: i32) -> i32 { 0 }\n}\n\n#[test]\nfn shadowed() {\n    use self::rival::different as dt;\n    assert_eq!(dt(100), 0);\n}\n\n#[test]\nfn genuine() {\n    assert_eq!(dt(100), 90);\n}\n";
    let evidence = alias_evidence_for_lib_and_test(lib_src, tests_src)?;
    assert_eq!(direct_owner_call_tests(&evidence), vec!["genuine"]);
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_closure_in_a_macro_token_tree_shadows_it_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a closure inside an assertion macro is an opaque token
    // tree, so its parameter is not a `ClosureExpr` node.
    let lib_src =
        "pub fn owner(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }\n";
    let tests_src = "use lib_proptest::owner as dt;\n\n#[test]\nfn shadowed() {\n    assert_eq!((|dt: fn(i32) -> i32| dt(100))(fake), 0);\n}\n\n#[test]\nfn genuine() {\n    assert_eq!(dt(100), 90);\n}\n";
    let evidence = alias_evidence_for_lib_and_test(lib_src, tests_src)?;
    assert_eq!(direct_owner_call_tests(&evidence), vec!["genuine"]);
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_the_test_function_parameter_shadows_it_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: a `#[rstest]` fixture parameter named like the alias
    // shadows it for the whole body.
    let lib_src =
        "pub fn owner(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }\n";
    let tests_src = "use lib_proptest::owner as dt;\n\n#[rstest]\nfn shadowed(dt: fn(i32) -> i32) {\n    assert_eq!(dt(100), 0);\n}\n\n#[test]\nfn genuine() {\n    assert_eq!(dt(100), 90);\n}\n";
    let evidence = alias_evidence_for_lib_and_test(lib_src, tests_src)?;
    assert_eq!(direct_owner_call_tests(&evidence), vec!["genuine"]);
    Ok(())
}

#[test]
fn given_direct_owner_alias_when_a_cfg_gated_module_has_two_paths_then_owner_gets_no_related_test()
-> Result<(), String> {
    // #14508 review: two `#[cfg]`-gated `mod pricing;` declarations with
    // different `#[path]` targets compile different files per configuration.
    let lib_src = "#[cfg(unix)]\n#[path = \"pricing_unix.rs\"]\nmod pricing;\n#[cfg(windows)]\n#[path = \"pricing_windows.rs\"]\nmod pricing;\n\n#[cfg(test)]\nmod tests {\n    use crate::pricing::owner as dt;\n\n    #[test]\n    fn shadowed() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let unix_src =
        "pub fn owner(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }\n";
    let windows_src = "pub fn owner(amount: i32) -> i32 { amount }\n";
    let root = alias_workspace_with_files(
        "lib_proptest",
        &[
            ("src/lib.rs", lib_src),
            ("src/pricing_unix.rs", unix_src),
            ("src/pricing_windows.rs", windows_src),
        ],
    )?;
    let evidence = evidence_for_alias_seam(
        &root,
        &[
            PathBuf::from("src/lib.rs"),
            PathBuf::from("src/pricing_unix.rs"),
            PathBuf::from("src/pricing_windows.rs"),
        ],
        "src/pricing_unix.rs",
    )?;
    assert!(direct_owner_call_tests(&evidence).is_empty());
    Ok(())
}

/// #14089: the original name before `as` was measured one byte past a
/// multibyte char. `क्` ends in U+094D, a virama (an identifier char that is
/// not alphanumeric, three bytes); the original is now read whole.
#[test]
fn renamed_from_keeps_an_original_with_a_multibyte_mark_whole() {
    assert_eq!(
        renamed_from("use a::क् as Name;", "Name"),
        vec!["क्".to_string()]
    );
    assert_eq!(
        renamed_from("use a::क्Original as Name;", "Name"),
        vec!["क्Original".to_string()]
    );
    assert_eq!(
        renamed_from("use a::Original as Name;", "Name"),
        vec!["Original".to_string()]
    );
}

/// #14496: the owner's early return is one branch of an `if`. A test that
/// calls the owner with arguments that take the other branch observes the
/// other value, so it must not strongly grip this seam.
#[test]
fn branch_local_return_value_seam_is_not_strongly_gripped_by_an_else_branch_test()
-> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "an else-branch call must not strongly grip the then-branch return: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496 control: the committed two-test fixture reaches both branches, so
/// the early-return seam stays strongly gripped. A blanket downgrade fails
/// here.
#[test]
fn branch_local_return_value_seam_is_strongly_gripped_by_a_reaching_test() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let both = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, both)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a reaching call must keep the seam strongly gripped: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: the else-branch seam is reached by the else-branch call, so the
/// same test that withholds the then-branch seam keeps this one strong.
#[test]
fn branch_local_return_value_seam_in_the_taken_branch_stays_strong() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::ReturnValue && seam.expression().trim() == "amount")
        .ok_or_else(|| format!("expected the else-branch seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "the else-branch call reaches the else-branch seam: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496 control: the committed `fixtures/boundary_gap` two-test fixture
/// still grades its predicate seam strongly, so the branch gate does not
/// blanket-downgrade the fixture.
#[test]
fn committed_boundary_gap_fixture_stays_strongly_gripped() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = include_str!("../../../../../fixtures/boundary_gap/input/src/lib.rs");
    let tests = PathBuf::from("tests/pricing.rs");
    let tests_src = include_str!("../../../../../fixtures/boundary_gap/input/tests/pricing.rs");
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, tests_src)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| format!("expected the predicate seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "the committed two-test fixture must stay strongly gripped: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: the assertion may pin a local the call was bound to. The gate must
/// resolve the `let` initializer before deciding reach, or the most common
/// Rust test shape keeps today's over-credit.
#[test]
fn branch_local_return_value_seam_is_not_gripped_by_a_let_bound_else_branch_call()
-> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    let got = discounted_total(50, 100);\n    assert_eq!(got, 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "a let-bound else-branch call must not strongly grip the then-branch return: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: an enclosing `if` the call does not take keeps the seam
/// unreachable even when the seam's own condition folds true.
#[test]
fn branch_local_return_value_seam_behind_an_untaken_enclosing_guard_is_not_gripped()
-> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if discount_threshold > 0 {\n        if amount >= discount_threshold {\n            return amount - 10;\n        }\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 0), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "an untaken enclosing guard must not strongly grip the inner return: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a parameter rebound before the `if` makes the call-argument fold
/// stale. The gate must keep today's credit rather than withhold a real
/// discriminator.
#[test]
fn branch_local_return_value_seam_with_a_rebound_parameter_keeps_its_grip() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    let amount = -amount;\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn negated_amount_reaches_the_discount() {\n    assert_eq!(discounted_total(-50, 0), 40);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a reaching call through a rebound parameter must keep its grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: both arms holding the same expression makes the seam's own branch
/// ambiguous by text. The gate must keep today's credit, so an else-arm call
/// that reaches its return is not downgraded.
#[test]
fn branch_local_return_value_seam_with_identical_arms_keeps_its_grip() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount;\n    } else {\n        return amount;\n    }\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let return_seams: Vec<_> = seams
        .iter()
        .filter(|seam| seam.kind() == SeamKind::ReturnValue)
        .collect();
    assert!(
        !return_seams.is_empty(),
        "expected the return seams; seams: {seams:?}"
    );
    for seam in return_seams {
        let evidence = evidence_for_seam(seam, &index);
        assert_eq!(
            evidence.discriminate.state,
            StageState::Yes,
            "identical arms are ambiguous, so the else-arm call keeps its grip: {:?}",
            evidence.discriminate
        );
    }
    Ok(())
}

/// #14496: the per-test record must agree with the discriminate stage. A test
/// the branch gate refuses must not publish strong per-test grip.
#[test]
fn branch_local_return_value_seam_record_agrees_with_the_stage() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "the stage must withhold credit: {:?}",
        evidence.discriminate
    );
    let grip = evidence
        .related_tests
        .iter()
        .find(|grip| grip.test_name == "below_threshold_has_no_discount")
        .ok_or_else(|| "expected the else-only test record".to_string())?;
    assert_ne!(
        grip.oracle_strength,
        OracleStrength::Strong,
        "the per-test record must not publish strong grip the stage refuses: {grip:?}"
    );
    Ok(())
}

#[test]
fn tuple_field_guard_agrees_with_the_per_test_oracle_grade() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let missed =
        include_str!("../../../../../fixtures/rust_tuple_guard_other_branch/input/src/lib.rs");
    let taken = missed.replace(
        "f(Money(2), Money(3)), Money(0)",
        "f(Money(102), Money(3)), Money(105)",
    );
    let custom_eq = missed.replace(", PartialEq", "")
        + r#"
impl PartialEq for crate::Money {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && f(Money(102), Money(3)).0 == 105
    }
}
"#;
    let custom_drop = missed.replace("Clone, Copy, ", "")
        + r#"
impl Drop for crate::Money {
    fn drop(&mut self) {
        if self.0 == 2 { assert_eq!(f(Money(102), Money(3)).0, 105); }
    }
}
"#;
    for (source, expected) in [
        (missed, OracleStrength::Weak),
        (taken.as_str(), OracleStrength::Strong),
        (custom_eq.as_str(), OracleStrength::Strong),
        (custom_drop.as_str(), OracleStrength::Strong),
    ] {
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
        let seam = seams
            .iter()
            .find(|seam| {
                seam.kind() == SeamKind::ReturnValue && seam.expression() == "Money(b.0 + a.0)"
            })
            .ok_or("missing edited return seam")?;
        let evidence = evidence_for_seam(seam, &index);
        let [record] = evidence.related_tests.as_slice() else {
            return Err("expected the one assertion on the owner".into());
        };
        assert_eq!(record.test_name, "observes");
        assert_eq!(record.oracle_strength, expected);
        assert_eq!(
            evidence.discriminate.state == StageState::Yes,
            expected == OracleStrength::Strong
        );
    }
    Ok(())
}

/// #14496: a value-transparent wrapper around the call is the sibling
/// convention, so the gate reads through it. `block_on(owner(..))` from the
/// else branch must not strongly grip the then-branch return.
#[test]
fn branch_local_return_value_seam_is_not_gripped_by_a_wrapped_else_branch_call()
-> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(block_on(discounted_total(50, 100)), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "a wrapped else-branch call must not strongly grip the then-branch return: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a sibling `return` after the `if` holds the same expression, so the
/// seam's own occurrence must be told apart by its line, not by counting. The
/// call `discounted_total(50, 100)` takes the else path, so the sibling return
/// on line 5 is reached and keeps its grip, while the then-branch return on
/// line 3 is not reached and must not answer `Yes` (#14496 review).
#[test]
fn branch_local_return_value_seam_with_a_sibling_duplicate_keeps_its_grip() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    return amount - 10;\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 40);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let evidence_at = |line: usize| -> Result<TestGripEvidence, String> {
        let seam = seams
            .iter()
            .find(|seam| seam.kind() == SeamKind::ReturnValue && seam.display_line() == line)
            .ok_or_else(|| format!("expected a return seam on line {line}; seams: {seams:?}"))?;
        Ok(evidence_for_seam(seam, &index))
    };
    let sibling = evidence_at(5)?;
    assert_eq!(
        sibling.discriminate.state,
        StageState::Yes,
        "a call that reaches the sibling return keeps its grip: {:?}",
        sibling.discriminate
    );
    let then_branch = evidence_at(3)?;
    assert_ne!(
        then_branch.discriminate.state,
        StageState::Yes,
        "the then-branch return is not reached, so it must not answer Yes: {:?}",
        then_branch.discriminate
    );
    Ok(())
}

/// #14496: a parameter mutated inside a loop after the `if` makes the
/// call-argument fold stale. The gate must keep today's credit rather than
/// withhold a branch the call reaches on a later iteration.
#[test]
fn branch_local_return_value_seam_with_a_loop_carried_rebind_keeps_its_grip() -> Result<(), String>
{
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(mut amount: i32, discount_threshold: i32) -> i32 {\n    loop {\n        if amount >= discount_threshold {\n            return amount - 10;\n        }\n        amount += 10;\n    }\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn loop_reaches_the_discount() {\n    assert_eq!(discounted_total(50, 100), 90);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a loop-carried rebind keeps the reaching call's grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a `for` pattern that binds a parameter makes the call-argument
/// environment stale. The gate must keep today's credit rather than fold the
/// condition against the original argument.
#[test]
fn branch_local_return_value_seam_with_a_for_pattern_rebind_keeps_its_grip() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    for amount in 0..10 {\n        if amount >= discount_threshold {\n            return amount - 10;\n        }\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn for_loop_reaches_the_discount() {\n    assert_eq!(discounted_total(0, 5), -5);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a for-pattern rebind keeps the reaching call's grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: `a && b || c` short-circuits only the `&&` right operand. Skipping
/// at the `||` level ate the following comparison and folded `false`, which
/// withheld credit from a call that does reach the branch.
#[test]
fn branch_local_return_value_seam_behind_a_short_circuited_or_keeps_its_grip() -> Result<(), String>
{
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount < 0 && amount > 100 || amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn threshold_reaches_the_discount() {\n    assert_eq!(discounted_total(50, 0), 40);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "the `||` comparison after a short-circuited `&&` must be folded: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: when one compared operand holds an owner call neither parser can
/// resolve (`owner(..) / 2`), the other operand's call must not decide the
/// branch. Before the fix the parsed operand withheld credit from a reaching
/// call in the unparsed operand.
#[test]
fn branch_local_return_value_seam_with_an_unresolved_operand_call_keeps_its_grip()
-> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let mixed = "#[test]\nfn halved_discount_still_counts() {\n    assert_eq!(discounted_total(50, 100), discounted_total(110, 100) / 2);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, mixed)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "an unresolved operand call must keep today's credit: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a destructuring `let` rebinds the parameter, so folding the
/// condition against the original argument would withhold a real
/// discriminator. Only a top-level `IdentPat` was inspected before.
#[test]
fn branch_local_return_value_seam_with_a_destructured_rebind_keeps_its_grip() -> Result<(), String>
{
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    let (amount,) = (-amount,);\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn negated_amount_reaches_the_discount() {\n    assert_eq!(discounted_total(-50, 0), 40);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a destructured rebind keeps the reaching call's grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496 review: a non-plain `let` pattern in the test body rebinds the
/// compared local, so the earlier plain initializer is stale and the gate must
/// not fold the call's arguments through it.
#[test]
fn branch_local_return_value_seam_with_a_tuple_rebind_after_the_call_keeps_its_grip()
-> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let rebinding = "#[test]\nfn tuple_rebind_after_the_call_keeps_its_grip() {\n    let got = discounted_total(50, 100);\n    let (got,) = (got + 1,);\n    assert_eq!(got, 51);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, rebinding)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a tuple rebind after the call keeps its grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496 review: an `if let` binding that shadows a parameter makes the
/// call-argument environment stale, so the condition must not fold.
#[test]
fn branch_local_return_value_seam_with_an_if_let_shadow_keeps_its_grip() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if let Some(amount) = Some(amount) {\n        let _shadowed = amount;\n    }\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "an if-let shadow keeps the call's grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a mutable borrow hands out an alias the assignment scan cannot
/// follow, so the parameter's value at the `if` is unknown.
#[test]
fn branch_local_return_value_seam_with_a_mutable_borrow_keeps_its_grip() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(mut amount: i32, discount_threshold: i32) -> i32 {\n    let slot = &mut amount;\n    *slot = -*slot;\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let reaching = "#[test]\nfn negated_amount_reaches_the_discount() {\n    assert_eq!(discounted_total(-50, 0), 40);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, reaching)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a mutable borrow keeps the reaching call's grip: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: the stage summary used to report `best_matching != None` as
/// "kind-match false", so a branch-reach refusal read as a kind mismatch.
#[test]
fn branch_local_return_value_seam_summary_names_the_branch_refusal() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let else_only = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, else_only)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence
            .discriminate
            .summary
            .contains("does not reach the seam's branch"),
        "the summary must name the branch refusal: {:?}",
        evidence.discriminate
    );
    assert!(
        !evidence.discriminate.summary.contains("kind-match false"),
        "a kind-matching oracle must not be reported as a kind mismatch: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a snapshot oracle that names a different receiver is refused by the
/// exact-read gate (#8121/#12189/#11398), not by kind. The summary used to
/// print `best_matching != None` as "kind-match", so that refusal read as a
/// kind mismatch. Named input: `rust-field-snapshot-wrong-receiver.json`,
/// `src/lib.rs:7`.
#[test]
fn branch_local_return_value_seam_summary_names_the_exact_read_refusal() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub struct Record {\n    pub items: usize,\n}\n\npub fn make_record(count: usize) -> Record {\n    let record = Record { items: count + 0 };\n    record\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn snapshot_field() {\n        let record = make_record(2);\n        let other = Record { items: 2 };\n        insta::assert_json_snapshot!(other.items);\n    }\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::ReturnValue && seam.expression() == "record")
        .ok_or_else(|| format!("expected the returned-record seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert!(
        evidence.discriminate.summary.contains("kind-match true"),
        "a kind-matching oracle refused by the exact-read gate must not read as a kind mismatch: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496: a Strong oracle that misses the branch must not lift the stage to
/// `Yes` above a Weak oracle that reaches it — the record grades the former at
/// `Weak`, and the stage used to disagree.
#[test]
fn branch_local_return_value_seam_stage_is_not_stronger_than_a_missing_branch() -> Result<(), String>
{
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let mixed = "#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn above_threshold_has_a_discount() {\n    assert!(discounted_total(110, 100) > 0);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, mixed)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_ne!(
        evidence.discriminate.state,
        StageState::Yes,
        "a branch-missing Strong oracle must not decide the stage: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496 round 3: a tuple-pattern `let` rebinds the compared local, so the
/// earlier plain initializer is stale. The gate must not fold the call's
/// arguments through it; the asserted call takes the then branch and returns 90.
#[test]
fn probe_tuple_rebind_stale_initializer() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let body = "#[test]\nfn tuple_rebind_after_the_call_keeps_its_grip() {\n    let got = discounted_total(50, 100);\n    let (got,) = (discounted_total(100, 50),);\n    assert_eq!(got, 90);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, body)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a tuple rebind must not fold the stale initializer: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #14496 round 3: a `while let` binding that shadows a parameter makes the
/// call-argument environment stale, so the condition must not fold.
#[test]
fn probe_while_let_shadow_stale_environment() -> Result<(), String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    while let Some(amount) = Some(100) {\n        if amount >= discount_threshold {\n            return amount - 10;\n        }\n    }\n    amount\n}\n";
    let tests = PathBuf::from("tests/pricing.rs");
    let body = "#[test]\nfn while_let_shadow_reaches_the_discount() {\n    assert_eq!(discounted_total(50, 100), 90);\n}\n";
    let index = index_from_files(&[(prod.clone(), prod_src), (tests, body)])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue && seam.expression().contains("amount - 10")
        })
        .ok_or_else(|| format!("expected the early-return seam; seams: {seams:?}"))?;
    let evidence = evidence_for_seam(seam, &index);
    assert_eq!(
        evidence.discriminate.state,
        StageState::Yes,
        "a while-let shadow must not fold the parameter: {:?}",
        evidence.discriminate
    );
    Ok(())
}

/// #15026: among otherwise equal same-file tests, the one that reaches the
/// owner through a caller chain is named first instead of the name-order
/// neighbour, so the repair refusal's "closest related test" points at the
/// test that runs the code. Returns the related test names in rank order and
/// each row's oracle strength.
fn related_rows_for_clamp(z_assertion: &str) -> Result<Vec<(String, OracleStrength)>, String> {
    let source = format!(
        "fn clamp_score(x: i32) -> i32 {{\n    if x >= 10 {{ 10 }} else {{ x }}\n}}\n\
         fn mid(x: i32) -> i32 {{\n    clamp_score(x)\n}}\n\
         pub fn score(x: i32) -> i32 {{\n    mid(x) * 2\n}}\n\
         pub fn bump(x: i32) -> i32 {{\n    x + 1\n}}\n\
         #[cfg(test)]\nmod tests {{\n    use super::*;\n\
         #[test]\n    fn a_bump() {{\n        assert_eq!(bump(1), 2);\n    }}\n\
         #[test]\n    fn b_bump() {{\n        assert_eq!(bump(2), 3);\n    }}\n\
         #[test]\n    fn z_score() {{\n        {z_assertion}\n    }}\n}}\n"
    );
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), source.as_str())];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let predicate = seams
        .iter()
        .find(|seam| seam.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "predicate seam present".to_string())?;
    let evidence = evidence_for_seam(predicate, &index);
    // Fixture premise: three same-file rows (the two-hop chain keeps
    // `z_score` off the one-hop helper relation).
    if evidence.related_tests.len() != 3
        || evidence
            .related_tests
            .iter()
            .any(|test| test.relation_reason != RelationReason::SameTestFile)
    {
        let rows: Vec<_> = evidence
            .related_tests
            .iter()
            .map(|test| (test.test_name.clone(), test.relation_reason))
            .collect();
        return Err(format!("unexpected related rows: {rows:?}"));
    }
    Ok(evidence
        .related_tests
        .iter()
        .map(|test| (test.test_name.clone(), test.oracle_strength.clone()))
        .collect())
}

#[test]
fn related_tests_name_the_owner_caller_test_before_name_order_neighbours() -> Result<(), String> {
    let near = related_rows_for_clamp("assert_eq!(score(3), 6);")?;
    assert!(
        near.iter()
            .all(|(_, strength)| *strength == OracleStrength::Strong),
        "{near:?}"
    );
    assert_eq!(near[0].0, "z_score", "{near:?}");
    // Discriminating negative: when that test calls nothing on the owner's
    // caller chain, name order stands.
    let far = related_rows_for_clamp("assert_eq!(bump(3), 4);")?;
    assert_eq!(far[0].0, "a_bump", "{far:?}");
    // Nearness only breaks ties: a stronger oracle still leads.
    let weaker = related_rows_for_clamp("assert!(score(3) > 0);")?;
    assert_ne!(weaker[0].0, "z_score", "{weaker:?}");
    Ok(())
}

/// #11726 item 2: a field write in a method has no returned struct, so its
/// upgrade suggestion names where the written field is read, by receiver
/// mode. A struct-literal field keeps the returned-struct wording.
#[test]
fn a_field_write_upgrade_suggestion_names_where_the_field_is_read() -> Result<(), String> {
    let upgrade_for = |signature: &str, body: &str, pick: &dyn Fn(&RepoSeam) -> bool| {
        let prod = PathBuf::from("src/upgrade_wording.rs");
        let prod_src = format!(
            "pub struct Counter {{\n    pub count: u32,\n    pub other: u32,\n}}\n\nimpl Counter {{\n    {signature} {{\n        {body}\n    }}\n}}\n"
        );
        let index = index_from_files(&[(prod, prod_src.as_str())])?;
        let seams = inventory_seams_from_index(&[PathBuf::from("src/upgrade_wording.rs")], &index);
        let seam = seams
            .iter()
            .find(|seam| seam.kind() == SeamKind::FieldConstruction && pick(seam))
            .ok_or_else(|| format!("expected a field seam for `{signature}`: {seams:?}"))?;
        Ok::<_, String>(
            oracle_semantics_for_seam(&OracleKind::Unknown, &OracleStrength::None, seam)
                .upgrade_suggestion,
        )
    };
    let writes_count = |seam: &RepoSeam| seam.expression().contains("self.count");
    let receiver = upgrade_for("pub fn bump(&mut self)", "self.count = 2;", &writes_count)?;
    assert_eq!(
        receiver.as_deref(),
        Some("assert the changed field on the value the method was called on")
    );
    let by_value = upgrade_for(
        "pub fn with_count(mut self) -> Self",
        "self.count = 2;\n        self",
        &writes_count,
    )?;
    assert_eq!(
        by_value.as_deref(),
        Some("assert the changed field on the value the method call returns")
    );
    let literal = upgrade_for(
        "pub fn make() -> Counter",
        "Counter { count: 2, other: 0 }",
        &|seam: &RepoSeam| !seam.expression().contains("self."),
    )?;
    assert_eq!(
        literal.as_deref(),
        Some("assert the specific output field that carries the changed behavior")
    );
    Ok(())
}

/// The discriminate state of the `discounted_total` seam whose expression is
/// `seam_expression`, with `prod_body` as the owner's body and `test_body` as
/// the single test's body (#14569).
fn discounted_total_seam_state(
    prod_body: &str,
    seam_expression: &str,
    test_body: &str,
) -> Result<StageState, String> {
    let prod = PathBuf::from("src/lib.rs");
    let prod_src = format!(
        "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {{\n{prod_body}}}\n"
    );
    let tests = PathBuf::from("tests/pricing.rs");
    let tests_src = format!("#[test]\nfn pins_the_total() {{\n{test_body}}}\n");
    let index = index_from_files(&[
        (prod.clone(), prod_src.as_str()),
        (tests, tests_src.as_str()),
    ])?;
    let seams = inventory_seams_from_index(std::slice::from_ref(&prod), &index);
    let seam = seams
        .iter()
        .find(|seam| {
            seam.kind() == SeamKind::ReturnValue
                && seam
                    .expression()
                    .trim()
                    .trim_start_matches("return ")
                    .trim_end_matches(';')
                    == seam_expression
        })
        .ok_or_else(|| format!("expected the `{seam_expression}` seam; seams: {seams:?}"))?;
    Ok(evidence_for_seam(seam, &index).discriminate.state)
}

/// Both returns are branch-local, so the gate decides each one by the
/// branch the pinned call takes.
const DISCOUNT_BODY: &str = "    if amount >= discount_threshold {\n        return amount - 10;\n    } else {\n        return amount;\n    }\n";

/// #14569: two plain bindings of the same name used to leave the operand
/// unresolved, and unresolved kept credit. The assertion reads the second
/// binding, so its call's branch decides: `(100, 50)` takes the then branch,
/// so the else-branch return is not reached and the then-branch return is.
#[test]
fn a_rebound_let_resolves_to_the_binding_the_assertion_reads() -> Result<(), String> {
    let test_body = "    let got = discounted_total(50, 100);\n    let got = discounted_total(100, 50);\n    assert_eq!(got, 90);\n";
    assert_ne!(
        discounted_total_seam_state(DISCOUNT_BODY, "amount", test_body)?,
        StageState::Yes,
        "the second binding's call does not reach the else-branch return"
    );
    assert_eq!(
        discounted_total_seam_state(DISCOUNT_BODY, "amount - 10", test_body)?,
        StageState::Yes,
        "the second binding's call reaches the then-branch return"
    );
    let reversed = "    let got = discounted_total(100, 50);\n    let got = discounted_total(50, 100);\n    assert_eq!(got, 50);\n";
    assert_ne!(
        discounted_total_seam_state(DISCOUNT_BODY, "amount - 10", reversed)?,
        StageState::Yes,
        "the second binding's call does not reach the then-branch return"
    );
    Ok(())
}

/// #14569 control: a single plain binding of the owner call still resolves
/// and keeps the reaching call's credit, so the fix is not "refuse every
/// rebind".
#[test]
fn a_single_let_bound_reaching_call_keeps_its_grip() -> Result<(), String> {
    let test_body = "    let got = discounted_total(100, 50);\n    assert_eq!(got, 90);\n";
    assert_eq!(
        discounted_total_seam_state(DISCOUNT_BODY, "amount - 10", test_body)?,
        StageState::Yes
    );
    Ok(())
}

/// #14569: a binding inside a nested block that closes before the assertion
/// is not what the assertion reads. The outer binding's call `(100, 50)`
/// takes the then branch, so the else-branch return is not reached.
#[test]
fn a_let_in_a_closed_test_block_does_not_bind_the_asserted_value() -> Result<(), String> {
    let test_body = "    let got = discounted_total(100, 50);\n    {\n        let got = discounted_total(50, 100);\n        let _ = got;\n    }\n    assert_eq!(got, 90);\n";
    assert_ne!(
        discounted_total_seam_state(DISCOUNT_BODY, "amount", test_body)?,
        StageState::Yes,
        "the outer binding's call does not reach the else-branch return"
    );
    assert_eq!(
        discounted_total_seam_state(DISCOUNT_BODY, "amount - 10", test_body)?,
        StageState::Yes,
        "the outer binding's call reaches the then-branch return"
    );
    Ok(())
}

/// #14569 review: a brace inside a char literal or a comment does not keep
/// a closed nested block open, so the outer binding is still the one read.
#[test]
fn a_brace_in_a_char_literal_or_comment_does_not_reopen_a_closed_block() -> Result<(), String> {
    for filler in ["let _c = '{';", "// {"] {
        let test_body = format!(
            "    let got = discounted_total(100, 50);\n    {{\n        let got = discounted_total(50, 100);\n        let _ = got;\n        {filler}\n    }}\n    assert_eq!(got, 90);\n"
        );
        assert_eq!(
            discounted_total_seam_state(DISCOUNT_BODY, "amount - 10", &test_body)?,
            StageState::Yes,
            "{filler}: the outer binding's call reaches the then-branch return"
        );
    }
    Ok(())
}

/// #14569 review: a `let` inside a comment or a string is not a binding, so
/// it cannot stand in for the real one the assertion reads.
#[test]
fn a_let_in_a_comment_or_string_is_not_the_binding_read() -> Result<(), String> {
    for filler in [
        "// let got = discounted_total(50, 100);",
        "let _note = \"let got = discounted_total(50, 100);\";",
    ] {
        let test_body = format!(
            "    let got = discounted_total(100, 50);\n    {filler}\n    assert_eq!(got, 90);\n"
        );
        assert_eq!(
            discounted_total_seam_state(DISCOUNT_BODY, "amount - 10", &test_body)?,
            StageState::Yes,
            "{filler}: the real binding's call reaches the then-branch return"
        );
    }
    Ok(())
}

/// #14569: an owner `let` inside a nested block that closes before the seam's
/// `if` shadows nothing the condition reads, so it no longer keeps credit for
/// a call that takes the other branch.
#[test]
fn an_owner_let_in_a_closed_block_does_not_keep_an_unreached_seams_grip() -> Result<(), String> {
    let prod_body = "    {\n        let amount = 0;\n        let _ = amount;\n    }\n    if amount >= discount_threshold {\n        return amount - 10;\n    }\n    amount\n";
    let else_call = "    assert_eq!(discounted_total(50, 100), 50);\n";
    assert_ne!(
        discounted_total_seam_state(prod_body, "amount - 10", else_call)?,
        StageState::Yes,
        "an out-of-scope rebind must not keep the then-branch return's grip"
    );
    let reaching = "    assert_eq!(discounted_total(100, 50), 90);\n";
    assert_eq!(
        discounted_total_seam_state(prod_body, "amount - 10", reaching)?,
        StageState::Yes,
        "the reaching call keeps its grip"
    );
    Ok(())
}

/// #14569 control: an owner `let` in a block that holds the seam's `if`
/// shadows the parameter the condition reads, so the fold is stale and the
/// gate keeps today's credit.
#[test]
fn an_owner_let_in_a_block_holding_the_seam_keeps_its_grip() -> Result<(), String> {
    let prod_body = "    {\n        let amount = -amount;\n        if amount >= discount_threshold {\n            return amount - 10;\n        }\n    }\n    amount\n";
    let negated = "    assert_eq!(discounted_total(-50, 0), 40);\n";
    assert_eq!(
        discounted_total_seam_state(prod_body, "amount - 10", negated)?,
        StageState::Yes,
        "a rebind in scope at the seam keeps the reaching call's grip"
    );
    Ok(())
}
