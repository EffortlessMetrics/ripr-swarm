//! Shared test-body shadow detection for seam-callee identity.
//!
//! Both consumers — `analysis::classify::related_tests` (the
//! `SeamCalleeCall` test relation) and the guarded Result match scanner
//! (`analysis::extract::oracles::scan`) — must agree on when a same-named
//! local definition or binding in a test body impersonates a callee, so
//! the helpers live here as one authority (#3714, #3709). Callers pass a
//! comment-and-string-masked body (`mask_comments_and_strings`): masking
//! preserves byte layout, so body-relative line math stays exact against
//! the original text, and shadow-shaped text inside comments, strings, or
//! char literals never defeats a real call (#3728 rounds 3-5).
//!
//! #3727 Slice A adds a parser-backed decision path with the SAME rules at
//! line granularity: on files whose `FileFacts.used_lexical_fallback` is
//! false, [`ShadowAuthority::ParserBodyFacts`] derives the decision from
//! the parser-produced `nested_fn_names` / `let_bindings` fact fields; on
//! fallback files (or files absent from the index)
//! [`ShadowAuthority::LexicalMaskedBody`] runs the byte-level scanners
//! byte-identically. THE FLAG — not set emptiness — is the discriminator:
//! a parser-backed file can legitimately contain zero bindings, and empty
//! fact sets on parser-backed files are real "no shadow" results.

use crate::analysis::facts::{LetBindingFact, TestFact};

/// Which authority decides a test-body shadow for one scan input (#3727
/// Slice A). One authority per path, shared by both consumers, so the two
/// surfaces cannot disagree.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ShadowAuthority<'a> {
    /// Run the byte-level lexical scanners over the comment-and-string
    /// masked body. Used when the scanned function's file has
    /// `used_lexical_fallback == true` or is absent from the index — the
    /// pre-#3727 behavior, byte-identical.
    LexicalMaskedBody,
    /// Derive the decision from parser-produced body facts
    /// (`FunctionFact`/`TestFact` `nested_fn_names` and `let_bindings`).
    /// Used only when the file's `used_lexical_fallback` is false. The
    /// masked body is ignored on this path: the facts were produced from
    /// real syntax, so comments and string contents never became facts.
    ParserBodyFacts {
        nested_fn_names: &'a [String],
        let_bindings: &'a [LetBindingFact],
    },
}

