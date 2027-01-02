//! Nesting budget for Rust parses.
//!
//! `ra_ap_parser` is recursive descent, and both ripr's syntax walkers and
//! rowan's tree drop recurse once per tree level. Rust files are parsed on
//! rayon workers (2 MiB stacks) and parse trees are dropped on the
//! `ParseNodeDropper` thread `ra_ap_syntax` spawns with a default stack, so
//! a deeply nested file anywhere in the workspace aborted the whole process
//! with a stack overflow, even when the file was not in the diff. Measured
//! abort points on Linux x86_64: about 2,000 nested blocks or `if`s and
//! 4,000 nested parens, closures or prefix operators in release builds;
//! about 600 nested blocks in debug builds; 16,000-branch `else if` chains
//! and 64,000-term operator chains in release builds.
//!
//! Every `SourceFile::parse` in the analyzer goes through
//! [`parse_clean_source_file`] or checks [`rust_nesting_refusal`] first. A
//! refused source is handled exactly like a source with parse errors: each
//! caller already fails closed on that path (lexical fallback for file
//! facts, typed limitations or no evidence elsewhere).

use ra_ap_syntax::{AstNode, Edition, Parse, SourceFile, ast};

mod shared_parses;
pub(crate) use shared_parses::share_parses;

#[cfg(all(test, feature = "lang-python"))]
mod preview_diff_tests;

/// Maximum estimated bracket depth plus prefix-operator run. Real Rust
/// rarely nests past a few dozen levels; the budget sits well below the
/// measured debug-build abort depth (about 600 nested blocks on a 2 MiB
/// worker stack).
pub(crate) const RUST_NESTING_BUDGET: usize = 256;

/// Maximum `else if` links in one chain. Each link nests the next `if`
/// inside the previous one's `else` branch.
pub(crate) const RUST_ELSE_IF_CHAIN_BUDGET: usize = 2_048;

/// Maximum binary-operator characters in one run between `;`, `,`, `{` and
/// `}` at the same bracket depth. A left-associative chain nests one tree
/// level per operator.
pub(crate) const RUST_OPERATOR_RUN_BUDGET: usize = 4_096;

/// Parse `text` as a Rust source file when it is within the nesting budget
/// and parses without errors; `None` otherwise.
///
/// The nesting estimate reads every byte of `text`, and callers ask about the
/// same large file once per (probe, test, assertion): on this repository's
/// self-check the estimate alone was about 6% of worker samples, nearly all
/// repeats for files whose parse was already memoized (#15396). A parse-memo
/// entry therefore remembers that its text passed the budget, and a later
/// call for the same text skips the estimate. Only a text that passed the
/// estimate is ever marked, so a refused text is estimated (and refused) on
/// every call, exactly as before.
pub(crate) fn parse_clean_source_file(text: &str) -> Option<Parse<SourceFile>> {
    if !memoized_within_nesting_budget(text) && rust_nesting_refusal(text).is_some() {
        return None;
    }
    let (parse, error_count) = parse_source_file_checked(text);
    mark_within_nesting_budget(text);
    (error_count == 0).then_some(parse)
}

/// Whether `text` is within the nesting budget and still does not parse as a
/// Rust source file. A refused text is no syntax error (#13660).
pub(crate) fn rust_source_has_syntax_error(text: &str) -> bool {
    rust_nesting_refusal(text).is_none() && parse_clean_source_file(text).is_none()
}

/// Parse `text` as one whole Rust expression when it is within the nesting
/// budget and parses without errors; `None` otherwise.
///
/// `ast::Expr::parse(..).ok()` is not that check. The expression entry point
/// wraps anything left after the first expression in an `ERROR` root and
/// reports no syntax error for it, and `Parse::ok` then unwraps a failed
/// cast: `out.push(4); out.len()` (two statements on one line) panicked, and
/// a line nested past the budget overflowed the worker stack and aborted
/// the process (#20299). Both read as "not one expression" here.
pub(crate) fn parse_clean_expression(text: &str) -> Option<ast::Expr> {
    if rust_nesting_refusal(text).is_some() {
        return None;
    }
    let parse = ast::Expr::parse(text, Edition::CURRENT);
    if !parse.errors().is_empty() {
        return None;
    }
    ast::Expr::cast(parse.syntax_node())
}

/// Whether the per-thread parse memo holds `text` and an earlier
/// [`parse_clean_source_file`] call found it within the nesting budget.
fn memoized_within_nesting_budget(text: &str) -> bool {
    if text.len() > PARSE_CACHE_MAX_BYTES {
        return false;
    }
    PARSE_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .any(|entry| entry.within_nesting_budget && entry.source == text)
    })
}

