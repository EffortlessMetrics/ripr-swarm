#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;
use crate::analysis::rust_index::summarize_file;

#[test]
fn file_snapshot_memo_evicts_least_recently_used_past_its_source_budget() {
    let mut files = FileSnapshots::default();
    let one_mib: Arc<str> = Arc::from("x".repeat(1024 * 1024));
    let budget_files = FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES / one_mib.len();
    let path = |n: usize| PathBuf::from(format!("src/f{n}.rs"));
    let first = files.slot(&path(0), &one_mib);
    for n in 1..budget_files {
        files.slot(&path(n), &one_mib);
    }
    assert_eq!(files.entries.len(), budget_files);
    // A hit refreshes recency and returns the same slot.
    assert!(Arc::ptr_eq(&first, &files.slot(&path(0), &one_mib)));
    // One more file goes past the budget: the least recently used entry
    // (f1, since f0 was just read) leaves; the newest and f0 stay.
    files.slot(&path(budget_files), &one_mib);
    assert!(files.resident_bytes <= FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES);
    assert!(files.entries.contains_key(&path(0)));
    assert!(!files.entries.contains_key(&path(1)));
    assert!(files.entries.contains_key(&path(budget_files)));
    // A source larger than the whole budget is still served and kept
    // alone rather than evicting itself.
    let huge: Arc<str> = Arc::from("y".repeat(FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES + 1));
    files.slot(&path(999), &huge);
    assert_eq!(files.entries.len(), 1);
    assert!(files.entries.contains_key(&path(999)));
    // A replaced source releases its old bytes from the account.
    let small: Arc<str> = Arc::from("fn f() {}");
    files.slot(&path(999), &small);
    assert_eq!(files.resident_bytes, small.len());
}

#[test]
fn evicted_file_snapshot_is_rebuilt_while_held_readers_keep_their_tree() -> Result<(), String> {
    use crate::analysis::rust_index::FileFacts;
    let padding = format!("// {}\n", "x".repeat(1024 * 1024));
    let budget_files = FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES / padding.len();
    let path = |n: usize| PathBuf::from(format!("src/f{n}.rs"));
    let mut index = RustIndex::default();
    for n in 0..=budget_files {
        let source = format!("{padding}fn f{n}() {{}}\n");
        index.insert_file_only(
            path(n),
            FileFacts {
                path: path(n),
                source: source.into(),
                ..FileFacts::default()
            },
        );
    }
    let memos = SourceSyntaxMemos::default();
    let held = memos.get(&index, &path(0)).ok_or("first snapshot")?;
    let again = memos.get(&index, &path(0)).ok_or("memoized snapshot")?;
    assert!(Arc::ptr_eq(&held, &again), "a resident snapshot is shared");
    for n in 1..=budget_files {
        memos.get(&index, &path(n)).ok_or("later snapshot")?;
    }
    let resident = memos.files.lock().map_err(|e| e.to_string())?;
    assert!(!resident.entries.contains_key(&path(0)));
    assert!(resident.resident_bytes <= FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES);
    drop(resident);
    let rebuilt = memos.get(&index, &path(0)).ok_or("rebuilt snapshot")?;
    assert!(
        !Arc::ptr_eq(&held, &rebuilt),
        "an evicted snapshot is rebuilt"
    );
    let held_text = held.tree().ok_or("held tree")?.syntax().text().to_string();
    let rebuilt_text = rebuilt
        .tree()
        .ok_or("rebuilt tree")?
        .syntax()
        .text()
        .to_string();
    assert_eq!(held_text, rebuilt_text);
    assert!(held_text.ends_with("fn f0() {}\n"));
    Ok(())
}

#[test]
fn root_impl_lines_cover_only_direct_root_impls() {
    // Lines: 1 impl A, 2-4 mod m (with a nested impl B on 3), 5-7 impl C
    // spanning three lines, 8 fn with a local impl D.
    let source = "impl A { fn a() {} }\nmod m {\n    impl B { fn b() {} }\n}\nimpl C {\n    fn c() {}\n}\nfn f() { impl D {} }\n";
    let snapshot = SourceSnapshot::new(source);
    // The nested `impl B` (line 3) and the fn-local `impl D` (line 8) are
    // not root items; a descendants-wide answer would include them.
    assert_eq!(snapshot.root_impl_lines(), &[(1, 1), (5, 7)]);
    assert!(
        SourceSnapshot::new("fn broken( {")
            .root_impl_lines()
            .is_empty()
    );
}

