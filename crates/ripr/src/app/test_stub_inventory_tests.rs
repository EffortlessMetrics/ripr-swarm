//! #8547: skip only guidance lookups that cannot return a predicate pointer.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn new(source: &str, before: &str, after: &str) -> Result<Self, String> {
        Self::new_at("src/lib.rs", source, before, after)
    }

    fn new_at(file: &str, source: &str, before: &str, after: &str) -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-stub-inventory-{}-{stamp}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", "[package]\nname = \"stub_inventory\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n")?;
        fixture.write(file, source)?;
        fixture.write(
            "change.patch",
            &format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -2 +2 @@\n-{before}\n+{after}\n"),
        )?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, source: &str) -> Result<(), String> {
        let path = self.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, source).map_err(|error| error.to_string())
    }

    fn finding(&self, family: &str) -> Result<Finding, String> {
        let output = crate::app::check_workspace(crate::app::CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.patch")),
            ..Default::default()
        })?;
        let findings = output.findings;
        findings
            .iter()
            .find(|finding| {
                finding.probe.family.as_str() == family && finding.class != ExposureClass::Exposed
            })
            .cloned()
            .ok_or_else(|| {
                format!("fixture produced no non-exposed {family} finding: {findings:?}")
            })
    }

    fn output(&self) -> Result<CheckOutput, String> {
        crate::app::check_workspace(crate::app::CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.patch")),
            ..Default::default()
        })
    }

    fn explicit(&self, family: &str) -> Result<TestStubResolution, String> {
        let selector = TestStubSelector::parse_at("src/lib.rs:2")?.with_kind(family)?;
        resolve_test_stub(&self.0, &RiprConfig::default(), &selector)
            .map_err(|error| format!("{error:?}"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct LookupCount(usize);

impl LookupCount {
    fn reset() -> Self {
        Self(INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.replace(0)))
    }

    fn get(&self) -> usize {
        INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.get())
    }
}

impl Drop for LookupCount {
    fn drop(&mut self) {
        INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.set(self.0));
    }
}

#[test]
fn nonboundary_route_and_explicit_command_share_classified_placement() -> Result<(), String> {
    for (source, before, after, family) in [
        (
            "pub fn amount(value: i32) -> i32 {\n    value + 1\n}\n",
            "    value + 2",
            "    value + 1",
            "return_value",
        ),
        (
            "pub fn rejected() -> Result<u32, E> {\n    Err(E::New)\n}\n#[derive(Debug, PartialEq)]\npub enum E { Old, New }\n",
            "    Err(E::Old)",
            "    Err(E::New)",
            "error_path",
        ),
    ] {
        let fixture = Fixture::new(source, before, after)?;
        let finding = fixture.finding(family)?;
        let calls = LookupCount::reset();
        let route = stub_route_for_finding(
            &fixture.0,
            &RiprConfig::default(),
            &finding,
            None,
            &mut None,
        )
        .ok_or("real non-predicate finding did not resolve")?;
        assert_eq!(
            calls.get(),
            1,
            "non-predicate route must share the classified placement lookup"
        );
        assert_eq!(route.finding_id, finding.id);
        assert!(
            matches!(route.decision, StubRouteDecision::Stub { ref file, line: 2, kind, .. }
            if file == "src/lib.rs" && kind == family),
            "{route:?}"
        );
        let explicit = fixture.explicit(family)?;
        assert_eq!(
            calls.get(),
            2,
            "explicit stub must independently obtain its class disclosure"
        );
        assert!(explicit.outcome.is_ok(), "{:?}", explicit.outcome);
        assert!(
            explicit.grip_class.is_some(),
            "explicit class disclosure was lost"
        );
        assert!(explicit.weak_oracle_guidance.is_none());
        assert_eq!(explicit.seam_line, 2);
        assert_eq!(
            std::fs::read_to_string(fixture.0.join("src/lib.rs"))
                .map_err(|error| error.to_string())?,
            source
        );
    }
    Ok(())
}

const BOUNDARY: &str = "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > 10 { price * 2 } else { price }\n}\n";
const WEAK_TEST: &str =
    "#[test]\nfn weak_at_boundary() {\n    assert!(stub_inventory::discount(10, 10) > 0);\n}\n";