impl ShadowAuthority<'_> {
    /// Combined defeat at a use site, under this input's authority: a
    /// hoisted `fn <callee>` defeats every line; a `let` binding defeats at
    /// or after its own line. `body_line` is the body-relative line of the
    /// use (call site or match scrutinee). `masked_body` must be the
    /// comment-and-string-masked body for
    /// [`ShadowAuthority::LexicalMaskedBody`]; it is unused by
    /// [`ShadowAuthority::ParserBodyFacts`].
    pub(crate) fn body_shadows_callee_at_line(
        self,
        masked_body: &str,
        callee: &str,
        body_line: usize,
    ) -> bool {
        if self.line_is_past_local_bindings(masked_body, callee, body_line) {
            return false;
        }
        match self {
            Self::LexicalMaskedBody => body_shadows_callee_at_line(masked_body, callee, body_line),
            Self::ParserBodyFacts {
                nested_fn_names,
                let_bindings,
            } => fact_body_shadows_callee_at_line(nested_fn_names, let_bindings, callee, body_line),
        }
    }

    /// [`Self::body_shadows_callee_at_line`] for a caller that knows only the
    /// call's line but holds the scanned body. On the line where the binding
    /// `let` ends, the body tells an initializer (`let owner = owner(1);`,
    /// which calls the outer function, #20199) from a call after the `;`
    /// (`{ let owner = |..| 7; owner(1) }`, #20192). `body` is unmasked.
    pub(crate) fn body_shadows_callee_on_line_of(
        self,
        body: &str,
        callee: &str,
        body_line: usize,
    ) -> bool {
        if self.line_is_past_local_bindings(
            &super::mask_comments_and_strings(body),
            callee,
            body_line,
        ) {
            return false;
        }
        match self {
            Self::LexicalMaskedBody => {
                let masked = super::mask_comments_and_strings(body);
                body_shadows_callee_at_line(&masked, callee, body_line)
            }
            Self::ParserBodyFacts {
                nested_fn_names,
                let_bindings,
            } => {
                fact_body_shadows_callee_at_line(nested_fn_names, let_bindings, callee, body_line)
                    && (fact_body_defines_callee_fn(nested_fn_names, callee)
                        || !own_let_line_calls_precede_shadow(
                            let_bindings,
                            body,
                            callee,
                            body_line,
                        ))
            }
        }
    }

    /// [`Self::body_shadows_callee_at_line`] for a caller that knows only the
    /// call's line and must not credit a shadowed call: a `let` that ends on
    /// the call's own line counts too, because the call may follow it
    /// (`let f = |a| a; f(1)`). A call in that `let`'s initializer loses
    /// credit with it.
    pub(crate) fn body_may_shadow_callee_on_line(
        self,
        masked_body: &str,
        callee: &str,
        body_line: usize,
    ) -> bool {
        if self.line_is_past_local_bindings(masked_body, callee, body_line) {
            return false;
        }
        self.body_shadows_callee_at_line(masked_body, callee, body_line)
            || match self {
                Self::LexicalMaskedBody => test_body_let_shadow_line(masked_body, callee)
                    .is_some_and(|shadow_after| {
                        let_end_line(masked_body, shadow_after) <= body_line
                    }),
                Self::ParserBodyFacts { let_bindings, .. } => let_bindings.iter().any(|binding| {
                    binding.name == callee
                        && binding.line <= body_line
                        && binding.scope_end.is_none_or(|end| body_line <= end.line)
                }),
            }
    }

    /// Whether every call of `callee` on `body_line` is path-qualified
    /// (`demo::callee(..)`, `crate::callee(..)`), which no local binding can
    /// shadow (#3727). A nested `fn <callee>` keeps its whole-body defeat: the
    /// path may lead to it through a module or `impl` of the body. A line
    /// that also calls the name bare stays judged as a whole.
    fn line_is_past_local_bindings(
        self,
        masked_body: &str,
        callee: &str,
        body_line: usize,
    ) -> bool {
        let defines_fn = match self {
            Self::LexicalMaskedBody => test_body_defines_callee_fn(masked_body, callee),
            Self::ParserBodyFacts {
                nested_fn_names, ..
            } => fact_body_defines_callee_fn(nested_fn_names, callee),
        };
        if defines_fn {
            return false;
        }
        let Some(line) = masked_body.split('\n').nth(body_line) else {
            return false;
        };
        let mut calls = call_spellings(line, callee).peekable();
        calls.peek().is_some() && calls.all(|(_, spelling)| spelling == CallSpelling::Path)
    }

    /// Combined defeat for one call site with a known byte offset in the
    /// stored body text.
    pub(crate) fn body_shadows_call_at(
        self,
        masked_body: &str,
        callee: &str,
        call_offset: usize,
        call_body_line: usize,
    ) -> bool {
        match self {
            Self::LexicalMaskedBody => {
                test_body_defines_callee_fn(masked_body, callee)
                    || test_body_scoped_shadow_at_line(masked_body, callee)
                    || test_body_let_shadow_line(masked_body, callee)
                        .is_some_and(|shadow_after| call_offset >= shadow_after)
            }
            Self::ParserBodyFacts {
                nested_fn_names,
                let_bindings,
            } => fact_body_shadows_call_site(
                nested_fn_names,
                let_bindings,
                callee,
                call_offset,
                call_body_line,
            ),
        }
    }
}

/// Parser-fact twin of [`test_body_defines_callee_fn`] (#3727 Slice A): a
/// nested `fn <callee>` item is hoisted and defeats the whole body. The
/// producer records exact `ast::Fn` names, so whole-name equality carries
/// the lexical scanner's whole-word rule.
pub(crate) fn fact_body_defines_callee_fn(nested_fn_names: &[String], callee: &str) -> bool {
    !callee.is_empty() && nested_fn_names.iter().any(|name| name == callee)
}

/// Parser-fact twin of [`test_body_let_shadow_line`] (#3727 Slice A): the
/// earliest byte offset in the body immediately after a `let` statement's
/// `;` that binds `callee`. Legacy facts with `shadow_after_offset == 0`
/// are not returned here.
pub(crate) fn fact_body_let_shadow_line(
    let_bindings: &[LetBindingFact],
    callee: &str,
) -> Option<usize> {
    if callee.is_empty() {
        return None;
    }
    let_bindings
        .iter()
        .filter(|binding| binding.name == callee && binding.shadow_after_offset > 0)
        .map(|binding| binding.shadow_after_offset as usize)
        .min()
}