/// Records that `text`, which just passed the nesting estimate and was
/// parsed (so it is the front memo entry when it fits the memo), is within
/// the budget.
fn mark_within_nesting_budget(text: &str) {
    if text.len() > PARSE_CACHE_MAX_BYTES {
        return;
    }
    PARSE_CACHE.with(|cache| {
        if let Some(entry) = cache
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.source == text)
        {
            entry.within_nesting_budget = true;
        }
    });
}

/// Calls to [`parse_source_file_checked`] on this thread, including cache hits.
#[cfg(test)]
pub(crate) fn nesting_parse_calls() -> usize {
    CHECKED_PARSE_CALLS.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    static CHECKED_PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`parse_clean_source_file`] memoized per thread for small texts.
///
/// The shadow checks re-read one test body once per (seam, naming test,
/// oracle) triple, and every read re-parsed the same text: the large-workspace
/// cold pilot spent most of its time there (#10167 regression). Rowan trees
/// are cheap to clone (an `Arc`), so the memo keeps the parse by full text. It is
/// capped at 512 entries of at most 16 KiB each: about 8 MiB of keys, plus
/// trees that are a small multiple of that, per worker thread, cleared when full.
pub(crate) fn parse_clean_source_file_memoized(text: &str) -> Option<Parse<SourceFile>> {
    const MAX_ENTRIES: usize = 512;
    if is_file_sized(text) {
        return parse_clean_source_file(text);
    }
    CLEAN_PARSE_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(hit) = memo.get(text) {
            return hit.clone();
        }
        #[cfg(test)]
        CLEAN_PARSE_MISSES.with(|n| n.set(n.get() + 1));
        let parsed = parse_clean_source_file(text);
        if memo.len() >= MAX_ENTRIES {
            memo.clear();
        }
        memo.insert(text.to_string(), parsed.clone());
        parsed
    })
}

#[cfg(test)]
thread_local! {
    static CLEAN_PARSE_MISSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    static CLEAN_PARSE_MEMO: std::cell::RefCell<
        std::collections::HashMap<
            String,
            Option<Parse<SourceFile>>,
            std::hash::BuildHasherDefault<WordHasher>,
        >,
    > = std::cell::RefCell::new(std::collections::HashMap::default());
}

/// Word-at-a-time multiplicative hasher for the per-thread parse memo.
///
/// The memo keys are whole test bodies and every lookup hashed the full text
/// with the default SipHash (#13577: the shadow checks asked once per oracle).
/// The memo is thread-local, bounded and holds only texts this process read, so
/// DoS resistance buys nothing; a collision only costs an equality comparison.
#[derive(Default)]
pub(crate) struct WordHasher(u64);

impl std::hash::Hasher for WordHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mix = |hash: u64, word: u64| (hash.rotate_left(5) ^ word).wrapping_mul(K);
        let (chunks, rest) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.0 = mix(self.0, u64::from_le_bytes(*chunk));
        }
        let mut tail = [0u8; 8];
        tail[..rest.len()].copy_from_slice(rest);
        self.0 = mix(self.0, u64::from_le_bytes(tail));
    }
}

/// Parse with the current edition, retrying as Rust 2021 when that fails.
/// ripr does not read each crate's edition, and 2024 reserves `gen`, so a
/// 2021 crate's `fn arbitrary(gen: &mut Gen)` is a syntax error under the
/// current edition alone and its whole file fell to lexical fallback. The
/// 2021 parse is used only when it is error-free. A file that uses the
/// legacy `try!(..)` macro and still fails both is retried once as Rust 2015
/// (#10054), again used only when error-free.
#[cfg(test)]
pub(crate) fn parse_source_file(text: &str) -> Parse<SourceFile> {
    parse_source_file_checked(text).0
}

/// [`parse_source_file`] plus the error count of the parse it returns.
/// `Parse::errors` re-runs the whole-tree validation pass and allocates on
/// every call (about 14% of a cold tokio `check`), so the count is computed
/// once per distinct parse and memoized with it: callers that only need to
/// know whether the file is clean (or how many errors it has) no longer
/// validate the same tree again on every memo hit.
pub(crate) fn parse_source_file_checked(text: &str) -> (Parse<SourceFile>, usize) {
    #[cfg(test)]
    CHECKED_PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    if text.len() > PARSE_CACHE_MAX_BYTES {
        return parse_source_file_uncached(text);
    }
    PARSE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(position) = cache.iter().position(|entry| entry.source == text) {
            // Move-to-front keeps the hot file resident.
            let entry = cache.remove(position);
            let result = (entry.parse.clone(), entry.error_count);
            cache.insert(0, entry);
            return result;
        }
        let (parse, error_count) = shared_parses::parse_shared(text, parse_source_file_uncached);
        cache.insert(
            0,
            ParseCacheEntry {
                source: text.to_string(),
                parse: parse.clone(),
                error_count,
                within_nesting_budget: false,
            },
        );
        let is_file = is_file_sized(text);
        if let Some((oldest, _)) = cache
            .iter()
            .enumerate()
            .filter(|(_, entry)| is_file_sized(&entry.source) == is_file)
            .nth(PARSE_CACHE_ENTRIES)
        {
            cache.remove(oldest);
        }
        (parse, error_count)
    })
}

