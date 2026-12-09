#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::rust"))]
use super::*;

#[test]
fn recovery_command_keeps_offline_locked_scope_without_guessing_a_package() {
    for failure in [
        MetadataProbeFailure::Launch(std::io::ErrorKind::NotFound),
        MetadataProbeFailure::UnsuccessfulExit(Some(101)),
        MetadataProbeFailure::UnsuccessfulExit(None),
        MetadataProbeFailure::TimedOut,
        MetadataProbeFailure::OutputLimit,
        MetadataProbeFailure::InvalidJson,
        MetadataProbeFailure::Wait(std::io::ErrorKind::Other),
    ] {
        let action = recovery_step(failure);
        assert!(action.contains(MANUAL_METADATA), "{failure:?}: {action}");
        assert!(action.contains("same analysis root and environment"));
        assert!(!action.contains("zerocopy"));
        assert!(!action.contains("cargo fetch"));
        assert!(!action.contains("rustup install"));
    }
}

#[test]
fn capture_failure_and_refused_toolchain_do_not_borrow_dependency_advice() {
    for failure in [
        MetadataProbeFailure::CaptureCreate(std::io::ErrorKind::PermissionDenied),
        MetadataProbeFailure::CaptureInspect(std::io::ErrorKind::NotFound),
        MetadataProbeFailure::CaptureRead(std::io::ErrorKind::NotFound),
    ] {
        let action = recovery_step(failure);
        assert!(action.contains("temporary directory"));
        assert!(!action.contains(MANUAL_METADATA));
    }
    let action = recovery_step(MetadataProbeFailure::ToolchainPathPin);
    assert!(action.contains("trusted installed toolchain"));
    assert!(!action.contains(MANUAL_METADATA));
}