/// Whether a `let` binding of `callee` shadows a call at `call_offset` in
/// the same stored body text. Falls back to line-only legacy facts when no
/// offset is recorded.
pub(crate) fn fact_body_shadows_call_site(
    nested_fn_names: &[String],
    let_bindings: &[LetBindingFact],
    callee: &str,
    call_offset: usize,
    call_body_line: usize,
) -> bool {
    if fact_body_defines_callee_fn(nested_fn_names, callee) {
        return true;
    }
    let mut matching = Vec::new();
    for binding in let_bindings.iter().filter(|binding| binding.name == callee) {
        match binding.scope_end {
            Some(end) => {
                let after = binding.shadow_after_offset as usize;
                if (after..end.offset as usize).contains(&call_offset) {
                    return true;
                }
            }
            None => matching.push(binding),
        }
    }
    let offset_shadows = matching
        .iter()
        .filter_map(|binding| {
            (binding.shadow_after_offset > 0).then_some(binding.shadow_after_offset as usize)
        })
        .min();
    if let Some(after) = offset_shadows {
        return call_offset >= after;
    }
    matching
        .iter()
        .map(|binding| binding.line)
        .min()
        .is_some_and(|line| call_body_line >= line)
}

/// Parser-fact twin of [`body_shadows_callee_at_line`] (#3727 Slice A). A
/// scoped pattern binding covers its scope's lines, first line included: the
/// call may share it (`for f in fs { f(1) }`).
pub(crate) fn fact_body_shadows_callee_at_line(
    nested_fn_names: &[String],
    let_bindings: &[LetBindingFact],
    callee: &str,
    body_line: usize,
) -> bool {
    if fact_body_defines_callee_fn(nested_fn_names, callee) {
        return true;
    }
    let mut bindings = Vec::new();
    for binding in let_bindings.iter().filter(|binding| binding.name == callee) {
        match binding.scope_end {
            Some(end) => {
                if (binding.line..=end.line).contains(&body_line) {
                    return true;
                }
            }
            None => bindings.push(binding),
        }
    }
    let Some(line) = bindings.iter().map(|binding| binding.line).min() else {
        return false;
    };
    // Without the call's offset, a call on the binding's own line may be
    // the initializer (`let owner = owner(1);`) or come after the `;`
    // (`{ let owner = |..| 7; owner(1) }`). Which one is unknown here, so the
    // binding's own line fails closed and the call reads as shadowed
    // (#20192). A caller that holds the body asks
    // [`ShadowAuthority::body_shadows_callee_on_line_of`], which can tell.
    body_line >= line
}

/// Whether `body_line` is the first line a `let` of `callee` ends on and
/// every call of the name there starts before that `let` takes effect. A
/// call after the `;`, a line with no readable call and a condition
/// (`if let owner = f { owner(1) }`, whose binding holds before any `;`) are
/// all `false`, so the caller keeps the line shadowed.
fn own_let_line_calls_precede_shadow(
    let_bindings: &[LetBindingFact],
    body: &str,
    callee: &str,
    body_line: usize,
) -> bool {
    // A pattern scope that ended on an earlier line says nothing about this
    // one (#3727).
    let here: Vec<LetBindingFact> = let_bindings
        .iter()
        .filter(|binding| {
            binding.name == callee && binding.scope_end.is_none_or(|end| body_line <= end.line)
        })
        .cloned()
        .collect();
    if here
        .iter()
        .any(|binding| binding.line < body_line || binding.shadow_after_offset == 0)
    {
        return false;
    }
    let Some(shadow_after) = fact_body_let_shadow_line(&here, callee) else {
        return false;
    };
    let masked = super::mask_comments_and_strings(body);
    let Some((line_start, line)) = masked
        .split_inclusive('\n')
        .scan(0usize, |start, line| {
            let at = *start;
            *start += line.len();
            Some((at, line))
        })
        .nth(body_line)
    else {
        return false;
    };
    let word_starts = |word: &'static str| {
        line.match_indices(word).filter(move |(at, _)| {
            !line[..*at].ends_with(is_name_char)
                && !line[at + word.len()..].starts_with(is_name_char)
        })
    };
    if word_starts("let").any(|(at, _)| {
        let before = line[..at].trim_end();
        ["if", "while", "&&"]
            .iter()
            .any(|condition| before.ends_with(condition))
    }) {
        return false;
    }
    let mut calls = line
        .match_indices(callee)
        .filter(|(at, _)| {
            !line[..*at].ends_with(is_name_char)
                && masked
                    .get(line_start + at + callee.len()..)
                    .map(str::trim_start)
                    .is_some_and(|rest| rest.starts_with('(') || rest.starts_with("::"))
        })
        .map(|(at, _)| line_start + at)
        .peekable();
    calls.peek().is_some() && calls.all(|at| at < shadow_after)
}

fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallSpelling {
    Bare,
    Method,
    Path,
}

