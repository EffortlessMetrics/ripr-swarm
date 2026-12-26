#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
//! #19695: the whole-file facts the always-failing reading needs are read
//! once per file, not once per test body, and a different file gets its own
//! answers.

use super::*;
use ra_ap_syntax::Edition;

fn bodies(source: &str) -> Vec<ast::BlockExpr> {
    ast::SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|name| name.text().starts_with('t'))
        })
        .filter_map(|function| function.body())
        .collect()
}

#[test]
fn every_test_body_of_a_file_shares_one_read_of_the_file() {
    let mut source = String::from("fn stop() -> ! { loop {} }\n");
    for at in 0..50 {
        source.push_str(&format!("fn t{at}() {{ stop(); assert!(false); }}\n"));
    }
    let bodies = bodies(&source);
    assert_eq!(bodies.len(), 50);
    let _ = take_file_fact_reads();
    for body in &bodies {
        // `stop()` never returns, so the later `assert!(false)` may not run.
        assert_eq!(always_failing_statement(body, &[]), None);
    }
    assert_eq!(take_file_fact_reads(), 1);
}

#[test]
fn another_file_is_read_for_its_own_answers() {
    let diverging = bodies("fn stop() -> ! { loop {} }\nfn t() { stop(); assert!(false); }\n");
    let plain = bodies("fn stop() {}\nfn t() { stop(); assert!(false); }\n");
    let _ = take_file_fact_reads();
    for _ in 0..2 {
        assert_eq!(always_failing_statement(&diverging[0], &[]), None);
        assert_eq!(
            always_failing_statement(&plain[0], &[]).as_deref(),
            Some("assert!(false)")
        );
    }
    assert_eq!(take_file_fact_reads(), 4);
}
