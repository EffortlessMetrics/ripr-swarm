//! Dormant Go syntax substrate (ADR 0025). No language dispatch consumes it.
#![cfg_attr(
    any(not(test), ripr_lib_test_skip = "analysis::language::go"),
    expect(
        dead_code,
        reason = "#6352: the Go parser is dormant until adapter dispatch (#6355) consumes it"
    )
)]

mod imports;
mod parser;

struct GoAdapter;

impl GoAdapter {
    fn parse(source: String, cancelled: impl Fn() -> bool) -> parser::Outcome {
        parser::parse(&source, cancelled)
    }
}

#[cfg(test)]
mod tests;