/// Every `name(..)` or `name::<..>` in comment-and-string-masked `code`, with
/// how it is spelled. A `fn name(` header is no call.
fn call_spellings<'a>(
    code: &'a str,
    name: &'a str,
) -> impl Iterator<Item = (usize, CallSpelling)> + 'a {
    code.match_indices(name).filter_map(move |(at, _)| {
        let before = &code[..at];
        let after = code[at + name.len()..].trim_start();
        let turbofish = after
            .strip_prefix("::")
            .is_some_and(|rest| rest.trim_start().starts_with('<'));
        if name.is_empty()
            || before.ends_with(is_name_char)
            || !(after.starts_with('(') || turbofish)
        {
            return None;
        }
        let before = before.trim_end();
        if before
            .strip_suffix("fn")
            .is_some_and(|head| !head.ends_with(is_name_char))
        {
            return None;
        }
        let spelling = if before.ends_with("::") {
            CallSpelling::Path
        } else if before.ends_with('.') && !before.ends_with("..") {
            CallSpelling::Method
        } else {
            CallSpelling::Bare
        };
        Some((at, spelling))
    })
}

/// Whether the test's own bindings hide `name` for the test as a whole, for a
/// reader that asks about no one call. A `let` or a rename does. A pattern
/// scope (closure, `for`, match arm, `if let`) does only when no bare call of
/// the name sits outside every such scope: a call after the scope ends runs
/// the outer function (#3727).
pub(crate) fn test_binds_every_call(test: &TestFact, name: &str) -> bool {
    let bindings = || {
        test.let_bindings
            .iter()
            .filter(|binding| binding.name == name)
    };
    if bindings().next().is_none() {
        return false;
    }
    if bindings().any(|binding| binding.scope_end.is_none()) {
        return true;
    }
    let masked = super::mask_comments_and_strings(&test.body);
    call_spellings(&masked, name)
        .filter(|(_, spelling)| *spelling == CallSpelling::Bare)
        .all(|(at, _)| {
            bindings().any(|binding| {
                binding.scope_end.is_some_and(|end| {
                    (binding.shadow_after_offset as usize..end.offset as usize).contains(&at)
                })
            })
        })
}

/// [`test_binds_every_call`] for a reader of the test's assertions: a scope
/// that holds an assertion also hides the name when the assertion, or the
/// scope itself, calls it bare. The assertion may then read the local's
/// result, directly or through a `let`, so it is never taken as one of the
/// outer function. Assertions are placed by line.
pub(crate) fn test_binds_an_asserted_or_every_call(test: &TestFact, name: &str) -> bool {
    if test_binds_every_call(test, name) {
        return true;
    }
    let mut masked = None;
    test.let_bindings
        .iter()
        .filter(|binding| binding.name == name)
        .any(|binding| {
            let Some(end) = binding.scope_end else {
                return false;
            };
            let mut held = test
                .assertions
                .iter()
                .filter(|assertion| {
                    assertion
                        .line
                        .checked_sub(test.start_line)
                        .is_some_and(|first| {
                            let last = first + assertion.text.trim_end().matches('\n').count();
                            binding.line <= last && first <= end.line
                        })
                })
                .peekable();
            if held.peek().is_none() {
                return false;
            }
            let scope = binding.shadow_after_offset as usize..end.offset as usize;
            call_spellings(
                masked.get_or_insert_with(|| super::mask_comments_and_strings(&test.body)),
                name,
            )
            .any(|(at, spelling)| spelling == CallSpelling::Bare && scope.contains(&at))
                || held.any(|assertion| {
                    call_spellings(&super::mask_comments_and_strings(&assertion.text), name)
                        .any(|(_, spelling)| spelling == CallSpelling::Bare)
                })
        })
}

/// Byte offset in `body` of a direct `callee(` on `body_line`, preferring
/// a match within `call_text` when present.
pub(crate) fn direct_call_start_offset_in_body(
    body: &str,
    body_line: usize,
    callee: &str,
    call_text: &str,
) -> Option<usize> {
    if callee.is_empty() {
        return None;
    }
    let mut line_start = 0usize;
    for (index, line) in body.split_inclusive('\n').enumerate() {
        if index == body_line {
            let trimmed = line.trim_end_matches('\n');
            let needle = format!("{callee}(");
            let mut search = 0usize;
            while let Some(relative) = trimmed[search..].find(&needle) {
                let at = search + relative;
                let direct = match trimmed[..at].chars().next_back() {
                    None => true,
                    Some(before) => {
                        !crate::analysis::is_name_letter(before)
                            && before != '_'
                            && before != '.'
                            && before != ':'
                    }
                };
                // The captured call text may be the whole rest of the line
                // or only the call itself, with more code after it on the
                // same line (`owner(1, 2) }, 7);` inside a macro argument,
                // #20192).
                let rest = &trimmed[at..];
                if direct
                    && (call_text.is_empty()
                        || call_text.contains(rest)
                        || rest.starts_with(call_text))
                {
                    return Some(line_start + at);
                }
                search = at + needle.len();
            }
            return None;
        }
        line_start += line.len();
    }
    None
}

