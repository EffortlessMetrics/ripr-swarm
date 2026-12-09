#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::{SECONDARY_PASS, SecondaryPassGuard, repeats_earlier_warning};

fn held() -> bool {
    SECONDARY_PASS.with(std::cell::Cell::get)
}

#[test]
fn secondary_pass_with_no_earlier_warning_still_reports_first_corruption() {
    assert!(!repeats_earlier_warning(true, false));
    // Control: the primary pass never skips, before or after a warning.
    assert!(!repeats_earlier_warning(false, false));
}

#[test]
fn secondary_pass_skips_only_a_repeat_of_an_earlier_warning() {
    assert!(repeats_earlier_warning(true, true));
    assert!(!repeats_earlier_warning(false, true));
}

#[test]
fn guard_restores_state_on_drop_nesting_and_early_return() {
    assert!(!held());
    {
        let _outer = SecondaryPassGuard::enter();
        assert!(held());
        {
            let _inner = SecondaryPassGuard::enter();
            assert!(held());
        }
        // The inner drop restores the outer's state, not "off".
        assert!(held());
    }
    assert!(!held());
    // An early return through `?` drops the guard.
    fn early() -> Result<(), String> {
        let _guard = SecondaryPassGuard::enter();
        Err("stop".to_string())?;
        Ok(())
    }
    assert!(early().is_err());
    assert!(!held());
}
