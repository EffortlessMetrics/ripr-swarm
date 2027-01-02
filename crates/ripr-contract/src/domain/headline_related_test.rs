//! Row selection shared by the single-test diff projections.

use super::{
    Finding, LanguageId, OracleKind, OracleStrength, RelatedTest, RelatedTestMiss,
    python_headline_related_test,
};

impl RelatedTest {
    /// Identify this test in display evidence using the producer's exact test start.
    pub fn headline_observer_evidence(&self) -> String {
        format!(
            "related_test_observer: {}:{}",
            self.file.to_string_lossy().replace('\\', "/"),
            self.line
        )
    }

    fn uncertain_preview_relation<'a>(
        &self,
        finding: &Finding,
        mut uncertain: impl Iterator<Item = &'a str>,
    ) -> Option<&'a str> {
        if self.relation_reason.is_some()
            || !matches!(
                finding.language,
                Some(LanguageId::Python | LanguageId::TypeScript | LanguageId::JavaScript)
            )
        {
            return None;
        }
        uncertain.find_map(|value| {
            let (relation, name) = value.split_once(" (")?;
            if name.strip_suffix(')') == Some(self.name.as_str()) {
                return Some(relation);
            }
            if !matches!(finding.language, Some(LanguageId::Python)) {
                return None;
            }
            let (name, location) = name.split_once(") at ")?;
            let (file, line) = location.rsplit_once(':')?;
            (name == self.name
                && self.line == line.parse::<usize>().ok()?
                && self.file.to_string_lossy().replace('\\', "/") == file)
                .then_some(relation)
        })
    }

    fn headline_has_path<'a>(
        &self,
        finding: &Finding,
        uncertain: impl Iterator<Item = &'a str>,
    ) -> bool {
        // A missing relation is the legacy representation, including Python's
        // adapter. Its alignment and row grade can supply independent evidence.
        if self.miss == Some(RelatedTestMiss::NoCallPath)
            || self
                .uncertain_preview_relation(finding, uncertain)
                .is_some()
        {
            return false;
        }
        if self.relation_reason == Some(super::RelationReason::ImportPathAffinity)
            && matches!(
                finding.language,
                Some(LanguageId::TypeScript | LanguageId::JavaScript)
            )
        {
            // TS projects ImportedOwnerCall onto this broader relation. Its
            // row carries an assertion only after its owner-path check passes.
            return self.oracle.is_some();
        }
        self.relation_reason
            .is_none_or(|reason| reason.establishes_reach(finding.probe.owner.is_some()))
    }

    /// Order the remaining rows by the producer's miss, whether they carry a
    /// graded oracle, and its strength. Equal keys retain the producer order.
    pub(super) fn headline_rank(&self) -> (u8, bool, bool, u8) {
        let graded = !matches!(
            self.oracle_strength,
            OracleStrength::Unknown | OracleStrength::None
        );
        (
            self.observation_tier(),
            graded,
            self.miss.is_none(),
            self.oracle_strength.rank(),
        )
    }
}

impl Finding {
    pub(super) fn uncertain_relations(&self) -> impl Iterator<Item = &str> {
        self.evidence
            .iter()
            .filter_map(|line| line.strip_prefix("related_test_uncertain: "))
    }

    pub(super) fn headline_candidate(&self, row: &RelatedTest) -> bool {
        self.headline_candidate_in(row, self.uncertain_relations())
    }

