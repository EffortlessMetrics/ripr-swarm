#![cfg(not(ripr_lib_test_skip = "analysis::process_text_memo"))]
use super::*;
use std::cell::Cell;

/// A reading that depends on both the text and the key: the `key`-th word.
fn word(source: &str, key: usize) -> Option<String> {
    source.split_whitespace().nth(key).map(str::to_string)
}

fn weight(answer: &Option<String>) -> usize {
    answer.as_ref().map_or(0, String::len)
}

fn asked(
    memo: &ProcessTextMemo<usize, Option<String>>,
    reads: &Cell<usize>,
    source: &str,
    key: usize,
) -> Option<String> {
    memo.answer(source, &key, weight, || {
        reads.set(reads.get() + 1);
        word(source, key)
    })
}

#[test]
fn an_answer_is_read_once_per_text_and_key() {
    let memo = ProcessTextMemo::default();
    let reads = Cell::new(0);
    for _ in 0..2 {
        assert_eq!(
            asked(&memo, &reads, "alpha beta", 0).as_deref(),
            Some("alpha")
        );
        assert_eq!(
            asked(&memo, &reads, "alpha beta", 1).as_deref(),
            Some("beta")
        );
        assert_eq!(asked(&memo, &reads, "alpha beta", 2), None);
    }
    assert_eq!(reads.get(), 3, "a remembered `None` is an answer too");
    // Same length, one byte differs: its own text, its own answers, and the
    // earlier text keeps its own.
    assert_eq!(
        asked(&memo, &reads, "alpha bete", 1).as_deref(),
        Some("bete")
    );
    assert_eq!(
        asked(&memo, &reads, "alpha beta", 1).as_deref(),
        Some("beta")
    );
    assert_eq!(reads.get(), 4);
    assert_eq!(
        memo.held(),
        (2, 20 + "alpha".len() + "beta".len() + "bete".len())
    );
}

/// The bucket only finds candidates. Two texts forced into one bucket keep
/// separate answers because the text itself is compared.
#[test]
fn texts_in_one_bucket_do_not_answer_for_each_other() {
    let memo: ProcessTextMemo<usize, Option<String>> = ProcessTextMemo::default();
    let reads = Cell::new(0);
    assert_eq!(asked(&memo, &reads, "one two", 0).as_deref(), Some("one"));
    // Move the remembered text under the bucket another text hashes to.
    if let Ok(mut state) = memo.state.lock() {
        let texts: Vec<_> = state.by_hash.drain().flat_map(|(_, texts)| texts).collect();
        state.by_hash.insert(bucket("uno dos"), texts);
    }
    assert_eq!(asked(&memo, &reads, "uno dos", 0).as_deref(), Some("uno"));
    assert_eq!(reads.get(), 2);
    assert_eq!(asked(&memo, &reads, "uno dos", 0).as_deref(), Some("uno"));
    assert_eq!(reads.get(), 2);
}

#[test]
fn the_memo_clears_at_its_limits_and_keeps_answering() {
    let reads = Cell::new(0);
    let texts: ProcessTextMemo<usize, Option<String>> = ProcessTextMemo::with_limits(2, usize::MAX);
    for source in ["a b", "c d", "e f"] {
        assert_eq!(asked(&texts, &reads, source, 1), word(source, 1));
    }
    assert_eq!(texts.held().0, 1);
    // A dropped answer is read again, never guessed.
    let before = reads.get();
    assert_eq!(asked(&texts, &reads, "a b", 1).as_deref(), Some("b"));
    assert_eq!(reads.get(), before + 1);

    // Bytes: the text once, plus each answer's weight.
    let bytes: ProcessTextMemo<usize, Option<String>> = ProcessTextMemo::with_limits(usize::MAX, 8);
    assert_eq!(asked(&bytes, &reads, "ab cd", 0).as_deref(), Some("ab"));
    assert_eq!(bytes.held(), (1, 7));
    // No room for another answer of this text: answered, not remembered.
    let before = reads.get();
    for _ in 0..2 {
        assert_eq!(asked(&bytes, &reads, "ab cd", 1).as_deref(), Some("cd"));
    }
    assert_eq!(reads.get(), before + 2);
    assert_eq!(bytes.held(), (1, 7));
    // Another text that fits alone clears what was held.
    assert_eq!(asked(&bytes, &reads, "xy", 0).as_deref(), Some("xy"));
    assert_eq!(bytes.held(), (1, 4));
    // A text over the limit by itself is answered and never remembered.
    let before = reads.get();
    for _ in 0..2 {
        assert_eq!(
            asked(&bytes, &reads, "much too long", 0).as_deref(),
            Some("much")
        );
    }
    assert_eq!(reads.get(), before + 2);
    assert_eq!(bytes.held(), (1, 4));
}

#[test]
fn threads_that_miss_together_keep_one_answer() {
    let memo: ProcessTextMemo<usize, Arc<String>> = ProcessTextMemo::default();
    let barrier = std::sync::Barrier::new(4);
    let answers: Vec<Arc<String>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|id| {
                let (memo, barrier) = (&memo, &barrier);
                scope.spawn(move || {
                    memo.answer(
                        "shared text",
                        &0,
                        |_| 1,
                        || {
                            barrier.wait();
                            Arc::new(format!("worker {id}"))
                        },
                    )
                })
            })
            .collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().ok())
            .collect()
    });
    assert_eq!(answers.len(), 4);
    let kept = memo.answer("shared text", &0, |_| 1, || Arc::new(String::new()));
    assert!(!kept.is_empty());
    // Every thread got the first insert, as does every later lookup.
    assert!(answers.iter().all(|answer| Arc::ptr_eq(answer, &kept)));
    assert_eq!(memo.held(), (1, "shared text".len() + 1));
}