#[test]
fn predicate_route_retains_existing_weak_test_guidance() -> Result<(), String> {
    let fixture = Fixture::new(
        BOUNDARY,
        "    if qty >= 10 { price * 2 } else { price }",
        "    if qty > 10 { price * 2 } else { price }",
    )?;
    fixture.write("tests/weak.rs", WEAK_TEST)?;
    let finding = fixture.finding("predicate")?;
    let calls = LookupCount::reset();
    let route = stub_route_for_finding(
        &fixture.0,
        &RiprConfig::default(),
        &finding,
        None,
        &mut None,
    )
    .ok_or("predicate finding did not resolve")?;
    assert_eq!(calls.get(), 1, "predicate lost its full evidence lookup");
    let StubRouteDecision::WeakOracle { guidance } = route.decision else {
        return Err(format!(
            "expected existing-test guidance, got {:?}",
            route.decision
        ));
    };
    assert!(guidance.contains(crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP));
    assert!(guidance.contains("weak_at_boundary"));
    assert!(guidance.contains("tests/weak.rs"));
    let explicit = fixture.explicit("predicate")?;
    assert_eq!(
        explicit.weak_oracle_guidance.as_deref(),
        Some(guidance.as_str())
    );
    Ok(())
}

/// #15996: `ripr check` runs both route lookups under what is left of its
/// time budget. With the lookup stopped, the stub's syntax still resolves
/// and the existing-test lookup reads as "no weak test", so the route must be
/// withheld, not printed as a stub `agent stub` would refuse; the repair
/// route names the spent budget.
#[test]
fn routes_are_withheld_when_the_check_budget_stopped_their_lookup() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
    use crate::app::navigation::{CheckRepairRoute, RepairRouteRefusal};
    let fixture = Fixture::new(
        BOUNDARY,
        "    if qty >= 10 { price * 2 } else { price }",
        "    if qty > 10 { price * 2 } else { price }",
    )?;
    fixture.write("tests/weak.rs", WEAK_TEST)?;
    let output = fixture.output()?;
    let config = RiprConfig::default();
    let finding = fixture.finding("predicate")?;

    let unstopped = check_stub_routes(&fixture.0, &config, &output, &mut None);
    assert!(
        matches!(
            unstopped.as_slice(),
            [StubRoute {
                decision: StubRouteDecision::WeakOracle { .. },
                ..
            }]
        ),
        "{unstopped:?}"
    );

    // The budget runs out when the existing-test lookup starts, after the
    // stub's syntax resolved. The hazard itself: the finding then reads as a
    // plain stub, the command `agent stub` refuses for the weak test above.
    DEADLINE_AT_INVENTORY_ENTRY_FACTS.with(|stop| stop.set(true));
    let unguarded = with_token(&AnalysisCancellationToken::new(), || {
        stub_route_for_finding(&fixture.0, &config, &finding, None, &mut None)
    });
    let stub_routes = with_token(&AnalysisCancellationToken::new(), || {
        check_stub_routes(&fixture.0, &config, &output, &mut None)
    });
    DEADLINE_AT_INVENTORY_ENTRY_FACTS.with(|stop| stop.set(false));
    assert!(
        matches!(
            unguarded,
            Some(StubRoute {
                decision: StubRouteDecision::Stub { .. },
                ..
            })
        ),
        "{unguarded:?}"
    );
    assert!(stub_routes.is_empty(), "{stub_routes:?}");

    let stopped = AnalysisCancellationToken::new();
    stopped.cancel(AnalysisAbortKind::DeadlineExceeded);
    let repair_route = with_token(&stopped, || {
        crate::app::task_first::check_repair_route(&fixture.0, &config, &output, &mut None)
    });
    assert!(
        matches!(
            repair_route,
            CheckRepairRoute::Refused(RepairRouteRefusal::LookupBudgetSpent)
        ),
        "{repair_route:?}"
    );
    Ok(())
}

#[test]
fn predicate_inventory_still_sees_a_second_stronger_test() -> Result<(), String> {
    let fixture = Fixture::new(
        BOUNDARY,
        "    if qty >= 10 { price * 2 } else { price }",
        "    if qty > 10 { price * 2 } else { price }",
    )?;
    fixture.write("tests/weak.rs", WEAK_TEST)?;
    // Keep the original diff finding while the explicit resolver sees another
    // test. Replacing the full lookup with that finding's facts would wrongly
    // retain the single-weak-observer guidance.
    let finding = fixture.finding("predicate")?;
    fixture.write("tests/strong.rs", "#[test]\nfn exact_at_boundary() {\n    assert_eq!(stub_inventory::discount(10, 10), 10);\n}\n")?;
    let calls = LookupCount::reset();
    let route = stub_route_for_finding(
        &fixture.0,
        &RiprConfig::default(),
        &finding,
        None,
        &mut None,
    )
    .ok_or("predicate finding did not resolve")?;
    assert_eq!(
        calls.get(),
        1,
        "predicate evidence must not be replaced by diff facts"
    );
    assert!(
        matches!(
            route.decision,
            StubRouteDecision::Stub {
                kind: "predicate",
                ..
            }
        ),
        "{route:?}"
    );
    let explicit = fixture.explicit("predicate")?;
    assert!(explicit.outcome.is_ok(), "{:?}", explicit.outcome);
    assert!(
        explicit.weak_oracle_guidance.is_none(),
        "second observer was omitted"
    );
    assert!(explicit.grip_class.is_some());
    Ok(())
}

