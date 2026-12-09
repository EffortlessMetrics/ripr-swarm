//! Internal syntax-only Go adapter (ADR 0025). Public routing remains dormant.
mod adapter;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Import and project facts precede Go dispatch (#6358, #6403)."
    )
)]
mod imports;
pub(crate) mod parser;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Scope facts precede their #6411 and #6425 consumers."
    )
)]
pub(crate) mod scope;
mod role;
mod workspace;

pub(super) struct GoAdapter;

impl GoAdapter {
    fn parse(source: String, cancelled: impl Fn() -> bool) -> parser::Outcome {
        parser::parse(&source, cancelled)
    }
}

// Retain the owned-source parser contract alongside the bounded file-header projection.
const _: fn(String, fn() -> bool) -> parser::Outcome = GoAdapter::parse;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod role_tests;

#[cfg(test)]
mod dispatch_tests;

#[cfg(test)]
mod scope_tests;
