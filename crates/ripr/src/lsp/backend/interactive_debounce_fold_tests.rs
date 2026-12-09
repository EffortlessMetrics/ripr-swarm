#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
//! Fold overlapping interactive refresh triggers into one debounce window (#8528).
//!
//! Counts scheduler requests, not wall-clock: a burst of `didOpen` handlers
//! that all slept 200ms used to issue one request each. Folded triggers
//! return before `refresh_scheduler.request`; the window owner reads the
//! latest workspace revision after waking.
//!
//! The window owner also reads the session configuration after waking, so a
//! `workspace/configuration` answer committed during the debounce is the
//! configuration the scheduler request carries (#16982), and it re-reads the
//! workspace root, so a root that changed during the debounce is the root the
//! request names alongside the late-sampled authority epoch (#17025).

use super::{Backend, INTERACTIVE_REFRESH_DEBOUNCE};
use crate::config::LspDiagnosticProfile;
use crate::lsp::refresh_scheduler::{RefreshReason, RefreshScope};
use crate::lsp::state::WorkspaceRootAuthority;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use tower_lsp_server::LspService;

const OVERLAPPING_INTERACTIVE_TRIGGERS: u64 = 8;

async fn interactive_did_open(backend: &Backend, completed: &AtomicU64) {
    backend.advance_workspace_revision();
    backend
        .refresh_diagnostics(RefreshScope::Interactive, RefreshReason::DidOpen)
        .await;
    completed.fetch_add(1, Ordering::Release);
}

async fn overlapping_opens(backend: &Backend, completed: &AtomicU64) {
    tokio::join!(
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
        interactive_did_open(backend, completed),
    );
}