/// Whole-word identifier extraction over one binding pattern's text
/// (#3727 Slice A): maximal runs of ASCII alphanumeric characters plus
/// underscore, delimited by any other character. Residual (documented): the
/// byte-level scanner can see whole-word shapes in non-ASCII identifier
/// spellings this ASCII vocabulary does not tokenize; such spellings never
/// produce a matching fact name.
pub(crate) fn extract_pattern_words(pattern: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for character in pattern.chars() {
        if crate::analysis::is_name_letter(character) || character == '_' {
            current.push(character);
        } else if !current.is_empty() {
            // Clone-and-clear, not `mem::take`: `take` leaves a
            // zero-capacity accumulator that reallocates on every word
            // (#3739 review, gemini h6ZRu). The output is identical.
            words.push(current.clone());
            current.clear();
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words.sort();
    words.dedup();
    words
}

/// #3714 round-2 review (devin hIL0i): the body-relative line index of the
/// FIRST `let` binding whose binding pattern names `callee` (bounded) — this
/// covers `let mut`, `let ref`, typed bindings, and destructuring patterns
/// (round-2 review, devin hDROE).
///
/// The caller passes a comment-and-string-masked body, so shadow-shaped text
/// inside comments or string literals never defeats a real call (#3728
/// round-3 review, coderabbit + devin).
///
/// The earliest byte offset in `body` immediately after a `let` statement's
/// closing `;` whose pattern binds `callee`. Calls in the initializer are
/// strictly before this offset and are not shadowed. Nested-block bindings
/// still defeat later calls in this whole-body approximation (under-credit
/// only); full lexical scopes remain #3727 follow-up.
pub(crate) fn test_body_let_shadow_line(body: &str, callee: &str) -> Option<usize> {
    if callee.is_empty() {
        return None;
    }
    let mut search = 0usize;
    let mut earliest: Option<usize> = None;
    while let Some(offset) = body[search..].find("let ") {
        let start = search + offset;
        search = start + 4;
        let before_ok = start == 0
            || !(body.as_bytes()[start - 1].is_ascii_alphanumeric()
                || body.as_bytes()[start - 1] == b'_');
        if !before_ok {
            continue;
        }
        let region = &body[start + "let ".len()..];
        let bytes = region.as_bytes();
        let mut depth = 0isize;
        let mut in_string = false;
        let mut escaped = false;
        let mut pattern_end = None;
        for (offset, byte) in bytes.iter().enumerate() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if *byte == b'\\' {
                    escaped = true;
                } else if *byte == b'"' {
                    in_string = false;
                }
                continue;
            }
            match byte {
                b'"' => in_string = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth == 0 => break,
                b'=' if depth == 0 => {
                    pattern_end = Some(offset);
                    break;
                }
                _ => {}
            }
        }
        let Some(pattern_end) = pattern_end else {
            continue;
        };
        let pattern = region[..pattern_end].trim();
        // A bound name is spelled in its pattern, so a pattern without it is
        // not parsed: this is asked for every call in a body.
        if !pattern.contains(callee)
            || !crate::analysis::syntax::ra::let_pattern_binding_names(pattern)
                .iter()
                .any(|name| name == callee)
        {
            continue;
        }
        let initializer = &region[pattern_end + 1..];
        let init_bytes = initializer.as_bytes();
        depth = 0;
        in_string = false;
        escaped = false;
        let mut stmt_end = None;
        for (offset, byte) in init_bytes.iter().enumerate() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if *byte == b'\\' {
                    escaped = true;
                } else if *byte == b'"' {
                    in_string = false;
                }
                continue;
            }
            match byte {
                b'"' => in_string = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth == 0 => {
                    stmt_end = Some(offset);
                    break;
                }
                _ => {}
            }
        }
        let Some(stmt_end) = stmt_end else {
            continue;
        };
        let shadow_after = start + "let ".len() + pattern_end + 1 + stmt_end + 1;
        earliest = Some(earliest.map_or(shadow_after, |current| current.min(shadow_after)));
    }
    earliest
}