#[test]
fn fragment_memo_is_bounded_by_entry_count_and_text_size() -> Result<(), String> {
    let memos = SourceSyntaxMemos::default();
    let len = |memos: &SourceSyntaxMemos| {
        memos
            .fragments
            .lock()
            .map(|m| m.len())
            .map_err(|e| e.to_string())
    };
    let large = format!("fn big() {{ {} }}", "let a = 1; ".repeat(300));
    assert!(large.len() > FRAGMENT_MEMO_MAX_TEXT_BYTES);
    assert!(memos.parse_fragment(&large).is_some());
    assert_eq!(len(&memos)?, 0);
    for n in 0..FRAGMENT_MEMO_MAX_ENTRIES + 10 {
        assert!(memos.parse_fragment(&format!("fn f{n}() {{}}")).is_some());
    }
    assert_eq!(len(&memos)?, FRAGMENT_MEMO_MAX_ENTRIES);
    Ok(())
}

#[test]
fn fragment_parses_share_only_exact_bytes_and_clones_start_empty() -> Result<(), String> {
    let memos = SourceSyntaxMemos::default();
    let text = "fn subject() { assert!(Widget.read()); }";
    let first = memos.parse_fragment(text).ok_or("first parse")?.tree();
    let second = memos.parse_fragment(text).ok_or("shared parse")?.tree();
    assert!(std::ptr::eq(
        first.syntax().green(),
        second.syntax().green()
    ));
    let asynchronous = "async fn subject() { assert!(Widget.read()); }";
    let other = memos
        .parse_fragment(asynchronous)
        .ok_or("async parse")?
        .tree();
    assert!(!std::ptr::eq(
        first.syntax().green(),
        other.syntax().green()
    ));
    assert!(memos.parse_fragment("fn broken( {").is_none());
    assert!(memos.parse_fragment("fn broken( {").is_none());
    let count = memos.fragments.lock().map_err(|e| e.to_string())?.len();
    assert_eq!(count, 3);
    let cloned = memos.clone();
    assert!(
        cloned
            .fragments
            .lock()
            .map_err(|e| e.to_string())?
            .is_empty()
    );
    std::thread::scope(|threads| -> Result<(), String> {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                threads.spawn(|| {
                    memos
                        .parse_fragment(text)
                        .ok_or("thread parse")
                        .map(|p| p.tree().syntax().text().to_string())
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(
                handle
                    .join()
                    .map_err(|p| format!("fragment worker: {p:?}"))??,
                text
            );
        }
        Ok(())
    })?;
    assert_eq!(memos.fragments.lock().map_err(|e| e.to_string())?.len(), 3);
    Ok(())
}

const FILE: &str = "src/lib.rs";

fn index(source: &str) -> RustIndex {
    let mut index = RustIndex::default();
    index.insert_file(
        PathBuf::from(FILE),
        summarize_file(PathBuf::from(FILE), source.into()),
        true,
    );
    index
}

fn snapshot(index: &RustIndex) -> Result<Arc<SourceSnapshot>, String> {
    index
        .source_syntax
        .get(index, Path::new(FILE))
        .ok_or_else(|| "indexed source missing".to_string())
}

#[test]
fn shadow_miss_computes_without_holding_memo_lock() -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let index = index("fn subject() {}");
    let snapshot = snapshot(&index)?;
    let key = |name: &str| -> ShadowKey { (name.to_owned(), 1, 1, name.to_owned(), false, None) };
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let first_snapshot = Arc::clone(&snapshot);
    let first = std::thread::spawn(move || {
        first_snapshot.shadow_answer(key("first"), || {
            // A failed send or recv only means the test already gave up.
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
            true
        })
    });
    let entered = entered_rx.recv_timeout(Duration::from_secs(5));
    let (done_tx, done_rx) = mpsc::channel::<bool>();
    let second_snapshot = Arc::clone(&snapshot);
    let second = std::thread::spawn(move || {
        let answer = second_snapshot.shadow_answer(key("second"), || false);
        let _ = done_tx.send(answer);
    });
    // A different key must finish while the first computation is blocked.
    let while_first_blocked = if entered.is_ok() {
        done_rx.recv_timeout(Duration::from_secs(5))
    } else {
        Err(mpsc::RecvTimeoutError::Timeout)
    };
    // Always release the first worker, including on timeout, so a
    // lock-held regression fails instead of deadlocking the suite.
    let _ = release_tx.send(());
    let first_answer = first
        .join()
        .map_err(|e| format!("first worker panicked: {e:?}"))?;
    second
        .join()
        .map_err(|e| format!("second worker panicked: {e:?}"))?;
    entered.map_err(|e| format!("first computation never started: {e}"))?;
    let second_answer = while_first_blocked
        .map_err(|e| format!("a different key stalled behind the first compute: {e}"))?;
    assert!(first_answer);
    assert!(!second_answer);
    // Both answers are now cached: a recompute would return the opposite.
    assert!(snapshot.shadow_answer(key("first"), || false));
    assert!(!snapshot.shadow_answer(key("second"), || true));
    assert_eq!(
        snapshot
            .shadow_computations
            .load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    Ok(())
}

#[test]
fn source_snapshot_reuses_parse_and_scopes_across_threads_and_owners() -> Result<(), String> {
    let index = index("fn first() {} fn second() {}\n#[test] fn subject() { first(); second(); }");
    let snapshot = snapshot(&index)?;
    let caller = index.tests().iter().next().ok_or("test")?;
    let scopes = snapshot.name_scopes(caller).ok_or("scopes")?;
    std::thread::scope(|threads| -> Result<(), String> {
        let mut handles = Vec::new();
        for _ in 0..8 {
            let index = &index;
            let snapshot = &snapshot;
            let scopes = &scopes;
            handles.push(threads.spawn(move || -> Result<(), String> {
                let shared = index
                    .source_syntax
                    .get(index, Path::new(FILE))
                    .ok_or("snapshot")?;
                assert!(Arc::ptr_eq(snapshot, &shared));
                assert!(Arc::ptr_eq(
                    scopes,
                    &shared.name_scopes(caller).ok_or("scopes")?
                ));
                for owner in index.functions().iter() {
                    assert_eq!(shared.declaration_is_async(owner), Some(false));
                }
                Ok(())
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|payload| format!("snapshot worker failed: {payload:?}"))??;
        }
        Ok(())
    })?;
    Ok(())
}

/// #15185 production path: two distinct authored tests of one module ask
/// the snapshot for their scopes, and both answers share the module and
/// file scopes the snapshot's one index built. The per-call path, used as
/// the negative control, builds fresh module and file scopes for each
/// caller, so a snapshot that rebuilt its index per caller would fail the
/// pointer checks even though every scope compares equal.
#[test]
fn distinct_tests_of_one_module_share_the_snapshot_index_scopes() -> Result<(), String> {
    let index = index(
        "mod helpers { pub fn f() {} }\nuse helpers::f;\nmod t {\n    use super::*;\n    #[test]\n    fn a() { f(); }\n    #[test]\n    fn b() { f(); }\n}\n",
    );
    let snapshot = snapshot(&index)?;
    let test = |name: &str| {
        index
            .tests()
            .iter()
            .find(|test| test.name == name)
            .ok_or(format!("test `{name}` indexed"))
    };
    let (a, b) = (test("a")?, test("b")?);
    if a.start_line == b.start_line {
        return Err("the two tests must be distinct callers".to_string());
    }
    let a_scopes = snapshot.name_scopes(a).ok_or("scopes of `a`")?;
    let b_scopes = snapshot.name_scopes(b).ok_or("scopes of `b`")?;
    if Arc::ptr_eq(&a_scopes, &b_scopes) {
        return Err("distinct callers must keep distinct cached answers".to_string());
    }
    for scopes in [&a_scopes, &b_scopes] {
        if scopes.scopes.len() != 3 {
            return Err(format!(
                "expected body, module and file scopes, got {}",
                scopes.scopes.len()
            ));
        }
        if scopes.scopes[1].globs != vec![Some(vec!["super".to_string()])] {
            return Err("the module scope must hold `use super::*`".to_string());
        }
        if scopes.scopes[2].imports_of("f").next().is_none() {
            return Err("the file scope must hold `use helpers::f`".to_string());
        }
    }
    if !Arc::ptr_eq(&a_scopes.scopes[1], &b_scopes.scopes[1])
        || !Arc::ptr_eq(&a_scopes.scopes[2], &b_scopes.scopes[2])
    {
        return Err("both tests must read the module and file scopes of one index".to_string());
    }

    // Negative control: the per-call path builds equal but fresh scopes.
    let tree = snapshot.parse.as_ref().ok_or("parsed source")?.tree();
    let direct = |test: &TestSummary| {
        name_scopes_for_test_caller(
            &tree,
            &snapshot.lines,
            None,
            test.start_line,
            &test.name,
            test.generated,
        )
        .ok_or(format!("direct scopes of `{}`", test.name))
    };
    let (a_direct, b_direct) = (direct(a)?, direct(b)?);
    if a_direct.scopes[1] != a_scopes.scopes[1] || a_direct.scopes[2] != a_scopes.scopes[2] {
        return Err("the per-call scopes must equal the indexed scopes".to_string());
    }
    if Arc::ptr_eq(&a_direct.scopes[1], &b_direct.scopes[1])
        || Arc::ptr_eq(&a_direct.scopes[2], &b_direct.scopes[2])
    {
        return Err("the control must build fresh scopes per caller".to_string());
    }
    Ok(())
}

#[test]
fn source_snapshot_preserves_qualifiers_ambiguity_and_complete_query_identity() -> Result<(), String>
{
    let index = index(
        "pub(crate)\nasync\nfn first() {} fn second() {}\nmod a { fn same() {} } mod b { async fn same() {} }",
    );
    let snapshot = snapshot(&index)?;
    let first = index
        .functions()
        .iter()
        .find(|f| f.name == "first")
        .ok_or("first")?;
    assert_eq!(snapshot.declaration_is_async(first), Some(true));
    let second = index
        .functions()
        .iter()
        .find(|f| f.name == "second")
        .ok_or("second")?;
    assert_eq!(snapshot.declaration_is_async(second), Some(false));
    // Even an artificial symbol-id collision must not borrow another
    // name/coordinate's answer. Same-line same-name ambiguity stays unknown.
    let mut collision = second.clone();
    collision.id = first.id.clone();
    assert_eq!(snapshot.declaration_is_async(&collision), Some(false));
    for function in index.functions().iter().filter(|f| f.name == "same") {
        assert_eq!(snapshot.declaration_is_async(function), None);
    }
    let mut missing = first.clone();
    missing.start_line = 100;
    assert_eq!(snapshot.declaration_is_async(&missing), None);
    Ok(())
}

#[test]
fn source_snapshot_keeps_same_line_lexical_ambiguity_and_scope_refusals() -> Result<(), String> {
    let index = index(
        "mod a { #[test] fn same() {} } mod b { #[test] fn same() {} }\n#[cfg(test)] mod gated { fn helper() {} }\nfn outer() { fn nested() {} }\n",
    );
    let snapshot = snapshot(&index)?;
    assert_eq!(index.tests().len(), 2);
    for caller in index.tests().iter() {
        assert!(snapshot.name_scopes(caller).is_none());
    }
    let nested = snapshot
        .item_nesting("helper", 2, false)
        .ok_or("module helper")?;
    assert_eq!(nested.modules, ["gated"]);
    assert!(nested.cfg_gated);
    assert!(snapshot.item_nesting("nested", 3, false).is_none());
    assert!(snapshot.item_nesting("same", 1, false).is_none());
    Ok(())
}

#[test]
fn source_snapshot_replacement_clone_and_removal_cannot_reuse_stale_facts() -> Result<(), String> {
    let mut original = index("fn helper() {}\n#[test] fn subject() {}\n");
    let old = snapshot(&original)?;
    let helper = original
        .functions()
        .iter()
        .find(|f| f.name == "helper")
        .ok_or("helper")?
        .clone();
    assert_eq!(old.declaration_is_async(&helper), Some(false));
    let mut cloned = original.clone();
    assert!(!Arc::ptr_eq(&old, &snapshot(&cloned)?));
    cloned.insert_file(
        PathBuf::from(FILE),
        summarize_file(
            PathBuf::from(FILE),
            "async fn helper() {}\n#[test] fn subject() {}\n".into(),
        ),
        true,
    );
    assert_eq!(snapshot(&cloned)?.declaration_is_async(&helper), Some(true));
    assert_eq!(
        snapshot(&original)?.declaration_is_async(&helper),
        Some(false)
    );
    // This test-only edit bypasses insert_file and keeps every coordinate.
    original
        .file_data_mut(Path::new(FILE))
        .ok_or("file")?
        .source = "fn broken( {".into();
    let unknown = snapshot(&original)?;
    assert_eq!(unknown.declaration_is_async(&helper), None);
    assert!(unknown.parse.is_none());
    assert!(Arc::ptr_eq(&unknown, &snapshot(&original)?));
    original.remove_file(Path::new(FILE));
    assert!(
        original
            .source_syntax
            .get(&original, Path::new(FILE))
            .is_none()
    );
    Ok(())
}
