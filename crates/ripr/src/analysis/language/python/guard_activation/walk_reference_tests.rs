//! The linked guard walks against plain ones that read every earlier line
//! (#16443). The plain walks are the ones the links replaced. Both have to
//! answer alike on any text, malformed blocks and strings included.
#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::*;

fn plain_walk_guards(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
) -> Option<GuardWalk> {
    let lines = super::super::line_index::line_index(owner_source);
    let changed_index = changed_line.checked_sub(1)?;
    if owner.start_line == 0 || changed_index >= lines.len() {
        return None;
    }
    let changed = lines.line(changed_index)?;
    if changed.trim().is_empty() {
        return None;
    }
    let mut threshold = lines.indent(changed_index)?;
    let mut conditions = Vec::new();
    let mut else_chains = Vec::new();
    let body_start = owner_body_start(owner_source, owner);
    for index in (body_start..changed_index).rev() {
        let (masked, starts_in_code) = lines.triple(index)?;
        let trimmed = lines.line(index)?.trim();
        let indent = lines.indent(index)?;
        if masked_header_opens_string(trimmed, masked, starts_in_code) && indent < threshold {
            return None;
        }
        if masked {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent >= threshold {
            continue;
        }
        if let Some(condition) = trimmed
            .strip_prefix("if ")
            .or_else(|| trimmed.strip_prefix("elif "))
        {
            let condition = condition.trim_end().strip_suffix(':')?.trim();
            conditions.push((index, condition.to_string()));
            threshold = indent;
            continue;
        }
        if trimmed.starts_with("else") {
            if trimmed != "else:" {
                return None;
            }
            else_chains.extend(plain_else_chain(&lines, index, body_start)?);
            threshold = indent;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("while ") {
            let condition = rest.trim_end().strip_suffix(':')?.trim();
            conditions.push((index, condition.to_string()));
            threshold = indent;
            continue;
        }
        if let Some(iterable) = for_iterable(trimmed) {
            conditions.push((index, format!("len({iterable}) > 0")));
            threshold = indent;
            continue;
        }
        if is_block_opener(trimmed) {
            threshold = indent;
            continue;
        }
        return None;
    }
    conditions.reverse();
    else_chains.reverse();
    (!conditions.is_empty() || !else_chains.is_empty()).then_some(GuardWalk {
        conditions,
        else_chains,
    })
}

fn plain_else_chain(
    lines: &super::super::line_index::LineIndex,
    else_index: usize,
    body_start: usize,
) -> Option<Vec<(usize, String)>> {
    let else_indent = lines.indent(else_index)?;
    let mut chain = Vec::new();
    for index in (body_start..else_index).rev() {
        let trimmed = lines.line(index)?.trim();
        let (masked, starts_in_code) = lines.triple(index)?;
        let indent = lines.indent(index)?;
        if masked_header_opens_string(trimmed, masked, starts_in_code) && indent <= else_indent {
            return None;
        }
        if masked {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent > else_indent {
            continue;
        }
        if indent < else_indent {
            return None;
        }
        let (condition, is_head) =
            match (trimmed.strip_prefix("elif "), trimmed.strip_prefix("if ")) {
                (Some(rest), _) => (rest, false),
                (_, Some(rest)) => (rest, true),
                _ => return None,
            };
        let condition = condition.trim_end().strip_suffix(':')?.trim();
        if !header_opens_deeper_block(lines, index, else_indent, else_index) {
            return None;
        }
        chain.push((index, condition.to_string()));
        if is_head {
            return Some(chain);
        }
    }
    None
}

fn plain_early_exits(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
) -> Vec<(usize, String)> {
    let lines = super::super::line_index::line_index(owner_source);
    let in_string = |index: usize| lines.triple(index).map(|(masked, _)| masked);
    let Some(changed_index) = changed_line.checked_sub(1) else {
        return Vec::new();
    };
    let (Some(changed), Some(mut block_indent)) =
        (lines.line(changed_index), lines.indent(changed_index))
    else {
        return Vec::new();
    };
    if owner.start_line == 0 || changed.trim().is_empty() {
        return Vec::new();
    }
    if in_string(changed_index).unwrap_or(true) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for index in (owner_body_start(owner_source, owner)..changed_index).rev() {
        let (Some(masked), Some(raw), Some(indent)) =
            (in_string(index), lines.line(index), lines.indent(index))
        else {
            continue;
        };
        if masked {
            continue;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent < block_indent {
            if !super::super::arm_activation::strip_comment(trimmed)
                .trim_end()
                .ends_with(':')
            {
                break;
            }
            block_indent = indent;
            continue;
        }
        if indent > block_indent {
            continue;
        }
        let Some(condition) = super::super::arm_activation::strip_comment(trimmed)
            .strip_prefix("if ")
            .and_then(|rest| rest.trim_end().strip_suffix(':'))
        else {
            continue;
        };
        let mut body: Vec<(&str, usize)> = Vec::new();
        let mut chain_continues = false;
        for next in index + 1..lines.len() {
            let (Some(line), Some(line_indent)) = (lines.line(next), lines.indent(next)) else {
                break;
            };
            if in_string(next).unwrap_or(false) {
                continue;
            }
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if line_indent > block_indent {
                body.push((line, line_indent));
                continue;
            }
            chain_continues = t.starts_with("elif ") || t.starts_with("else");
            break;
        }
        let terminates = match (body.first(), body.last()) {
            (Some((_, first_indent)), Some((last, last_indent))) => {
                let t = last.trim();
                first_indent == last_indent
                    && (t == "return"
                        || t.starts_with("return ")
                        || t == "raise"
                        || t.starts_with("raise "))
            }
            _ => false,
        };
        if terminates && !chain_continues {
            found.push((index, condition.trim().to_string()));
        }
    }
    found.reverse();
    found
}

/// A small deterministic generator, so a failure names a repeatable source.
struct Pick(u64);

impl Pick {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or_default() % bound
    }
}

/// The first `PLAIN_HEADERS` read as headers; the rest are odd or cut short.
const HEADERS: [&str; 20] = [
    "if x > 0:",
    "if x == 1:  # top",
    "if y == \"#\":",
    "elif y:",
    "else:",
    "while x:",
    "for i in items:",
    "for i in range(3):",
    "with open(p) as h:",
    "try:",
    "except ValueError:",
    "def g():",
    "class C:",
    "else :",
    "finally:",
    "if x and (",
    "elif (y",
    "if \"\"\"text",
    "for s in \"\"\"a",
    "else: x = 1",
];
const PLAIN_HEADERS: usize = 7;

/// The first `PLAIN_STATEMENTS` are whole statements.
const STATEMENTS: [&str; 14] = [
    "return 1",
    "return",
    "raise ValueError(x)",
    "x += 1",
    "pass",
    "raise",
    "# note",
    "",
    "\"\"\"doc\"\"\"",
    "    # deep",
    "x = call(",
    "y):",
    "return \"\"\"a",
    "\"\"\"",
];
const PLAIN_STATEMENTS: usize = 5;

fn random_body(pick: &mut Pick) -> String {
    let mut source = String::from("def f(x, y, items, p):\n");
    let mut depth = 1usize;
    let odd = pick.below(2) == 0;
    for _ in 0..4 + pick.below(16) {
        // Mostly well nested; now and then an indent no block opened.
        let indent = match if odd { pick.below(12) } else { 2 } {
            0 => pick.below(5) * 4,
            1 => (depth * 4).saturating_sub(2),
            _ => depth * 4,
        };
        let header = pick.below(2) == 0;
        let line = if header {
            HEADERS[pick.below(if odd { HEADERS.len() } else { PLAIN_HEADERS })]
        } else {
            STATEMENTS[pick.below(if odd {
                STATEMENTS.len()
            } else {
                PLAIN_STATEMENTS
            })]
        };
        source.push_str(&" ".repeat(indent));
        source.push_str(line);
        source.push('\n');
        depth = if header {
            (indent / 4 + 1).min(6)
        } else if pick.below(2) == 0 {
            1 + pick.below(depth)
        } else {
            depth
        };
    }
    source
}

#[test]
fn the_linked_walks_answer_as_the_plain_ones() -> Result<(), String> {
    let mut owner = super::super::owners_tests::extract_owners(
        std::path::Path::new("subject.py"),
        "def f(x, y, items, p):\n    return x\n",
    )
    .into_iter()
    .next()
    .ok_or("no owner")?;
    let mut pick = Pick(16_443);
    let (mut guards, mut chains, mut exits) = (0usize, 0usize, 0usize);
    for _ in 0..12_000 {
        let source = random_body(&mut pick);
        let count = source.lines().count();
        owner.end_line = count;
        for line in 0..=count + 1 {
            let read = |walk: Option<GuardWalk>| walk.map(|w| (w.conditions, w.else_chains));
            let linked = read(walk_guards(&owner, &source, line));
            assert_eq!(
                linked,
                read(plain_walk_guards(&owner, &source, line)),
                "guards of line {line}:\n{source}"
            );
            let linked_exits = early_exit_conditions(&owner, &source, line);
            assert_eq!(
                linked_exits,
                plain_early_exits(&owner, &source, line),
                "exits before line {line}:\n{source}"
            );
            guards += usize::from(linked.is_some());
            chains += usize::from(linked.is_some_and(|(_, chain)| !chain.is_empty()));
            exits += usize::from(!linked_exits.is_empty());
        }
    }
    // The sources have to exercise all three walks.
    assert!(
        guards > 1_000 && chains > 100 && exits > 1_000,
        "{guards} guards, {chains} else chains, {exits} exits"
    );
    Ok(())
}
