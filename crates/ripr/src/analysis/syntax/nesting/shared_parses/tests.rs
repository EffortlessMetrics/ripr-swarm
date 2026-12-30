#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::{MAX_SOURCE_BYTES, MIN_TEXT_BYTES, SharedParses, text_hash};
use ra_ap_syntax::{Edition, SourceFile};
use std::cell::Cell;
use std::sync::Mutex;

fn source(name: &str) -> String {
    let mut text = format!("pub fn {name}() -> u32 {{ 1 }}\n");
    while text.len() < MIN_TEXT_BYTES {
        text.push_str("// filler line\n");
    }
    text
}

/// Asks `shared` for `text`, checks the tree is the one of `text`, and says
/// whether it had to be parsed.
fn parses(shared: &SharedParses, text: &str) -> bool {
    let parsed = Cell::new(false);
    let (parse, error_count) = shared.parse(text, |text| {
        parsed.set(true);
        let parse = SourceFile::parse(text, Edition::CURRENT);
        let errors = parse.errors().len();
        (parse, errors)
    });
    let fresh = SourceFile::parse(text, Edition::CURRENT);
    assert_eq!(parse.syntax_node().to_string(), text);
    assert_eq!(error_count, fresh.errors().len());
    parsed.get()
}

/// The guard for #11613: however many passes and threads read a file, one run
/// parses it twice.
#[test]
fn a_text_is_parsed_twice_however_many_threads_ask() {
    let shared = SharedParses(Mutex::new(None));
    let _scope = shared.enter();
    let text = source("read_by_every_pass");
    let mut parsed = 0;
    for _pass in 0..8 {
        // One thread per pass, so no thread sees its own earlier parse.
        std::thread::scope(|threads| {
            let pass = threads.spawn(|| parses(&shared, &text));
            parsed += usize::from(matches!(pass.join(), Ok(true)));
        });
    }
    assert_eq!(parsed, 2);
}

#[test]
fn nothing_is_kept_outside_a_scope() {
    let shared = SharedParses(Mutex::new(None));
    let text = source("no_scope");
    for _ in 0..3 {
        assert!(parses(&shared, &text));
    }
    assert!(shared.lock().is_none());
}

#[test]
fn the_last_scope_drops_the_parses() {
    let shared = SharedParses(Mutex::new(None));
    let text = source("scoped");
    let outer = shared.enter();
    let inner = shared.enter();
    assert!(parses(&shared, &text));
    assert!(parses(&shared, &text));
    drop(inner);
    assert!(!parses(&shared, &text), "the outer scope still holds it");
    drop(outer);
    assert!(shared.lock().is_none());
    let _next_run = shared.enter();
    assert!(parses(&shared, &text), "a later run starts empty");
}

#[test]
fn a_text_with_the_hash_of_another_gets_its_own_parse() {
    let shared = SharedParses(Mutex::new(None));
    let _scope = shared.enter();
    let kept = source("kept");
    let asked = source("asked");
    assert!(parses(&shared, &kept));
    assert!(parses(&shared, &kept));
    // File the kept entry under the other text's hash, as a collision would.
    if let Some(open) = shared.lock().as_mut()
        && let Some(entry) = open.entries.remove(&text_hash(&kept))
    {
        open.entries.insert(text_hash(&asked), entry);
    }
    assert!(parses(&shared, &asked));
    assert!(parses(&shared, &asked));
}

/// A long-running session encounters arbitrarily many distinct edits. Once
/// the first-read history fills, useful trees must survive its rollover.
#[test]
fn a_long_session_bounds_first_reads_and_keeps_repeated_parses() {
    let shared = SharedParses(Mutex::new(None));
    let _scope = shared.enter();
    let kept = source("kept");
    assert!(parses(&shared, &kept));
    assert!(parses(&shared, &kept));
    let pending = source("pending");
    assert!(parses(&shared, &pending));
    let limit = MAX_SOURCE_BYTES / MIN_TEXT_BYTES;
    if let Some(open) = shared.lock().as_mut() {
        // Fill out a pass without building thousands of trees.
        let start = text_hash(&pending);
        open.parsed_once
            .extend((1..limit as u64).map(|n| start.wrapping_add(n)));
    }
    let edited = source("edit");
    assert!(parses(&shared, &edited));
    assert!(
        shared
            .lock()
            .as_ref()
            .is_some_and(|open| open.parsed_once.len() <= limit)
    );
    // The first read just before rollover still counts.
    assert!(parses(&shared, &pending));
    assert!(!parses(&shared, &pending));
    assert!(parses(&shared, &edited));
    assert!(!parses(&shared, &edited));
    assert!(!parses(&shared, &kept));
}

#[test]
fn a_full_store_keeps_what_it_has_and_takes_no_more() {
    let shared = SharedParses(Mutex::new(None));
    let _scope = shared.enter();
    let early = source("early");
    let late = source("late");
    parses(&shared, &early);
    parses(&shared, &early);
    if let Some(open) = shared.lock().as_mut() {
        open.source_bytes = MAX_SOURCE_BYTES;
    }
    for _ in 0..3 {
        assert!(parses(&shared, &late));
    }
    assert!(!parses(&shared, &early));
}

#[test]
fn parse_errors_are_counted_on_a_shared_parse() {
    let shared = SharedParses(Mutex::new(None));
    let _scope = shared.enter();
    let mut broken = source("broken");
    broken.push_str("fn unfinished( {\n");
    assert!(parses(&shared, &broken));
    assert!(parses(&shared, &broken));
    assert!(!parses(&shared, &broken));
}
