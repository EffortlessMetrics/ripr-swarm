//! Dormant Go syntax substrate (ADR 0025). No language dispatch consumes it.
mod parser;
mod role;

struct GoAdapter;

impl GoAdapter {
    fn parse(source: String, cancelled: impl Fn() -> bool) -> parser::Outcome {
        parser::parse(&source, cancelled)
    }
}

// Check the owned-source entry point until adapter dispatch (#6355) consumes it.
const _: fn(String, fn() -> bool) -> parser::Outcome = GoAdapter::parse;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod role_tests;
