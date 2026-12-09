#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::reveal"))]
use super::super::self_computed_cap;
use super::*;

#[test]
fn self_computed_cap_matches_every_literal_case() {
    for self_computed in [false, true] {
        for strength in STRENGTHS {
            assert_eq!(
                self_computed_cap(strength.clone(), self_computed),
                expected_cap(strength, self_computed),
                "strength={strength:?}, self_computed={self_computed}",
            );
        }
    }
}

/// This wrong implementation is admitted by the original upper-bound and
/// monotonicity properties. The exact contract must distinguish it.
#[test]
fn self_computed_none_mutant_passes_rank_laws_but_fails_exact_contract() {
    let wrong_cap = |strength: OracleStrength, self_computed| {
        if self_computed {
            OracleStrength::None
        } else {
            strength
        }
    };
    for self_computed in [false, true] {
        for strength in STRENGTHS {
            let capped = wrong_cap(strength.clone(), self_computed);
            assert!(capped.rank() <= strength.rank());
            if self_computed {
                assert!(capped.rank() <= OracleStrength::Weak.rank());
            } else {
                assert_eq!(capped.rank(), strength.rank());
            }
            for other in STRENGTHS {
                if strength.rank() <= other.rank() {
                    assert!(capped.rank() <= wrong_cap(other.clone(), self_computed).rank());
                }
            }
        }
    }

    assert_eq!(
        expected_cap(&OracleStrength::Strong, true),
        OracleStrength::Weak
    );
    assert_ne!(
        wrong_cap(OracleStrength::Strong, true),
        expected_cap(&OracleStrength::Strong, true),
    );
}