/// Per-thread memo of recent parses, keyed by the full source text (equality,
/// never a hash), so a hit is exactly the parse a fresh call would return.
/// Classification asks the same file the same question once per
/// (probe, related test) pair; without the memo each ask re-parsed the whole
/// file (regex `64ad0b6`: 148 s, nearly all in this reparse). Parses are
/// immutable green trees, so sharing a clone is observationally identical.
///
/// Whole files and shorter texts each have this many entries. A pin check
/// reads the test's file beside more than four short texts of its own (the
/// test's body, the assertion, an operand), and in one shared memo those
/// pushed the file out, so every assertion parsed it again (#21429).
const PARSE_CACHE_ENTRIES: usize = 4;

/// The longest text that counts as short: a parse of one costs little, and
/// [`parse_clean_source_file_memoized`] keeps many of them.
const SHORT_TEXT_MAX_BYTES: usize = 16 * 1024;

fn is_file_sized(text: &str) -> bool {
    text.len() > SHORT_TEXT_MAX_BYTES
}

/// Larger inputs skip the memo, so a long-lived thread (the LSP analysis
/// thread) holds at most [`PARSE_CACHE_ENTRIES`] such trees plus this many
/// source bytes each, beside as many of short texts. 512 KiB was too small for
/// this repository's analyzer files (`owner_pin.rs` is about 684 KiB,
/// `related_tests.rs` about 653 KiB): every
/// `parse_clean_source_file` call on those files skipped the memo and
/// dominated self-check (#8629). 2 MiB matches the comment/string mask memo
/// bound.
const PARSE_CACHE_MAX_BYTES: usize = 2 * 1024 * 1024;

/// One memoized parse. `within_nesting_budget` is set only by
/// [`parse_clean_source_file`] after `source` passed the nesting estimate.
struct ParseCacheEntry {
    source: String,
    parse: Parse<SourceFile>,
    error_count: usize,
    within_nesting_budget: bool,
}

type ParseCacheEntries = Vec<ParseCacheEntry>;