/// #3714 round-1 review (devin hC): a same-named local definition in the
/// test body impersonates the seam callee — the captured `CallFact` name
/// alone cannot distinguish a real seam-callee call from a call of a
/// same-named helper defined in the test itself.
///
/// #3714 round-2 review (devin hIL0i): a `fn <callee>` item is hoisted and
/// in scope for the WHOLE test body, so one same-named local fn defeats
/// every captured call (unlike `let` bindings, which are positional — see
/// [`test_body_let_shadow_line`]).
///
/// The caller passes a comment-and-string-masked body, so a mentioned
/// `fn <callee>` shape inside a comment or string never defeats a real
/// call (#3728 round-3 review, coderabbit + devin).
///
/// Residual (documented): same-named definitions elsewhere in the test's
/// package and qualified paths remain indistinguishable at name level; the
/// `SeamCalleeCall` relation carries no variant claim, so the defeat gap can
/// only over-relate (weakly), never over-credit variant identity.
pub(crate) fn test_body_defines_callee_fn(body: &str, callee: &str) -> bool {
    if callee.is_empty() {
        return false;
    }
    let mut search = 0usize;
    while let Some(offset) = body[search..].find("fn ") {
        let start = search + offset;
        let before_ok = start == 0
            || !(body.as_bytes()[start - 1].is_ascii_alphanumeric()
                || body.as_bytes()[start - 1] == b'_');
        if before_ok {
            let name_start = start + "fn ".len();
            let name = body[name_start..].trim_start();
            if let Some(after_name) = name.strip_prefix(callee)
                && after_name
                    .chars()
                    .next()
                    .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            {
                return true;
            }
        }
        search = start + 3;
    }
    false
}

/// Combined defeat at a use site: a hoisted `fn <callee>` defeats every
/// line; a `let` binding defeats at or after its own line. `body_line` is
/// the body-relative line of the use (call site or match scrutinee).
/// Callers pass a comment-and-string-masked body.
pub(crate) fn body_shadows_callee_at_line(body: &str, callee: &str, body_line: usize) -> bool {
    if test_body_defines_callee_fn(body, callee) {
        return true;
    }
    if test_body_scoped_shadow_at_line(body, callee) {
        return true;
    }
    let Some(shadow_after) = test_body_let_shadow_line(body, callee) else {
        return false;
    };
    body_line > let_end_line(body, shadow_after)
}

/// The line of the `;` that ends the `let` whose shadow starts at
/// `shadow_after`.
fn let_end_line(body: &str, shadow_after: usize) -> usize {
    body[..shadow_after.saturating_sub(1)]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
}

/// Binding patterns inside one match arm, after the `if` guard is removed.
fn match_arm_pattern_region(pre_arrow: &str) -> &str {
    let bytes = pre_arrow.as_bytes();
    let mut depth = 0i32;
    for index in 0..bytes.len() {
        if depth == 0 && bytes[index] == b'i' && pre_arrow[index..].starts_with("if ") {
            let before_ok = index == 0
                || !((bytes[index - 1].is_ascii_alphanumeric() || !bytes[index - 1].is_ascii())
                    || bytes[index - 1] == b'_');
            if before_ok {
                return pre_arrow[..index].trim();
            }
        }
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            _ => {}
        }
    }
    pre_arrow.trim()
}

/// Within one arm's pattern slice, keep tuple/struct binding names that a
/// plain `rsplit` on `,` would drop (#14508 review, #19494 depth floor).
fn arm_pattern_before_arrow(text: &str) -> &str {
    let mut depth = 0i32;
    let mut cut = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            b'(' | b'[' => depth += 1,
            b'{' => {
                if depth == 0 {
                    cut = index + 1;
                }
                depth += 1;
            }
            b',' | b';' if depth == 0 => cut = index + 1,
            _ => {}
        }
    }
    text[cut..].trim()
}

fn find_top_level_fat_arrow(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for index in 0..bytes.len().saturating_sub(1) {
        if depth == 0 && bytes[index] == b'=' && bytes[index + 1] == b'>' {
            return Some(index);
        }
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            _ => {}
        }
    }
    None
}

fn consume_match_arm_body(text: &str) -> usize {
    let leading = text.len() - text.trim_start().len();
    let body = &text[leading..];
    if body.is_empty() {
        return leading;
    }
    let bytes = body.as_bytes();
    if bytes[0] == b'{' {
        let mut depth = 0usize;
        for (index, byte) in bytes.iter().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return leading + index + 1;
                    }
                }
                _ => {}
            }
        }
        return leading + body.len();
    }
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => paren += 1,
            b')' => paren = (paren - 1).max(0),
            b'[' => bracket += 1,
            b']' => bracket = (bracket - 1).max(0),
            b'{' => brace += 1,
            b'}' => {
                if paren == 0 && bracket == 0 && brace == 0 {
                    return leading + index;
                }
                brace = (brace - 1).max(0);
            }
            b',' if paren == 0 && bracket == 0 && brace == 0 => return leading + index,
            _ => {}
        }
    }
    leading + body.len()
}

