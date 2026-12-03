//! Dormant Go syntax substrate (ADR 0025). No language dispatch consumes it.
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
mod scope_tests;
#[cfg(test)]
mod tests;
