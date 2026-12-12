//! Internal syntax-only Go adapter (ADR 0025). Public routing remains dormant.
mod adapter;
mod binding_project;
mod bindings;
mod build_context;
mod build_expression;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "The Go coordinate substrate precedes semantic probe producers (#6416)."
    )
)]
mod coordinates;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Import and project facts precede Go dispatch (#6358, #6403)."
    )
)]
mod imports;
mod owners;
pub(crate) mod parser;
mod role;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Scope facts precede their #6411 and #6425 consumers."
    )
)]
pub(crate) mod scope;
mod workspace;

mod syntax_adapter;
pub(super) use syntax_adapter::GoAdapter;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod role_tests;

#[cfg(test)]
mod dispatch_tests;

#[cfg(test)]
mod scope_tests;