#[test]
fn the_route_reads_through_a_memo_only_when_given_one() {
    let memo: ProcessTextMemo<usize, Option<String>> = ProcessTextMemo::default();
    let reads = Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        word("alpha beta", 1)
    };
    for _ in 0..2 {
        assert_eq!(
            answer_through(Some(&memo), "alpha beta", &1, weight, read).as_deref(),
            Some("beta")
        );
    }
    assert_eq!(reads.get(), 1);
    for _ in 0..2 {
        assert_eq!(
            answer_through(None, "alpha beta", &1, weight, read).as_deref(),
            Some("beta")
        );
    }
    assert_eq!(reads.get(), 3);
}

/// One-shot commands and tests never enable the memos.
#[test]
fn the_memos_are_off_until_a_process_enables_them() {
    static MEMO: std::sync::LazyLock<ProcessTextMemo<usize, usize>> =
        std::sync::LazyLock::new(ProcessTextMemo::default);
    assert!(enabled(&MEMO).is_none());
}

/// A caller with many keys takes the text once; an entry taken before a
/// clear still answers, and puts nothing into the cleared memo.
#[test]
fn a_taken_text_answers_many_keys_and_survives_a_clear() {
    let memo: ProcessTextMemo<usize, Option<String>> = ProcessTextMemo::with_limits(1, usize::MAX);
    let reads = Cell::new(0);
    let in_text = |text: &TextAnswers<usize, Option<String>>, source: &str, key: usize| {
        memo.answer_in(text, &key, weight, || {
            reads.set(reads.get() + 1);
            word(source, key)
        })
    };
    let first = memo.text("alpha beta");
    assert!(first.is_some());
    let Some(first) = first else { return };
    for _ in 0..2 {
        assert_eq!(in_text(&first, "alpha beta", 0).as_deref(), Some("alpha"));
        assert_eq!(in_text(&first, "alpha beta", 1).as_deref(), Some("beta"));
    }
    assert_eq!(reads.get(), 2);
    // A second text clears the first (limit of one text).
    assert_eq!(asked(&memo, &reads, "gamma", 0).as_deref(), Some("gamma"));
    assert_eq!(memo.held(), (1, 10));
    // The taken entry keeps its answers and reads a new key without
    // charging the memo that no longer holds it.
    assert_eq!(in_text(&first, "alpha beta", 1).as_deref(), Some("beta"));
    assert_eq!(reads.get(), 3);
    for _ in 0..2 {
        assert_eq!(in_text(&first, "alpha beta", 2), None);
    }
    assert_eq!(reads.get(), 5);
    assert_eq!(memo.held(), (1, 10));
}

/// #13754: the whole-file readers a long-lived server keeps give, through
/// their production routes with the memos on, the answers they give with
/// the memos off, for a positive answer, a negative one and an edited text.
#[test]
fn kept_whole_file_readers_equal_fresh_readings() {
    use crate::analysis::syntax::{
        expand_local_test_macros, local_empty_macro_names, module_path_targets,
    };
    use crate::analysis::workspace::unparsed_source_may_mount as may_mount;
    let macros = "macro_rules! cases {\n    ($($name:ident: $value:expr,)*) => {\n        $(\n            #[test]\n            fn $name() {\n                assert_eq!($value, $value);\n            }\n        )*\n    };\n}\ncases! {\n    one: 1,\n    two: 2,\n}\nmacro_rules! nothing { ($($t:tt)*) => {}; }\n";
    let edited = macros.replace("two: 2", "three: 3");
    let paths = "#[path = \"moved.rs\"]\nmod moved;\nmod plain;\n";
    let broken = "fn f( {\n";
    assert!(
        !expand_local_test_macros(macros).is_empty(),
        "fixture premise: a test macro expands"
    );
    assert_ne!(
        expand_local_test_macros(macros),
        expand_local_test_macros(&edited)
    );
    assert!(local_empty_macro_names(macros).contains("nothing"));
    assert!(module_path_targets(paths).is_some_and(|targets| !targets.is_empty()));
    assert_eq!(module_path_targets(broken), None);
    let broken_mount = "mod elsewhere;\nfn f( {\n";
    assert_eq!(may_mount(broken.as_bytes()), Some(false));
    assert_eq!(may_mount(broken_mount.as_bytes()), Some(true));
    assert_eq!(may_mount(paths.as_bytes()), None);
    // Edits that change the other two answers.
    let no_empty_macro = macros.replace("macro_rules! nothing { ($($t:tt)*) => {}; }\n", "");
    let other_paths = paths.replace("moved.rs", "elsewhere.rs");
    assert!(local_empty_macro_names(&no_empty_macro).is_empty());
    assert_ne!(
        module_path_targets(paths),
        module_path_targets(&other_paths)
    );
    let sources = [
        macros,
        edited.as_str(),
        no_empty_macro.as_str(),
        paths,
        other_paths.as_str(),
        broken,
        broken_mount,
        "",
    ];
    let fresh: Vec<_> = sources
        .iter()
        .map(|source| {
            (
                expand_local_test_macros(source),
                local_empty_macro_names(source),
                module_path_targets(source),
                may_mount(source.as_bytes()),
            )
        })
        .collect();
    with_memos_enabled(|| {
        for round in 0..2 {
            for (source, fresh) in sources.iter().zip(&fresh) {
                let kept = (
                    expand_local_test_macros(source),
                    local_empty_macro_names(source),
                    module_path_targets(source),
                    may_mount(source.as_bytes()),
                );
                assert_eq!(&kept, fresh, "round {round}: {source}");
            }
        }
    });
    // Invalid UTF-8 may mount, as it does without the memo.
    assert_eq!(may_mount(&[0xff, 0xfe, 0x00]), Some(true));
}