    /// Keep uncertain or examined rows in the evidence table. Multiple such
    /// rows cannot single out a test whose assertion observes this change.
    pub(super) fn headline_candidate_in<'a>(
        &self,
        row: &RelatedTest,
        uncertain: impl Iterator<Item = &'a str>,
    ) -> bool {
        if !row.headline_has_path(self, uncertain) || !row.is_contributing() {
            return false;
        }
        if self.related_tests.len() == 1 {
            return true;
        }
        // A Perl miss is evidence only (RIPR-SPEC-0224, #5510): the packet
        // facts behind it never reach a projected decision, so it cannot
        // remove a row here either.
        let unconfirmed = !self.perl_miss_is_evidence_only()
            && matches!(
                row.miss,
                Some(
                    RelatedTestMiss::ObservationUnconfirmed
                        | RelatedTestMiss::AssertionNotObserving
                        | RelatedTestMiss::AssertionAdmissionUnproven
                        | RelatedTestMiss::AssertionInert
                        | RelatedTestMiss::AssertionNotCredited
                )
            );
        let ungraded = row.oracle_kind == OracleKind::Unknown
            && matches!(
                row.oracle_strength,
                OracleStrength::Unknown | OracleStrength::None
            );
        !unconfirmed && !ungraded
    }

    /// Perl rows keep their recorded miss out of display selection; only the
    /// observation tier that every picker shares still reads it (#14483).
    pub(super) fn perl_miss_is_evidence_only(&self) -> bool {
        matches!(self.language, Some(LanguageId::Perl))
    }

    /// The display rank of one row of this finding. A Perl row's miss does
    /// not order it ([`Self::perl_miss_is_evidence_only`]).
    pub(super) fn headline_row_rank(&self, row: &RelatedTest) -> (u8, bool, bool, u8) {
        let (tier, graded, no_miss, strength) = row.headline_rank();
        (
            tier,
            graded,
            no_miss || self.perl_miss_is_evidence_only(),
            strength,
        )
    }

    /// Explain abstention without treating every matched row as retained.
    pub fn missing_related_test_headline(&self) -> String {
        // #15320: the exact pin exists; what is unknown is the arm selection.
        if self.static_limit_kind == Some(super::StaticLimitKind::RustComputedArmInput)
            && self.exact_owner_pin().is_some()
        {
            return format!(
                "A related test already asserts an exact value on the owner ({} matched); which arm its inputs select is not established.",
                self.related_tests_total()
            );
        }
        let only_location_matches = !self.related_tests.is_empty()
            && self.related_tests.iter().all(|row| {
                matches!(
                    row.uncertain_preview_relation(self, self.uncertain_relations()),
                    Some(
                        "same_stem"
                            | "test_name_similarity"
                            | "fixture_name"
                            | "same_file_proximity"
                            | "describe_name"
                            | "test_name"
                    )
                ) || row.relation_reason.is_some_and(|reason| {
                    reason.is_proximity_only() || reason == super::RelationReason::OwnerNamedTest
                })
            });
        // #12907: plain words; the count is every matched row, before the
        // display window drops any.
        // #17145: an exposed class comes from aggregate related-test evidence,
        // so claiming that no discriminating test exists would contradict the
        // verdict printed beside it. Say only what is true on every path: the
        // verdict rests on related-test evidence, but the retained rows do not
        // say which test observes the change.
        if self.class == super::ExposureClass::Exposed {
            let rows = if only_location_matches {
                "the retained rows are only name or file matches"
            } else {
                "the retained rows do not say which test observes the change"
            };
            return format!(
                "Observing test not singled out: the exposed verdict rests on related-test evidence, but {rows} ({} matched).",
                self.related_tests_total()
            );
        }
        let detail = if only_location_matches {
            "related tests match it only by name or file, with no established call path"
        } else {
            "no related test is seen observing the changed behavior"
        };
        format!(
            "ripr found no test that checks this change: {detail} ({} matched).",
            self.related_tests_total()
        )
    }

    /// Resolve a producer-supplied location to one retained test. An ambiguous
    /// location, an examined-only row or a contradictory miss cannot confirm it.
    fn observer_at(&self, reference: &str) -> Option<&RelatedTest> {
        let (file, line) = reference.rsplit_once(':')?;
        let line = line.parse::<usize>().ok()?;
        let mut rows = self.related_tests.iter().filter(|row| {
            row.line == line && row.file.to_string_lossy().replace('\\', "/") == file
        });
        let row = rows.next()?;
        (rows.next().is_none()
            && row.is_contributing()
            && row.miss.is_none()
            && row.headline_has_path(self, self.uncertain_relations()))
        .then_some(row)
    }

    pub(super) fn has_headline_observer_evidence(&self) -> bool {
        self.evidence.iter().any(|line| {
            line.starts_with("related_test_observer: ")
                || line.starts_with("related_test_observer_missing: ")
        })
    }

    pub(super) fn headline_observers(&self) -> Vec<&RelatedTest> {
        self.evidence
            .iter()
            .filter_map(|line| line.strip_prefix("related_test_observer: "))
            .filter_map(|reference| self.observer_at(reference))
            .collect()
    }

    /// Representative related test for diff displays. The packet can still
    /// list examined and location-only rows when none can supply a headline.
    pub fn headline_related_test(&self) -> Option<&RelatedTest> {
        if matches!(
            self.language,
            Some(LanguageId::TypeScript | LanguageId::JavaScript)
        ) {
            return super::typescript_preview_related_test::typescript_headline_related_test(self);
        }
        python_headline_related_test(self)
    }
}
