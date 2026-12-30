use super::{GuardJoin, collect_terminal_guard, collect_terminal_guard_header};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::extract::oracles::scan::{delimited_contents_at, terminal_err_return_end};

/// The rule as it was written before rows were read once: mask and match the
/// whole joined text again for every row.
fn body_open_by_rescan(statement: &str) -> Result<Option<usize>, ()> {
    let masked = mask_comments_and_strings(statement);
    let mut cursor = 0;
    while let Some(offset) = masked[cursor..].find(['(', '[', '{']) {
        let open = cursor + offset;
        if masked.as_bytes()[open] == b'{' && !masked[..open].trim_end().ends_with('!') {
            return Ok(Some(open));
        }
        let contents = delimited_contents_at(statement, open).ok_or(())?;
        cursor = open + contents.len() + 2;
    }
    Ok(None)
}

fn join_by_rescan(rows: &[&str]) -> (String, usize) {
    let mut statement = rows[0].trim().to_string();
    let mut taken = 1;
    loop {
        let needs_body = match body_open_by_rescan(&statement) {
            Ok(Some(brace)) if delimited_contents_at(&statement, brace).is_some() => break,
            Ok(Some(_)) | Err(()) => false,
            Ok(None) => true,
        };
        let Some(row) = rows.get(taken) else {
            break;
        };
        let candidate = format!("{statement}\n{}", row.trim());
        if needs_body {
            let masked = mask_comments_and_strings(&candidate);
            let tail = masked[statement.len()..].trim_start();
            if !tail.is_empty() && !tail.starts_with('{') {
                break;
            }
        }
        statement = candidate;
        taken += 1;
    }
    (statement, taken)
}

fn joined(rows: &[&str], header: bool) -> (String, usize) {
    let mut lines = rows.iter().copied().enumerate().peekable();
    let mut statement = lines
        .next()
        .map(|(_, row)| row.trim().to_string())
        .unwrap_or_default();
    if header {
        collect_terminal_guard_header(&mut statement, &mut lines);
    } else {
        collect_terminal_guard(&mut statement, &mut lines);
    }
    (statement, rows.len() - lines.count())
}

/// What the header caller reads: the body's place and whether its first row
/// returns an `Err`.
fn header_answer(statement: &str) -> Option<usize> {
    let brace = body_open_by_rescan(statement).ok()??;
    terminal_err_return_end(&statement[brace + 1..])?;
    Some(brace)
}

#[test]
fn joining_row_by_row_matches_a_rescan_of_every_prefix() {
    const PIECES: [&str; 24] = [
        "x == 1",
        " {",
        "}",
        "(",
        ")",
        "[",
        "]",
        "vec![1]",
        "m! {",
        "!",
        "\"",
        "\"a } b\"",
        "\"\\\"",
        "r#\"",
        "\"#",
        "/*",
        "*/",
        "// }",
        "'{'",
        "'a",
        "\u{e9}",
        "return Err(1);",
        "return",
        "",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    let mut joined_rows = 0;
    let mut returning = 0;
    for _ in 0..20_000 {
        let mut rows = vec!["if ".to_string()];
        for row in 0..1 + next(7) {
            if row > 0 {
                rows.push(String::new());
            }
            for _ in 0..next(4) {
                let piece = PIECES[next(PIECES.len())];
                rows[row].push_str(piece);
            }
        }
        let rows = rows.iter().map(String::as_str).collect::<Vec<_>>();
        let expected = join_by_rescan(&rows);
        assert_eq!(joined(&rows, false), expected, "{rows:?}");
        let answer = header_answer(&expected.0);
        assert_eq!(header_answer(&joined(&rows, true).0), answer, "{rows:?}");
        joined_rows += usize::from(expected.1 > 2);
        returning += usize::from(answer.is_some());
    }
    assert!(joined_rows > 1_000, "{joined_rows}");
    assert!(returning > 50, "{returning}");
}

#[test]
fn each_row_of_an_unclosed_guard_is_masked_once() {
    let mut text = "if x != 1 {".to_string();
    let mut guard = GuardJoin::default();
    guard.read(&text);
    for _ in 0..500 {
        text.push_str("\nassert_eq!(\"a\", f(1)); /* note */");
        guard.read(&text);
    }
    assert_eq!(guard.masked_bytes, text.len());
    assert_eq!(guard.masked, mask_comments_and_strings(&text));
}

#[test]
fn rows_inside_an_open_literal_are_not_masked_again() {
    let mut text = "if x == r#\"open".to_string();
    let mut guard = GuardJoin::default();
    guard.read(&text);
    let opened = guard.masked_bytes;
    for _ in 0..500 {
        text.push_str("\n{ row");
        guard.read(&text);
    }
    assert_eq!(guard.masked_bytes, opened);
    text.push_str("\nend\"# {");
    guard.read(&text);
    assert_eq!(guard.masked, mask_comments_and_strings(&text));
}

#[test]
fn header_join_stops_at_a_body_that_does_not_return() {
    let rows = ["if x != 1 {", "// why", "let y = 1;", "let z = 2;", "}"];
    assert_eq!(joined(&rows, true).1, 3);
    assert_eq!(joined(&rows, false).1, 5);
}