thread_local! {
    static PARSE_CACHE: std::cell::RefCell<ParseCacheEntries> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// Test-only count of `Parse::errors` validation passes run by the
    /// uncached parse, so a test can assert the memo does not revalidate.
    static VALIDATION_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The parse for `text` and the error count of that parse.
fn parse_source_file_uncached(text: &str) -> (Parse<SourceFile>, usize) {
    #[cfg(all(test, feature = "lang-python"))]
    preview_diff_tests::record_parse(text);
    crate::analysis::work_counts::record_rust_file_parse();
    let validated = |parse: &Parse<SourceFile>| {
        crate::analysis::work_counts::record_rust_syntax_parse();
        crate::analysis::work_counts::record_rust_text_read(text.len());
        #[cfg(test)]
        VALIDATION_PASSES.with(|passes| passes.set(passes.get() + 1));
        parse.errors().len()
    };
    let parse = SourceFile::parse(text, Edition::CURRENT);
    let current_errors = validated(&parse);
    if current_errors == 0 {
        return (parse, 0);
    }
    let legacy = SourceFile::parse(text, Edition::Edition2021);
    if validated(&legacy) == 0 {
        return (legacy, 0);
    }
    // A Rust 2015 crate may still use the `try!(..)` macro, which 2018+
    // reserves as a keyword; both newer editions reject the whole file and
    // it would fall to the lexical fallback (#10054).
    // The retry is gated on that macro so other 2015-only spellings (`async`
    // or `dyn` as identifiers) and genuinely broken buffers keep failing
    // closed and do not pay a third full parse.
    if !(text.contains("try!") || text.contains("try !")) {
        return (parse, current_errors);
    }
    let oldest = SourceFile::parse(text, Edition::Edition2015);
    if validated(&oldest) == 0 {
        (oldest, 0)
    } else {
        (parse, current_errors)
    }
}

#[cfg(test)]
thread_local! {
    /// Nesting estimates [`rust_nesting_refusal`] ran on this thread, so a test
    /// can prove a memoized clean text is not estimated again.
    static NESTING_REFUSAL_ESTIMATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Typed `rust_nesting_budget` static-limit reason when `text` is over any
/// nesting budget, else `None`.
pub(crate) fn rust_nesting_refusal(text: &str) -> Option<String> {
    #[cfg(test)]
    NESTING_REFUSAL_ESTIMATES.with(|estimates| estimates.set(estimates.get() + 1));
    let estimate = estimate_rust_nesting(text);
    if estimate.depth > RUST_NESTING_BUDGET {
        return Some(format!(
            "static limit rust_nesting_budget: estimated nesting depth {} exceeds the {RUST_NESTING_BUDGET}-level parse budget; parse refused to avoid a stack overflow",
            estimate.depth
        ));
    }
    if estimate.else_if_chain > RUST_ELSE_IF_CHAIN_BUDGET {
        return Some(format!(
            "static limit rust_nesting_budget: `else if` chain of {} links exceeds the {RUST_ELSE_IF_CHAIN_BUDGET}-link parse budget; parse refused to avoid a stack overflow",
            estimate.else_if_chain
        ));
    }
    if estimate.operator_run > RUST_OPERATOR_RUN_BUDGET {
        return Some(format!(
            "static limit rust_nesting_budget: operator chain of {} operators exceeds the {RUST_OPERATOR_RUN_BUDGET}-operator parse budget; parse refused to avoid a stack overflow",
            estimate.operator_run
        ));
    }
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NestingEstimate {
    pub(crate) depth: usize,
    pub(crate) else_if_chain: usize,
    pub(crate) operator_run: usize,
}

/// One left-to-right byte scan; a lexical approximation, not a parse.
/// Comments, string, raw string and char literals are skipped so their
/// contents cannot inflate the estimate. Over-estimates only cost a lexical
/// fallback; the scan never recurses, so it is safe on any input.
///
/// `#"` and `##` lex differently by edition. Edition 2024 reserves them as a
/// two-byte error token and lexes what follows as code, so the quote that
/// follows `#` opens no string; earlier editions read `#` then a string.
/// The analyzer parses the current edition first and retries older ones, so
/// each reading can nest what the other hides inside a string. Parentheses
/// after a stray `#"` aborted the process this way (#13494). When the first
/// reading meets such a prefix, the second reading runs too and the larger
/// estimate wins.
pub(crate) fn estimate_rust_nesting(text: &str) -> NestingEstimate {
    let (estimate, saw_guarded_prefix) = estimate_rust_nesting_reading(text, false);
    if !saw_guarded_prefix {
        return estimate;
    }
    let (reserved, _) = estimate_rust_nesting_reading(text, true);
    NestingEstimate {
        depth: estimate.depth.max(reserved.depth),
        else_if_chain: estimate.else_if_chain.max(reserved.else_if_chain),
        operator_run: estimate.operator_run.max(reserved.operator_run),
    }
}

/// One scan under a single lexing of `#"` and `##`: when `reserved_prefix` is
/// true they are the two-byte edition 2024 error token and what follows is
/// code. The flag returned says whether the text carries such a prefix in
/// code position, which is when the other reading can differ.
fn estimate_rust_nesting_reading(text: &str, reserved_prefix: bool) -> (NestingEstimate, bool) {
    let bytes = text.as_bytes();
    let mut saw_guarded_prefix = false;
    let mut estimate = NestingEstimate::default();
    let mut depth = 0usize;
    let mut unary_run = 0usize;
    // Right-associative nesting (`a = b = c`, `for x in for y in ..`): one
    // parser level per link, reset at statement and bracket boundaries.
    let mut right_run = 0usize;
    // Per-depth counters, indexed by bracket depth.
    let mut else_if: Vec<usize> = vec![0];
    let mut operators: Vec<usize> = vec![0];
    // Sum of `operators` over the open-bracket stack: the length of the
    // operator chain the current token extends. A run before `(` continues
    // into it, and a `(..)` or `[..]` run continues after it closes, so
    // `((x + 1 ..) + 1 ..)` nested deep counts as one chain.
    let mut open_operators = 0usize;
    // True when the previous significant token ends an operand, so a
    // following `-`, `*`, `&` or `!` is binary, not prefix.
    let mut after_operand = false;
    // Preserve the last significant token across whitespace and comments.
    // Looking backward through bytes misses a closer hidden by comment trivia.
    let mut previous_closed_group = false;
    let mut previous_word_was_else = false;
    let mut index = frontmatter_end(text);

    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        let next = bytes.get(index + 1).copied();
        if byte == b'/' && next == Some(b'/') {
            index = skip_line(bytes, index);
            continue;
        }
        if byte == b'/' && next == Some(b'*') {
            index = skip_block_comment(bytes, index);
            continue;
        }
        let follows_closed_group = previous_closed_group;
        previous_closed_group = matches!(byte, b')' | b']');
        if byte == b'#' && matches!(next, Some(b'"' | b'#')) {
            saw_guarded_prefix = true;
            if reserved_prefix {
                index += 2;
                after_operand = false;
                unary_run = 0;
                previous_word_was_else = false;
                continue;
            }
        }
        if byte == b'"' {
            index = skip_string(bytes, index + 1);
            after_operand = true;
            unary_run = 0;
            previous_word_was_else = false;
            continue;
        }
        if byte == b'\'' {
            let start = index;
            index = skip_char_or_lifetime(text, index);
            // A char literal is an operand. A lifetime or label (`break 'a`,
            // `&'a T`) is neither an operand nor a run breaker, so it must
            // not reset a prefix-keyword run (`break 'a break 'a ..`).
            let char_literal =
                index.saturating_sub(start) >= 3 && bytes.get(index - 1) == Some(&b'\'');
            if char_literal {
                after_operand = true;
                unary_run = 0;
            } else {
                // `skip_char_or_lifetime` stops after the quote; consume the
                // name so it is not scanned as an operand word.
                while bytes
                    .get(index)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80)
                {
                    index += 1;
                }
            }
            previous_word_was_else = false;
            continue;
        }
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80 {
            let start = index;
            while bytes
                .get(index)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80)
            {
                index += 1;
            }
            let word = text.get(start..index).unwrap_or("");
            if matches!(word, "r" | "br" | "cr")
                && let Some(end) = skip_raw_string(bytes, index)
            {
                index = end;
                after_operand = true;
                unary_run = 0;
                previous_word_was_else = false;
                continue;
            }
            if word == "if"
                && let Some(chain) = else_if.get_mut(depth)
            {
                // A bare `if` starts a new chain at this depth.
                *chain = if previous_word_was_else {
                    chain.saturating_add(1)
                } else {
                    0
                };
                estimate.else_if_chain = estimate.else_if_chain.max(*chain);
            }
            previous_word_was_else = word == "else";
            if word == "as" {
                bump_operator_run(&mut operators, depth, &mut open_operators, &mut estimate);
            }
            if word == "in" {
                right_run = right_run.saturating_add(1);
                estimate.depth = estimate
                    .depth
                    .max(depth.saturating_add(unary_run).saturating_add(right_run));
            }
            if is_recursive_prefix_keyword(word) {
                // `return return ..`, `if if ..` and the like recurse once per
                // keyword in the parser exactly like a prefix operator run, but
                // never reach the bracket arms below (#11407).
                unary_run = unary_run.saturating_add(1);
                estimate.depth = estimate.depth.max(depth.saturating_add(unary_run));
            }
            after_operand = !is_expression_keyword(word);
            if after_operand {
                unary_run = 0;
            }
            continue;
        }
        previous_word_was_else = false;
        match byte {
            b'(' | b'[' | b'{' => {
                if after_operand && byte != b'{' && follows_closed_group {
                    // Postfix call or index on a closed group: `f()()..`,
                    // `x[0][0]..` nest left. A flat run of siblings such as
                    // the token tree of `m!(foo() foo() ..)` does not.
                    bump_operator_run(&mut operators, depth, &mut open_operators, &mut estimate);
                }
                depth = depth.saturating_add(1);
                right_run = 0;
                else_if.push(0);
                operators.push(0);
                after_operand = false;
                estimate.depth = estimate.depth.max(depth.saturating_add(unary_run));
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                right_run = 0;
                else_if.truncate(depth + 1);
                let closed: usize = operators.drain(depth + 1..).sum();
                if let Some(run) = operators.get_mut(depth) {
                    if byte == b'}' {
                        // A block ends the enclosing chain.
                        open_operators = open_operators.saturating_sub(closed + *run);
                        *run = 0;
                    } else {
                        *run = run.saturating_add(closed);
                    }
                }
                after_operand = true;
                unary_run = 0;
            }
            b';' | b',' => {
                if let Some(chain) = else_if.get_mut(depth) {
                    *chain = 0;
                }
                if let Some(run) = operators.get_mut(depth) {
                    open_operators = open_operators.saturating_sub(*run);
                    *run = 0;
                }
                after_operand = false;
                unary_run = 0;
                right_run = 0;
            }
            b'!' | b'-' | b'*' | b'&' if !after_operand => {
                unary_run = unary_run.saturating_add(1);
                estimate.depth = estimate.depth.max(depth.saturating_add(unary_run));
            }
            // Postfix `.` and `?` count too: a long method or field chain is
            // a left-nested tree just like a binary-operator run.
            b':' if bytes.get(index + 1) == Some(&b':')
                || index.checked_sub(1).and_then(|i| bytes.get(i)) == Some(&b':') =>
            {
                // Each `::` path segment nests the path expression once.
                bump_operator_run(&mut operators, depth, &mut open_operators, &mut estimate);
                after_operand = false;
            }
            b'.' | b'?' | b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'|' | b'&' | b'<' | b'>'
            | b'=' | b'@' => {
                if let Some(run) = operators.get_mut(depth) {
                    *run = run.saturating_add(1);
                    open_operators = open_operators.saturating_add(1);
                    estimate.operator_run = estimate.operator_run.max(open_operators);
                }
                if byte == b'=' && is_plain_assignment(bytes, index) {
                    right_run = right_run.saturating_add(1);
                    estimate.depth = estimate
                        .depth
                        .max(depth.saturating_add(unary_run).saturating_add(right_run));
                }
                after_operand = byte == b'?';
            }
            _ => {
                after_operand = false;
            }
        }
        index += 1;
    }
    (estimate, saw_guarded_prefix)
}