fn match_arm_bindings_shadow_callee(arms: &str, callee: &str) -> bool {
    let bytes = arms.as_bytes();
    let mut pos = 0usize;
    while pos < arms.len() {
        while pos < arms.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b',') {
            pos += 1;
        }
        if pos >= arms.len() || bytes[pos] == b'}' {
            break;
        }
        let arm_start = pos;
        let Some(arrow) = find_top_level_fat_arrow(&arms[pos..]) else {
            break;
        };
        let pre_arrow = &arms[arm_start..arm_start + arrow];
        let pattern = arm_pattern_before_arrow(match_arm_pattern_region(pre_arrow));
        if pattern_contains_word(pattern, callee) {
            return true;
        }
        pos = arm_start + arrow + 2;
        pos += consume_match_arm_body(&arms[pos..]);
    }
    false
}

/// Lexical fallback for the scoped binding forms the parser facts cover
/// (#14508 review): a closure, `for`, match-arm, `if let`/`while let` or
/// nested-fn parameter that names `callee`. The lexical path is a
/// whole-body approximation like [`test_body_let_shadow_line`]: it withholds
/// credit for the whole body rather than computing the binding's exact
/// extent. That is the fail-closed direction (a genuine call after the scope
/// may lose credit on a file the parser could not read), and it keeps the
/// fallback from crediting a scoped binding as the owner.
pub(crate) fn test_body_scoped_shadow_at_line(body: &str, callee: &str) -> bool {
    if callee.is_empty() {
        return false;
    }
    if for_loop_binding_shadows(body, callee) {
        return true;
    }
    if let_keyword_binding_shadows(body, "if let ", callee)
        || let_keyword_binding_shadows(body, "while let ", callee)
    {
        return true;
    }
    let mut search = 0usize;
    while let Some(offset) = body[search..].find("match ") {
        let open = search + offset;
        let Some(brace) = body[open..].find('{') else {
            break;
        };
        let arms = &body[open + brace + 1..];
        if match_arm_bindings_shadow_callee(arms, callee) {
            return true;
        }
        search = open + brace + 1;
    }
    if closure_binding_shadows(body, callee) {
        return true;
    }
    let mut search = 0usize;
    while let Some(offset) = body[search..].find("fn ") {
        let start = search + offset;
        search = start + 3;
        let Some(params) = nested_fn_parameter_slice(body, start) else {
            continue;
        };
        if pattern_contains_word(params, callee) {
            return true;
        }
    }
    false
}

fn identifier_boundary_before(body: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let before = body.as_bytes()[index - 1];
    !((before.is_ascii_alphanumeric() || !before.is_ascii()) || before == b'_')
}

