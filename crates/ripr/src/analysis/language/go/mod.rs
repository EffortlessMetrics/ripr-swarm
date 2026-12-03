//! Dormant Go syntax substrate (ADR 0025). No language dispatch consumes it.
mod parser;
mod role;

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "The parser precedes adapter dispatch (#6355).")
)]
struct GoAdapter;

impl GoAdapter {
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "The parser precedes adapter dispatch (#6355).")
    )]
    fn parse(source: String, cancelled: impl Fn() -> bool) -> parser::Outcome {
        parser::parse(&source, cancelled)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod role_tests;