#[test]
fn overlapping_interactive_triggers_issue_one_scheduler_request_at_the_latest_revision()
-> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        drop(socket);
        let backend = service.inner();
        backend.initialize_test_workspace_root();

        let completed = AtomicU64::new(0);
        let mut burst = pin!(overlapping_opens(backend, &completed));
        let mut folded = pin!(async {
            for _ in 0..10_000 {
                if completed.load(Ordering::Acquire) >= OVERLAPPING_INTERACTIVE_TRIGGERS - 1 {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
            Err(
                "folded didOpen handlers never returned while the debounce window was open"
                    .to_string(),
            )
        });
        tokio::select! {
            result = &mut folded => result?,
            () = &mut burst => {
                return Err(
                    "all interactive refreshes finished before the debounce window closed"
                        .to_string(),
                );
            }
        }

        let requests_before_wakeup = backend.refresh_telemetry_for_test().did_open_requests;
        if requests_before_wakeup != 0 {
            return Err(format!(
                "folded triggers must not reach the scheduler before the window owner wakes: did_open_requests={requests_before_wakeup}"
            ));
        }
        if backend.last_requested_workspace_revision_for_test() != 0 {
            return Err(
                "folded triggers must not sample a workspace revision before wakeup".to_string(),
            );
        }

        tokio::time::advance(INTERACTIVE_REFRESH_DEBOUNCE).await;

        let mut saw_request = pin!(async {
            for _ in 0..10_000 {
                if backend.refresh_telemetry_for_test().did_open_requests >= 1 {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
            Err(format!(
                "window owner never reached the scheduler after wakeup; did_open_requests={}",
                backend.refresh_telemetry_for_test().did_open_requests
            ))
        });
        tokio::select! {
            result = &mut saw_request => result?,
            () = &mut burst => {}
        }

        let telemetry = backend.refresh_telemetry_for_test();
        if telemetry.did_open_requests != 1 {
            return Err(format!(
                "overlapping didOpen handlers must issue one scheduler request, got {}",
                telemetry.did_open_requests
            ));
        }
        let revision = backend.last_requested_workspace_revision_for_test();
        if revision != OVERLAPPING_INTERACTIVE_TRIGGERS {
            return Err(format!(
                "window owner must request the latest folded workspace revision {OVERLAPPING_INTERACTIVE_TRIGGERS}, got {revision}"
            ));
        }
        // Cancel the window owner's refresh, then wait behind it on the single
        // analysis thread, so no analysis work (or child process it started) is
        // still running when this process exits (#12221).
        backend.refresh_scheduler.stop();
        backend
            .refresh_scheduler
            .analysis_thread()
            .run(|| ())
            .await?;
        Ok(())
    })
}

#[test]
fn configuration_committed_during_the_debounce_reaches_the_scheduler_request() -> Result<(), String>
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        drop(socket);
        let backend = service.inner();
        backend.initialize_test_workspace_root();

        let initial = backend
            .analysis_config()
            .ok_or("missing initial analysis config")?;
        if initial.diagnostic_profile != LspDiagnosticProfile::Actionable {
            return Err(format!(
                "fixture must start from the actionable profile, got {:?}",
                initial.diagnostic_profile
            ));
        }
        let pulled = initial.with_pulled_options(Some(&serde_json::json!({
            "diagnosticProfile": "full"
        })));
        if pulled.diagnostic_profile != LspDiagnosticProfile::Full {
            return Err("fixture: pulled layer did not select the full profile".to_string());
        }

        let completed = AtomicU64::new(0);
        let mut open = pin!(interactive_did_open(backend, &completed));
        let mut window_opened = pin!(async {
            for _ in 0..10_000 {
                if backend
                    .interactive_debounce_window_open
                    .load(Ordering::Acquire)
                {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
            Err("didOpen refresh never entered the debounce window".to_string())
        });
        tokio::select! {
            result = &mut window_opened => result?,
            () = &mut open => {
                return Err(
                    "didOpen refresh finished before its debounce window opened".to_string(),
                );
            }
        }
        if backend.refresh_telemetry_for_test().did_open_requests != 0 {
            return Err("didOpen reached the scheduler before the debounce elapsed".to_string());
        }

        // A pulled `workspace/configuration` answer commits while the
        // didOpen handler is parked in the debounce.
        backend.set_analysis_config(pulled);
        tokio::time::advance(INTERACTIVE_REFRESH_DEBOUNCE).await;

        let mut saw_request = pin!(async {
            for _ in 0..10_000 {
                if backend.refresh_telemetry_for_test().did_open_requests >= 1 {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
            Err("didOpen never reached the scheduler after the debounce".to_string())
        });
        tokio::select! {
            result = &mut saw_request => result?,
            () = &mut open => {}
        }

        let did_open_requests = backend.refresh_telemetry_for_test().did_open_requests;
        if did_open_requests != 1 {
            return Err(format!(
                "expected one didOpen scheduler request, got {did_open_requests}"
            ));
        }
        let requested = backend
            .last_requested_config_for_test()
            .ok_or("didOpen scheduler request recorded no configuration")?;
        if requested.diagnostic_profile != LspDiagnosticProfile::Full {
            return Err(format!(
                "didOpen request must carry the configuration committed during its debounce \
                 (full), but submitted the stale {:?} profile",
                requested.diagnostic_profile
            ));
        }
        backend.refresh_scheduler.stop();
        backend
            .refresh_scheduler
            .analysis_thread()
            .run(|| ())
            .await?;
        Ok(())
    })
}

#[test]
fn root_reselected_during_the_debounce_reaches_the_scheduler_request() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let root_a = PathBuf::from("root-a");
        let root_b = PathBuf::from("root-b");
        let (service, socket) = LspService::new(|client| Backend::new(client, root_a.clone()));
        drop(socket);
        let backend = service.inner();
        backend.initialize_test_workspace_root();

        let completed = AtomicU64::new(0);
        let mut open = pin!(interactive_did_open(backend, &completed));
        let mut window_opened = pin!(async {
            for _ in 0..10_000 {
                if backend
                    .interactive_debounce_window_open
                    .load(Ordering::Acquire)
                {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
            Err("didOpen refresh never entered the debounce window".to_string())
        });
        tokio::select! {
            result = &mut window_opened => result?,
            () = &mut open => {
                return Err(
                    "didOpen refresh finished before its debounce window opened".to_string(),
                );
            }
        }

        // A -> unavailable -> B while the didOpen handler is parked. The
        // parked future is not polled during the transitions, so it resumes
        // only after both have committed. The second step is an initial
        // selection (None -> Some) and lands directly in an analysable state.
        let epoch_before = backend.workspace_root_epoch_for_test();
        backend
            .apply_workspace_root_authority(WorkspaceRootAuthority::unavailable(
                "workspace folder removed",
            ))
            .await;
        backend
            .apply_workspace_root_authority(WorkspaceRootAuthority::selected(root_b.clone()))
            .await;
        let epoch_b = backend.workspace_root_epoch_for_test();
        if epoch_b != epoch_before + 2 {
            return Err(format!(
                "fixture: expected two committed root transitions, epoch {epoch_before} -> {epoch_b}"
            ));
        }
        let authority = backend.workspace_root_authority();
        if authority.effective_root.as_ref() != Some(&root_b) || !authority.allows_analysis() {
            return Err(format!(
                "fixture: root B must be selected and analysable, got {authority:?}"
            ));
        }

        tokio::time::advance(INTERACTIVE_REFRESH_DEBOUNCE).await;
        let mut saw_request = pin!(async {
            for _ in 0..10_000 {
                if backend.refresh_telemetry_for_test().did_open_requests >= 1 {
                    return Ok(());
                }
                tokio::task::yield_now().await;
            }
            Err("didOpen never reached the scheduler after the debounce".to_string())
        });
        tokio::select! {
            result = &mut saw_request => result?,
            () = &mut open => {}
        }

        let (requested_root, requested_epoch) = backend
            .last_requested_root_for_test()
            .ok_or("didOpen scheduler request recorded no root")?;
        if requested_epoch != epoch_b {
            return Err(format!(
                "didOpen request must carry the current authority epoch {epoch_b}, got {requested_epoch}"
            ));
        }
        if requested_root != root_b {
            return Err(format!(
                "didOpen request paired the authority epoch of {} with the pre-debounce root {}",
                root_b.display(),
                requested_root.display()
            ));
        }
        backend.refresh_scheduler.stop();
        backend
            .refresh_scheduler
            .analysis_thread()
            .run(|| ())
            .await?;
        Ok(())
    })
}