/// Words after which a `-`, `*`, `&` or `!` is a prefix operator.
fn is_expression_keyword(word: &str) -> bool {
    is_recursive_prefix_keyword(word) || matches!(word, "in" | "else" | "let" | "mut" | "move")
}

/// Count one more link of a left-nested chain (`::`, `as`, postfix call or
/// index) in the operator run at `depth`, exactly like a binary operator.
fn bump_operator_run(
    operators: &mut [usize],
    depth: usize,
    open_operators: &mut usize,
    estimate: &mut NestingEstimate,
) {
    if let Some(run) = operators.get_mut(depth) {
        *run = run.saturating_add(1);
        *open_operators = open_operators.saturating_add(1);
        estimate.operator_run = estimate.operator_run.max(*open_operators);
    }
}

/// A bare `=` (assignment or `let` initializer), not part of `==`, `<=`, `=>`,
/// `+=` and the like. Assignment is right-associative, so a chain nests once
/// per link.
fn is_plain_assignment(bytes: &[u8], index: usize) -> bool {
    let before = index.checked_sub(1).and_then(|i| bytes.get(i)).copied();
    let after = bytes.get(index + 1).copied();
    let joins = |b: Option<u8>| {
        b.is_some_and(|b| {
            matches!(
                b,
                b'=' | b'<' | b'>' | b'!' | b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'&' | b'|'
            )
        })
    };
    !joins(before) && !matches!(after, Some(b'=' | b'>'))
}