/// Parameter list of a nested `fn name(..)` item, not `run_fn` plus a later `(`.
fn nested_fn_parameter_slice(body: &str, fn_keyword_start: usize) -> Option<&str> {
    if !identifier_boundary_before(body, fn_keyword_start) {
        return None;
    }
    let bytes = body.as_bytes();
    let mut cursor = fn_keyword_start + 3;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let name_start = cursor;
    while cursor < bytes.len()
        && ((bytes[cursor].is_ascii_alphanumeric() || !bytes[cursor].is_ascii())
            || bytes[cursor] == b'_')
    {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'<') {
        let mut angle = 0usize;
        let mut closed = false;
        for (offset, byte) in bytes[cursor..].iter().enumerate() {
            match byte {
                b'<' => angle += 1,
                b'>' => {
                    angle -= 1;
                    if angle == 0 {
                        cursor += offset + 1;
                        closed = true;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !closed {
            return None;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
    }
    if bytes.get(cursor) != Some(&b'(') {
        return None;
    }
    let open = cursor;
    let mut depth = 0usize;
    for (offset, byte) in bytes[open..].iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&body[open + 1..open + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn for_loop_binding_shadows(body: &str, callee: &str) -> bool {
    let mut search = 0usize;
    while let Some(offset) = body[search..].find("for ") {
        let start = search + offset;
        if !identifier_boundary_before(body, start) {
            search = start + 1;
            continue;
        }
        let pattern_start = start + 4;
        let Some(in_index) = find_for_in_separator(&body[pattern_start..]) else {
            search = start + 4;
            continue;
        };
        let pattern = body[pattern_start..pattern_start + in_index].trim();
        if pattern_contains_word(pattern, callee) {
            return true;
        }
        search = start + 4;
    }
    false
}

/// `for <pat> in` at delimiter depth zero; `impl Trait for Type` is not a loop.
fn find_for_in_separator(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < bytes.len() {
        if depth == 0 {
            if bytes[index] == b'{' || bytes[index] == b';' || bytes[index..].starts_with(b"where ")
            {
                return None;
            }
            if bytes[index] == b'i' && text[index..].starts_with("in ") {
                let before_ok = index == 0
                    || !((bytes[index - 1].is_ascii_alphanumeric()
                        || !bytes[index - 1].is_ascii())
                        || bytes[index - 1] == b'_');
                if before_ok {
                    return Some(index);
                }
            }
        }
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = (depth - 1).max(0),
            _ => {}
        }
        index += 1;
    }
    None
}

fn let_keyword_binding_shadows(body: &str, keyword: &str, callee: &str) -> bool {
    let mut search = 0usize;
    while let Some(offset) = body[search..].find(keyword) {
        let start = search + offset;
        if !identifier_boundary_before(body, start) {
            search = start + 1;
            continue;
        }
        let pattern_start = start + keyword.len();
        let Some((pattern, next)) = read_let_pattern_until_assign(&body[pattern_start..]) else {
            search = start + keyword.len();
            continue;
        };
        if pattern_contains_word(pattern, callee) {
            return true;
        }
        search = pattern_start + next;
    }
    false
}

fn read_let_pattern_until_assign(text: &str) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < bytes.len() {
        if depth == 0 && bytes[index] == b';' {
            return None;
        }
        if depth == 0 && bytes[index] == b'=' {
            let doubled = bytes.get(index + 1) == Some(&b'=');
            let arrow = bytes.get(index + 1) == Some(&b'>');
            let le = bytes.get(index.saturating_sub(1)) == Some(&b'<');
            let ne = bytes.get(index.saturating_sub(1)) == Some(&b'!');
            if !doubled && !arrow && !le && !ne {
                return Some((text[..index].trim(), index + 1));
            }
        }
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' => depth = (depth - 1).max(0),
            b'}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn closure_binding_shadows(body: &str, callee: &str) -> bool {
    let bytes = body.as_bytes();
    let mut search = 0usize;
    while let Some(offset) = body[search..].find('|') {
        let start = search + offset;
        if bytes.get(start + 1) == Some(&b'|') {
            search = start + 2;
            continue;
        }
        if closure_pipe_opens_at(body, start) {
            let Some(close) = find_closure_closing_pipe(body, start + 1) else {
                break;
            };
            let params = &body[start + 1..close];
            if closure_params_look_like_patterns(params) && pattern_contains_word(params, callee) {
                return true;
            }
            search = close + 1;
        } else {
            search = start + 1;
        }
    }
    false
}

fn closure_pipe_opens_at(body: &str, pipe_index: usize) -> bool {
    if !pipe_follows_expression_boundary(body, pipe_index) {
        return false;
    }
    let Some(close) = find_closure_closing_pipe(body, pipe_index + 1) else {
        return false;
    };
    closure_params_look_like_patterns(&body[pipe_index + 1..close])
}

fn pipe_follows_expression_boundary(body: &str, pipe_index: usize) -> bool {
    let bytes = body.as_bytes();
    let mut index = pipe_index;
    while index > 0 && bytes[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    if index == 0 {
        return true;
    }
    let byte = bytes[index - 1];
    if matches!(
        byte,
        b'(' | b'['
            | b'{'
            | b','
            | b';'
            | b'='
            | b':'
            | b'!'
            | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'&'
            | b'^'
            | b'<'
            | b'>'
            | b'?'
    ) {
        return true;
    }
    if byte == b'>' && index >= 2 && bytes[index - 2] == b'=' {
        return true;
    }
    if let Some(word_start) = preceding_word_start(body, index) {
        let word = &body[word_start..index];
        return matches!(word, "move" | "async" | "return" | "break" | "const");
    }
    false
}

fn preceding_word_start(body: &str, end: usize) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut index = end;
    while index > 0 && bytes[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    let word_end = index;
    while index > 0
        && ((bytes[index - 1].is_ascii_alphanumeric() || !bytes[index - 1].is_ascii())
            || bytes[index - 1] == b'_')
    {
        index -= 1;
    }
    (word_end > index).then_some(index)
}

fn find_closure_closing_pipe(body: &str, from: usize) -> Option<usize> {
    body[from..].find('|').map(|offset| from + offset)
}

fn closure_params_look_like_patterns(params: &str) -> bool {
    !(params.contains(';') || params.contains('{') || params.contains('}'))
}

/// Whole-word containment: `word` delimited by non-identifier characters on
/// both sides.
fn pattern_contains_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut search = 0usize;
    while let Some(offset) = text[search..].find(word) {
        let start = search + offset;
        let end = start + word.len();
        let before_ok = start == 0
            || !((bytes[start - 1].is_ascii_alphanumeric() || !bytes[start - 1].is_ascii())
                || bytes[start - 1] == b'_');
        let after_ok = end >= bytes.len()
            || !((bytes[end].is_ascii_alphanumeric() || !bytes[end].is_ascii())
                || bytes[end] == b'_');
        if before_ok && after_ok {
            return true;
        }
        search = end;
    }
    false
}

#[cfg(test)]
mod fact_authority_tests;
