//! A related assertion that still pins the old raised type after a raised-type
//! replacement (#13622).
//!
//! The Python analyzer records the fact as advisory finding evidence. It never
//! changes the exposure class: a pre-existing `pytest.raises(Old, ...)` does
//! notice `raise Old(...)` -> `raise New(...)`, because it fails on the edit
//! (RIPR-SPEC-0238 example 14). The gap-bound repair closure
//! (RIPR-SPEC-0310) reads the fact back, so a test written during the repair
//! that fails against the new raise is not reported as closing the gap.
//!
//! The evidence line is the single wire form; [`StaleRaisedTypePin::parse`]
//! accepts exactly what [`StaleRaisedTypePin::evidence_line`] writes.

/// Evidence-line prefix of the fact.
pub(crate) const STALE_RAISED_TYPE_PIN_PREFIX: &str = "stale_raised_type_pin: ";

const PINS_OLD: &str = "` pins the old raised type `";
const NOW_RAISES: &str = "`; the changed raise now raises `";

/// One related assertion that expects `old_type` exactly while the changed
/// line now raises `new_type`, which is neither `old_type` nor a statically
/// known subclass of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StaleRaisedTypePin {
    /// The assertion source text, for example `pytest.raises(ValueError, match="m")`.
    pub(crate) assertion: String,
    pub(crate) old_type: String,
    pub(crate) new_type: String,
    /// The related test that carries the assertion.
    pub(crate) test: String,
}

impl StaleRaisedTypePin {
    /// The finding evidence line for this fact.
    #[cfg(any(test, feature = "lang-python"))]
    pub(crate) fn evidence_line(&self) -> String {
        format!(
            "{STALE_RAISED_TYPE_PIN_PREFIX}`{}{PINS_OLD}{}{NOW_RAISES}{}` ({})",
            self.assertion, self.old_type, self.new_type, self.test
        )
    }

    /// Reads one evidence line back; `None` for any other line or shape.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let rest = line.strip_prefix(STALE_RAISED_TYPE_PIN_PREFIX)?;
        let (rest, test) = rest.strip_suffix(')')?.rsplit_once("` (")?;
        let (rest, new_type) = rest.rsplit_once(NOW_RAISES)?;
        let (assertion, old_type) = rest.rsplit_once(PINS_OLD)?;
        let assertion = assertion.strip_prefix('`')?;
        let identifier = |text: &str| {
            !text.is_empty()
                && !text.starts_with(|ch: char| ch.is_ascii_digit())
                && text
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        };
        (identifier(old_type)
            && identifier(new_type)
            && old_type != new_type
            && identifier(test)
            && !assertion.trim().is_empty())
        .then(|| Self {
            assertion: assertion.to_string(),
            old_type: old_type.to_string(),
            new_type: new_type.to_string(),
            test: test.to_string(),
        })
    }
}

#[cfg(test)]
mod tests;