/// Keywords whose operand is parsed by recursing into the expression parser,
/// so a run of them nests one parser level per keyword like a prefix operator.
fn is_recursive_prefix_keyword(word: &str) -> bool {
    matches!(
        word,
        "return" | "break" | "yield" | "become" | "if" | "match" | "while" | "box"
    )
}

/// Borrow the existing Rust literal/comment boundaries without allocating a
/// masked source. A lifetime is code; malformed literals consume the suffix.
pub(crate) fn non_code_token_end(text: &str, index: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let tail = text.get(index..)?;
    let end = if tail.starts_with("//") {
        skip_line(bytes, index)
    } else if tail.starts_with("/*") {
        skip_block_comment(bytes, index)
    } else if tail.starts_with('"') {
        skip_string(bytes, index + 1)
    } else if tail.starts_with('\'') {
        let end = skip_char_or_lifetime(text, index);
        if end == index + 1 {
            return None;
        }
        end
    } else {
        let prefix = ["br", "cr", "r"]
            .into_iter()
            .find(|prefix| tail.starts_with(*prefix))?;
        if index > 0
            && bytes
                .get(index - 1)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte >= 0x80)
        {
            return None;
        }
        skip_raw_string(bytes, index + prefix.len())?
    };
    Some(end.min(text.len()))
}

