#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::*;

fn around(source: &str, line: usize) -> Option<Vec<usize>> {
    CoveredLines::read(source)?
        .around(line)
        .map(|lines| lines.into_iter().collect())
}

#[test]
fn a_statement_covers_its_lines_and_a_block_only_its_header() {
    let source = "fn f(
    n: u32,
) -> u32 {
    // note
    add(
        // why
        n,
        \"a\",
    );
    if n > 1
        && n < 9
    {
        add(n);
    } else if n == 0 {
        let k = if n > 3 {
            1
        } else {
            2
        };
    }
    macro_rules! limit {
        () => { 10 };
    }
    match n {
        0 => add(
            n,
        ),
        _ => {
            add(1);
        }
    }
}
";
    for (line, lines) in [
        (1, Some(vec![1, 2, 3, 32])),
        (4, None),
        (5, Some(vec![5, 7, 8, 9])),
        (6, None),
        (7, Some(vec![5, 7, 8, 9])),
        (10, Some(vec![10, 11, 12, 14, 20])),
        (13, Some(vec![13])),
        (15, Some(vec![15, 16, 17, 18, 19])),
        // The branch value is a unit of its own.
        (16, Some(vec![16])),
        (21, Some(vec![21, 22, 23])),
        (24, Some(vec![24, 31])),
        (25, Some(vec![25, 26, 27])),
        (28, Some(vec![28, 30])),
        (29, Some(vec![29])),
        (99, None),
    ] {
        assert_eq!(around(source, line), lines, "line {line}");
    }
    assert_eq!(around("fn f() {}", 1), Some(vec![1]));
    assert_eq!(around("fn f( {", 1), None);
}