#[test]
fn kinded_route_and_explicit_command_share_cross_language_refusal() -> Result<(), String> {
    let file = "src/ffi/bridge.rs";
    let fixture = Fixture::new_at(
        file,
        "pub fn discount(price: u32, qty: u32) -> u32 {\n    if qty > 10 { price * 2 } else { price }\n}\n",
        "    if qty >= 10 { price * 2 } else { price }",
        "    if qty > 10 { price * 2 } else { price }",
    )?;
    fixture.write(
        "src/lib.rs",
        "#[path = \"ffi/bridge.rs\"]\npub mod bridge;\n",
    )?;
    // SameTestFile resolves oracle visibility but supplies no direct/helper
    // Rust target context, so the classified resolver refuses CrossLanguage.
    fixture.write(
        "tests/bridge_test.rs",
        "#[test]\nfn companion_smoke() {\n    assert_eq!(1, 1);\n}\n",
    )?;
    let finding = fixture.finding("predicate")?;
    let selector = TestStubSelector::parse_at(&format!("{file}:2"))?.with_kind("predicate")?;
    let explicit = resolve_test_stub(&fixture.0, &RiprConfig::default(), &selector)
        .map_err(|error| format!("{error:?}"))?;
    assert!(
        matches!(explicit.outcome, Err(TestStubRefusal::CrossLanguage)),
        "fixture must reach the classified cross-language refusal: {explicit:?}"
    );

    let route = stub_route_for_finding(
        &fixture.0,
        &RiprConfig::default(),
        &finding,
        None,
        &mut None,
    )
    .ok_or("cross-language finding lost its route decision")?;
    assert!(
        matches!(
            route.decision,
            StubRouteDecision::Refused { ref reason }
                if reason == TestStubRefusal::CrossLanguage.reason()
        ),
        "printed route must share the explicit command's refusal: {route:?}"
    );
    Ok(())
}

/// #11358: exercise the real advice caller, not only the cache wrapper.
#[test]
fn predicate_route_reuses_complete_inventory_and_refreshes_test_edits() -> Result<(), String> {
    use crate::analysis::index_build_probe::observe;
    let fixture = Fixture::new(
        BOUNDARY,
        "    if qty >= 10 { price * 2 } else { price }",
        "    if qty > 10 { price * 2 } else { price }",
    )?;
    fixture.write("tests/weak.rs", WEAK_TEST)?;
    let finding = fixture.finding("predicate")?;
    let mut seams = None;
    let first = stub_route_for_finding(
        &fixture.0,
        &RiprConfig::default(),
        &finding,
        None,
        &mut seams,
    )
    .ok_or("predicate finding did not resolve")?;
    assert!(matches!(
        first.decision,
        StubRouteDecision::WeakOracle { .. }
    ));
    let (repeat, builds) = observe(|| {
        stub_route_for_finding(
            &fixture.0,
            &RiprConfig::default(),
            &finding,
            None,
            &mut seams,
        )
    });
    assert_eq!(
        builds, 0,
        "unchanged advice rebuilt the workspace inventory"
    );
    assert_eq!(repeat, Some(first));
    fixture.write("tests/strong.rs", "#[test]\nfn exact_at_boundary() {\n    assert_eq!(stub_inventory::discount(10, 10), 10);\n}\n")?;
    let (changed, builds) = observe(|| {
        stub_route_for_finding(
            &fixture.0,
            &RiprConfig::default(),
            &finding,
            None,
            &mut seams,
        )
    });
    assert!(builds > 0, "a new test must invalidate full evidence");
    let changed = changed.ok_or("changed predicate route disappeared")?;
    assert!(
        matches!(
            changed.decision,
            StubRouteDecision::Stub {
                kind: "predicate",
                ..
            }
        ),
        "{changed:?}"
    );
    let explicit = fixture.explicit("predicate")?;
    assert!(explicit.grip_class.is_some());
    assert!(explicit.weak_oracle_guidance.is_none());
    Ok(())
}