/// 1-based lines of `text` that hold only block-comment content (`/* .. */`,
/// `/*! .. */`, `/** .. */`, including interior lines). A line that also
/// carries code before the opening or after the closing delimiter is not
/// listed. Line comments are not listed; callers already skip them by prefix.
pub(crate) fn block_comment_only_lines(text: &str) -> std::collections::BTreeSet<usize> {
    let mut lines = std::collections::BTreeSet::new();
    if !text.contains("/*") {
        return lines;
    }
    let mut line_starts = vec![0usize];
    line_starts.extend(text.match_indices('\n').map(|(offset, _)| offset + 1));
    let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
    let line_start = |line: usize| line_starts[line - 1];
    let mut index = 0;
    while index < text.len() {
        match non_code_token_end(text, index) {
            Some(end) if end > index => {
                if text[index..].starts_with("/*") {
                    let first = line_of(index);
                    let last = line_of(end.saturating_sub(1).max(index));
                    let before_blank = text[line_start(first)..index].trim().is_empty();
                    let line_end = text[end..]
                        .find('\n')
                        .map_or(text.len(), |offset| end + offset);
                    let after_blank = text[end..line_end].trim().is_empty();
                    for line in first..=last {
                        let opens_with_code = line == first && !before_blank;
                        let closes_with_code = line == last && !after_blank;
                        if !opens_with_code && !closes_with_code {
                            lines.insert(line);
                        }
                    }
                }
                index = end;
            }
            _ => {
                index += text[index..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    lines
}

/// 1-based lines of `text` that lie strictly inside a multi-line string
/// literal, plus a closing line that holds only the literal's end delimiter
/// (and an optional `;` or `,`). The line where the literal opens is not
/// listed so a changed literal still seeds one probe on its declaration.
pub(crate) fn string_literal_continuation_lines(text: &str) -> std::collections::BTreeSet<usize> {
    use crate::analysis::extract::string_literal_spans;

    let mut lines = std::collections::BTreeSet::new();
    if !text.contains('"') {
        return lines;
    }
    let mut line_starts = vec![0usize];
    line_starts.extend(text.match_indices('\n').map(|(offset, _)| offset + 1));
    let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
    let line_end = |line: usize| line_starts.get(line).copied().unwrap_or(text.len());
    for (open, close, raw) in string_literal_spans(text) {
        let first = line_of(open);
        let last = line_of(close);
        if first >= last {
            continue;
        }
        let literal_end = if raw {
            let mut end = close + 1;
            while text.as_bytes().get(end) == Some(&b'#') {
                end += 1;
            }
            end
        } else {
            close + 1
        };
        for line in (first + 1)..=last {
            if line < last {
                lines.insert(line);
                continue;
            }
            let tail = text[literal_end..line_end(last)].trim();
            if tail.is_empty() || tail == ";" || tail == "," {
                lines.insert(line);
            }
        }
    }
    lines
}

/// Byte offset just past a terminated leading frontmatter block (`---`
/// fences around TOML, optionally after a shebang line), or 0 when the file
/// has none. The parser lexes the whole block as one token, so its contents
/// and fence length cannot nest anything; counting a 230-dash fence as an
/// operator chain refused cargo's own `fence-too-many-dashes.rs` fixture and
/// made the whole workspace analysis partial (#9794). An unterminated fence
/// is not skipped and keeps its old estimate.
fn frontmatter_end(text: &str) -> usize {
    // The parser's whitespace set (Pattern_White_Space), narrower than
    // `char::is_whitespace`: a skip must never exceed what it lexes.
    fn pattern_ws(c: char) -> bool {
        matches!(
            c,
            ' ' | '\t'
                | '\n'
                | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{85}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
        )
    }
    let mut offset = 0;
    // A `#!` line is a shebang only when the parser would not read it as
    // the start of an inner attribute (`#! [..]`, `#!\n[..]`).
    if let Some(after) = text.strip_prefix("#!")
        && !after.trim_start_matches(pattern_ws).starts_with('[')
    {
        offset = text.find('\n').map_or(text.len(), |n| n + 1);
    }
    let rest = &text[offset..];
    let body_start = rest.len() - rest.trim_start_matches(pattern_ws).len();
    // The opening fence starts its line (column 0), the only shape the
    // parser lexes as frontmatter.
    let line_start = rest[..body_start].rfind('\n').map_or(0, |n| n + 1);
    if line_start != body_start {
        return 0;
    }
    let mut lines = rest[line_start..].split_inclusive('\n');
    let Some(opening) = lines.next() else {
        return 0;
    };
    let fence = opening.bytes().take_while(|b| *b == b'-').count();
    if fence < 3 {
        return 0;
    }
    let mut end = offset + line_start + opening.len();
    for line in lines {
        end += line.len();
        let dashes = line.bytes().take_while(|b| *b == b'-').count();
        if dashes < fence {
            continue;
        }
        // The first line that starts with the fence closes the block, and
        // only if it is the fence and nothing else; the parser rejects the
        // block otherwise (extra dashes, trailing text) or when a second
        // fence follows.
        let tail = line[dashes..].trim_end_matches([' ', '\t', '\r', '\n']);
        let second = text[end..]
            .trim_start_matches(pattern_ws)
            .starts_with("---");
        return if dashes == fence && tail.is_empty() && !second {
            end
        } else {
            0
        };
    }
    0
}

fn skip_line(bytes: &[u8], mut index: usize) -> usize {
    while bytes.get(index).is_some_and(|b| *b != b'\n') {
        index += 1;
    }
    index
}

/// Rust block comments nest.
fn skip_block_comment(bytes: &[u8], mut index: usize) -> usize {
    let mut open = 0usize;
    while let Some(&byte) = bytes.get(index) {
        let next = bytes.get(index + 1).copied();
        if byte == b'/' && next == Some(b'*') {
            open += 1;
            index += 2;
        } else if byte == b'*' && next == Some(b'/') {
            open = open.saturating_sub(1);
            index += 2;
            if open == 0 {
                return index;
            }
        } else {
            index += 1;
        }
    }
    index
}

/// `index` is just past the opening quote; returns the index past the
/// closing quote.
fn skip_string(bytes: &[u8], mut index: usize) -> usize {
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'\\' => index += 2,
            b'"' => return index + 1,
            _ => index += 1,
        }
    }
    index
}

/// `index` is just past an `r`, `br` or `cr` prefix. Returns the index past
/// the raw string when one starts here.
fn skip_raw_string(bytes: &[u8], mut index: usize) -> Option<usize> {
    let mut hashes = 0usize;
    while bytes.get(index) == Some(&b'#') {
        hashes += 1;
        index += 1;
    }
    if bytes.get(index) != Some(&b'"') {
        return None;
    }
    index += 1;
    while let Some(&byte) = bytes.get(index) {
        index += 1;
        if byte == b'"' {
            let closing = bytes.get(index..index + hashes);
            if closing.is_some_and(|run| run.iter().all(|b| *b == b'#')) {
                return Some(index + hashes);
            }
        }
    }
    Some(index)
}

/// A char literal (`'x'`, `'\n'`, `'é'`) or a lifetime/label (`'a`).
///
/// Mirrors `rustc_lexer`: a `'` that cannot start a lifetime opens a char
/// literal that runs to the closing `'`, and an unterminated one ends at the
/// end of the line (or a `/`). The suffix of a malformed literal such as
/// `'git version ...', got: {x}"` therefore stays inside the token; treating
/// the lone `'` as a lifetime let the scan open a string at a quote the
/// parser never lexes as one, inverting string parity for the rest of the
/// file and hiding thousands of nested parens from the budget.
fn skip_char_or_lifetime(text: &str, index: usize) -> usize {
    let bytes = text.as_bytes();
    let mut rest = text.get(index + 1..).unwrap_or("").chars();
    let first = rest.next();
    let can_be_lifetime = first.is_some_and(|c| {
        c != '\'' && (c == '_' || c.is_ascii_digit() || unicode_ident::is_xid_start(c))
    });
    if !can_be_lifetime {
        return skip_single_quoted(text, index + 1);
    }
    // A lifetime, or a multi-character char literal such as `'ab'`.
    let ident_len = first.map_or(0, char::len_utf8)
        + rest
            .take_while(|c| unicode_ident::is_xid_continue(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    if bytes.get(index + 1 + ident_len) == Some(&b'\'') {
        return index + 2 + ident_len;
    }
    index + 1
}

/// `index` is just past the opening `'` of a char literal. Returns the index
/// past its closing `'`, or where the lexer gives up on an unterminated one.
fn skip_single_quoted(text: &str, mut index: usize) -> usize {
    let bytes = text.as_bytes();
    // `rustc_lexer` consumes any single symbol followed by `'` as a terminated
    // char (`'/'`, `'''`) before the `/` and newline rules below apply.
    if bytes.get(index) != Some(&b'\\') {
        let width = text
            .get(index..)
            .and_then(|tail| tail.chars().next())
            .map_or(0, char::len_utf8);
        if width > 0 && bytes.get(index + width) == Some(&b'\'') {
            return index + width + 1;
        }
    }
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'\'' => return index + 1,
            b'/' => break,
            b'\n' if bytes.get(index + 1) != Some(&b'\'') => break,
            b'\\' => {
                let escaped = text
                    .get(index + 1..)
                    .and_then(|tail| tail.chars().next())
                    .map_or(0, char::len_utf8);
                index += 1 + escaped;
            }
            _ => index += 1,
        }
    }
    index
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod memoized_parse_tests;

#[cfg(test)]
mod nesting_budget_memo_tests;
