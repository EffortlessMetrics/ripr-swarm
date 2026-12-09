use super::parser;

pub(crate) struct GoAdapter<'a>(pub(crate) Option<&'a crate::config::GoBuildContext>);

impl GoAdapter<'_> {
    pub(super) fn parse(source: String, cancelled: impl Fn() -> bool) -> parser::Outcome {
        parser::parse(&source, cancelled)
    }
}

// Retain the owned-source parser contract alongside the bounded file-header projection.
const _: fn(String, fn() -> bool) -> parser::Outcome = GoAdapter::parse;
