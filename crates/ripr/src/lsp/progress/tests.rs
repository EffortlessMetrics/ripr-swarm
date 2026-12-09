#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::super::config::LspAnalysisConfig;
use super::super::input_identity::LspAnalysisInputIdentity;
use super::super::refresh_scheduler::{RefreshReason, RefreshScope};
use super::*;
use crate::analysis::cancellation::AnalysisCancellationToken;
use std::path::PathBuf;
use tower_lsp_server::jsonrpc::Result as LspResult;
use tower_lsp_server::ls_types::{InitializeParams, InitializeResult};
use tower_lsp_server::{LanguageServer, LspService};

struct ClientOnly(Client);

impl LanguageServer for ClientOnly {
    async fn initialize(&self, _: InitializeParams) -> LspResult<InitializeResult> {
        Ok(InitializeResult::default())
    }

    async fn shutdown(&self) -> LspResult<()> {
        Ok(())
    }
}

fn test_client() -> Client {
    let (service, _socket) = LspService::new(ClientOnly);
    service.inner().0.clone()
}

fn tracker_with_recorder() -> (Arc<AnalysisProgressTracker>, Arc<RecordingSink>) {
    let tracker = Arc::new(AnalysisProgressTracker::new(test_client()));
    let sink = Arc::new(RecordingSink::default());
    tracker.install_recorder(Arc::clone(&sink));
    (tracker, sink)
}

fn test_request(generation: u64) -> RefreshRequest {
    let root = PathBuf::from("/workspace");
    let config = LspAnalysisConfig::default();
    RefreshRequest {
        generation,
        authority_epoch: 0,
        input_identity: LspAnalysisInputIdentity::from_refresh_inputs(
            root.clone(),
            generation,
            &config,
        ),
        git_inputs: crate::lsp::git_inputs::ResolvedGitInputs::resolve(
            &root,
            config.base_ref.as_deref(),
            None,
        ),
        root,
        config,
        workspace_revision: generation,
        scope: RefreshScope::Interactive,
        reason: RefreshReason::DidSave,
        cancellation: AnalysisCancellationToken::new(),
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))
}

#[test]
fn success_run_begins_analyzing_and_ends_complete_exactly_once() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        tracker.report_publishing(1).await;
        tracker.end(1, AnalysisProgressEnd::Complete).await;
        tracker.end(1, AnalysisProgressEnd::Complete).await;

        let events = sink.events();
        let expected = vec![
            ProgressEvent::Create {
                token: "ripr-analysis-1".to_string(),
            },
            ProgressEvent::Begin {
                token: "ripr-analysis-1".to_string(),
                title: "ripr analysis".to_string(),
                message: "analyzing workspace (did_save)".to_string(),
            },
            ProgressEvent::Report {
                token: "ripr-analysis-1".to_string(),
                message: "publishing diagnostics".to_string(),
            },
            ProgressEvent::End {
                token: "ripr-analysis-1".to_string(),
                message: "analysis complete".to_string(),
            },
        ];
        if events != expected {
            return Err(format!("unexpected event sequence: {events:?}"));
        }
        Ok(())
    })
}

#[test]
fn queued_request_transitions_to_analyzing_on_the_same_token() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        let request = test_request(2);
        tracker.begin(&request, AnalysisProgressPhase::Queued).await;
        tracker.transition_to_analyzing(2).await;
        tracker.end(2, AnalysisProgressEnd::Limited).await;

        let events = sink.events();
        let token = "ripr-analysis-2".to_string();
        let expected = vec![
            ProgressEvent::Create {
                token: token.clone(),
            },
            ProgressEvent::Begin {
                token: token.clone(),
                title: "ripr analysis".to_string(),
                message: "queued; waiting for the active analysis (did_save)".to_string(),
            },
            ProgressEvent::Report {
                token: token.clone(),
                message: "analyzing workspace".to_string(),
            },
            ProgressEvent::End {
                token: token.clone(),
                message: "analysis completed with limited evidence".to_string(),
            },
        ];
        if events != expected {
            return Err(format!("queued lifecycle drifted: {events:?}"));
        }
        Ok(())
    })
}

/// Real create/send suspension points, rather than manually inserting
/// an unstarted record, expose late success and begin/end races.
struct HeldProgressSink {
    recorder: Arc<RecordingSink>,
    hold_begin: bool,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl ProgressSink for HeldProgressSink {
    fn create(&self, token: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.recorder.create(token).await?;
            if !self.hold_begin {
                self.entered.notify_one();
                self.release.notified().await;
            }
            Ok(())
        })
    }

    fn notify(&self, token: String, value: ProgressNotificationValue) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if self.hold_begin && matches!(value, ProgressNotificationValue::Begin { .. }) {
                self.entered.notify_one();
                self.release.notified().await;
            }
            self.recorder.notify(token, value).await;
        })
    }
}

#[test]
fn late_create_success_never_revives_terminated_tokens() -> Result<(), String> {
    runtime()?.block_on(async {
        for terminal in ["end", "end_queued", "end_all"] {
            let (tracker, recorder) = tracker_with_recorder();
            let sink = Arc::new(HeldProgressSink {
                recorder: Arc::clone(&recorder),
                hold_begin: false,
                entered: tokio::sync::Notify::new(),
                release: tokio::sync::Notify::new(),
            });
            tracker.install_test_sink(sink.clone());
            let announcing = Arc::clone(&tracker);
            let announce = tokio::spawn(async move {
                announcing
                    .begin(&test_request(7), AnalysisProgressPhase::Queued)
                    .await;
            });
            sink.entered.notified().await;
            match terminal {
                "end" => tracker.end(7, AnalysisProgressEnd::Cancelled).await,
                "end_queued" => tracker.end_queued(AnalysisProgressEnd::Superseded).await,
                _ => tracker.end_all(AnalysisProgressEnd::Cancelled).await,
            }
            sink.release.notify_one();
            announce
                .await
                .map_err(|error| format!("announce task failed: {error}"))?;
            if recorder.events()
                != [ProgressEvent::Create {
                    token: progress_token(7),
                }]
            {
                return Err(format!(
                    "{terminal}: late create revived terminated token: {:?}",
                    recorder.events()
                ));
            }
        }
        Ok(())
    })
}

#[test]
fn termination_during_begin_send_ends_the_started_token_exactly_once() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, recorder) = tracker_with_recorder();
        let sink = Arc::new(HeldProgressSink {
            recorder: Arc::clone(&recorder),
            hold_begin: true,
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        tracker.install_test_sink(sink.clone());
        let announcing = Arc::clone(&tracker);
        let announce = tokio::spawn(async move {
            announcing
                .begin(&test_request(8), AnalysisProgressPhase::Analyzing)
                .await;
        });
        sink.entered.notified().await;
        let ending = Arc::clone(&tracker);
        let end = tokio::spawn(async move {
            ending.end_all(AnalysisProgressEnd::Cancelled).await;
            ending.end(8, AnalysisProgressEnd::Cancelled).await;
        });
        // Poll the competing termination while begin is still held.
        tokio::task::yield_now().await;
        sink.release.notify_one();
        announce
            .await
            .map_err(|error| format!("announce task failed: {error}"))?;
        end.await
            .map_err(|error| format!("end task failed: {error}"))?;
        let events = recorder.events();
        if !matches!(events.as_slice(), [
            ProgressEvent::Create { token: create },
            ProgressEvent::Begin { token: begin, .. },
            ProgressEvent::End { token: end, .. },
        ] if create == &progress_token(8) && begin == create && end == create)
        {
            return Err(format!(
                "begin/end must stay ordered and end exactly once: {events:?}"
            ));
        }
        Ok(())
    })
}

// Owner-level cancellation control: no refresh/scheduler or total drain
// latency claim. Runtime teardown owns any task left by the outer budget.
fn terminal_cancellation_preserves_custody(terminal: &str) -> Result<(), String> {
    use std::future::Future;

    fn events_for(sink: &RecordingSink, generation: u64) -> Vec<ProgressEvent> {
        let expected = progress_token(generation);
        sink.events()
            .into_iter()
            .filter(|event| match event {
                ProgressEvent::Create { token }
                | ProgressEvent::Begin { token, .. }
                | ProgressEvent::Report { token, .. }
                | ProgressEvent::End { token, .. } => token == &expected,
            })
            .collect()
    }

    runtime()?.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let (tracker, recorder) = tracker_with_recorder();
            let phase = if terminal == "end_queued" {
                AnalysisProgressPhase::Queued
            } else {
                AnalysisProgressPhase::Analyzing
            };
            let generations: &[u64] = if terminal == "end" { &[41] } else { &[41, 42] };
            // The later registry entry must also survive cancellation of
            // a drain waiting at its first held token. Start it before
            // installing the suspended-Begin sink.
            if terminal != "end" {
                tracker.begin(&test_request(42), phase).await;
            }
            let sink = Arc::new(HeldProgressSink {
                recorder: Arc::clone(&recorder),
                hold_begin: true,
                entered: tokio::sync::Notify::new(),
                release: tokio::sync::Notify::new(),
            });
            tracker.install_test_sink(sink.clone());
            let announcing = Arc::clone(&tracker);
            let announce = tokio::spawn(async move {
                announcing.begin(&test_request(41), phase).await;
            });
            sink.entered.notified().await;
            if events_for(&recorder, 41) != [ProgressEvent::Create { token: progress_token(41) }] {
                return Err(format!("SETUP: Begin was not held: {:?}", recorder.events()));
            }

            // Poll the actual terminal owner exactly to its waiting point.
            // Dropping this future models cancellation of its awaiting caller.
            let mut ending = Box::pin(async {
                match terminal {
                    "end" => tracker.end(41, AnalysisProgressEnd::Cancelled).await,
                    "end_queued" => tracker.end_queued(AnalysisProgressEnd::Cancelled).await,
                    _ => tracker.end_all(AnalysisProgressEnd::Cancelled).await,
                }
            });
            let pending = std::future::poll_fn(|cx| {
                std::task::Poll::Ready(ending.as_mut().poll(cx).is_pending())
            }).await;
            drop(ending);
            if !pending {
                return Err(format!("SETUP: {terminal} did not reach its held-Begin wait"));
            }
            sink.release.notify_one();
            announce.await.map_err(|error| format!("announce failed: {error}"))?;
            // A cancellation-safe owner may already arrange terminal
            // delivery itself; only require the released Begin here.
            if !matches!(events_for(&recorder, 41).as_slice(), [
                ProgressEvent::Create { token: create },
                ProgressEvent::Begin { token: begin, .. },
                ..
            ] if create == &progress_token(41) && begin == create) {
                return Err(format!("SETUP: released Begin did not complete: {:?}", recorder.events()));
            }

            // Retry the same owner, then both guard-like and whole-tracker
            // cleanup. Neither absent custody nor a duplicate End may pass.
            match terminal {
                "end" => tracker.end(41, AnalysisProgressEnd::Cancelled).await,
                "end_queued" => tracker.end_queued(AnalysisProgressEnd::Cancelled).await,
                _ => tracker.end_all(AnalysisProgressEnd::Cancelled).await,
            }
            // A retained cleanup task may deliver End independently of
            // the retried caller. Observe that delivery before challenging
            // repeated cleanup; do not depend on which task runs first.
            for generation in generations {
                tokio::time::timeout(std::time::Duration::from_millis(200), async {
                    loop {
                        if recorder.events().iter().any(|event| matches!(event,
                            ProgressEvent::End { token, .. } if token == &progress_token(*generation)
                        )) {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                }).await.map_err(|_elapsed| format!(
                    "{terminal}: canceled terminal owner lost generation {generation}; no End after retry: {:?}",
                    recorder.events()
                ))?;
            }
            tracker.end(41, AnalysisProgressEnd::Cancelled).await;
            tracker.end_all(AnalysisProgressEnd::Cancelled).await;
            for generation in generations {
                let events = events_for(&recorder, *generation);
                if !matches!(events.as_slice(), [
                    ProgressEvent::Create { token: create },
                    ProgressEvent::Begin { token: begin, .. },
                    ProgressEvent::End { token: end, .. },
                ] if create == &progress_token(*generation) && begin == create && end == create) {
                    return Err(format!("{terminal}: canceled terminal owner lost custody or duplicated End: {events:?}"));
                }
            }
            Ok(())
        }).await.map_err(|_elapsed| "terminal cancellation exchange exceeded 5 seconds".to_string())?
    })
}

#[test]
fn terminal_cancellation_end_retains_retry_custody() -> Result<(), String> {
    terminal_cancellation_preserves_custody("end")
}

#[test]
fn terminal_cancellation_queued_drain_retains_retry_custody() -> Result<(), String> {
    terminal_cancellation_preserves_custody("end_queued")
}

#[test]
fn terminal_cancellation_all_drain_retains_retry_custody() -> Result<(), String> {
    terminal_cancellation_preserves_custody("end_all")
}

#[test]
fn terminal_cancellation_after_end_delivery_does_not_duplicate() -> Result<(), String> {
    use std::future::Future;

    struct DeliveredEndSink {
        recorder: Arc<RecordingSink>,
        entered: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }
    impl ProgressSink for DeliveredEndSink {
        fn create(&self, token: String) -> BoxFuture<'_, Result<(), String>> {
            self.recorder.create(token)
        }
        fn notify(&self, token: String, value: ProgressNotificationValue) -> BoxFuture<'_, ()> {
            Box::pin(async move {
                let is_end = matches!(value, ProgressNotificationValue::End { .. });
                self.recorder.notify(token, value).await;
                if is_end {
                    self.entered.notify_one();
                    self.release.notified().await;
                }
            })
        }
    }
    runtime()?.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            for terminal in ["end", "end_queued", "end_all"] {
                let (tracker, recorder) = tracker_with_recorder();
                let sink = Arc::new(DeliveredEndSink {
                    recorder: Arc::clone(&recorder),
                    entered: tokio::sync::Notify::new(),
                    release: tokio::sync::Notify::new(),
                });
                tracker.install_test_sink(sink.clone());
                tracker.begin(&test_request(51), AnalysisProgressPhase::Queued).await;
                let mut ending = Box::pin(async {
                    match terminal {
                        "end" => tracker.end(51, AnalysisProgressEnd::Cancelled).await,
                        "end_queued" => tracker.end_queued(AnalysisProgressEnd::Cancelled).await,
                        _ => tracker.end_all(AnalysisProgressEnd::Cancelled).await,
                    }
                });
                let pending = std::future::poll_fn(|cx| {
                    std::task::Poll::Ready(ending.as_mut().poll(cx).is_pending())
                }).await;
                if !pending {
                    return Err(format!("SETUP: {terminal} did not await End delivery"));
                }
                sink.entered.notified().await;
                drop(ending);
                let mut retry = Box::pin(tracker.end_all(AnalysisProgressEnd::Cancelled));
                let retry_pending = std::future::poll_fn(|cx| {
                    std::task::Poll::Ready(retry.as_mut().poll(cx).is_pending())
                }).await;
                let before_release = recorder.events();
                sink.release.notify_one();
                if retry_pending {
                    retry.await;
                }
                tracker.end_all(AnalysisProgressEnd::Cancelled).await;
                let events = recorder.events();
                if !matches!(events.as_slice(), [
                    ProgressEvent::Create { token: create },
                    ProgressEvent::Begin { token: begin, .. },
                    ProgressEvent::End { token: end, .. },
                ] if create == &progress_token(51) && begin == create && end == create) {
                    return Err(format!("{terminal}: cancellation duplicated or lost End: before={before_release:?}; final={events:?}"));
                }
            }
            Ok(())
        }).await.map_err(|_elapsed| "partial-End cancellation exchange exceeded 5 seconds".to_string())?
    })
}

#[test]
fn detached_announcement_registers_before_its_task_is_polled() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, recorder) = tracker_with_recorder();
        let announcement = tracker
            .begin_detached(&test_request(12), AnalysisProgressPhase::Analyzing)
            .ok_or_else(|| "supported generation was not registered".to_string())?;
        // No yield: shutdown wins before the announcement task runs.
        tracker.end_all(AnalysisProgressEnd::Cancelled).await;
        announcement
            .await
            .map_err(|error| format!("announcement failed: {error}"))?;
        if !recorder.events().is_empty() {
            return Err(format!(
                "terminated registration was announced: {:?}",
                recorder.events()
            ));
        }
        Ok(())
    })
}

#[test]
fn queued_promotion_during_create_announces_the_current_phase() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, recorder) = tracker_with_recorder();
        let sink = Arc::new(HeldProgressSink {
            recorder: Arc::clone(&recorder),
            hold_begin: false,
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        tracker.install_test_sink(sink.clone());
        let announcement = tracker
            .begin_detached(&test_request(13), AnalysisProgressPhase::Queued)
            .ok_or_else(|| "supported queued generation was not registered".to_string())?;
        sink.entered.notified().await;
        tracker.transition_to_analyzing(13).await;
        sink.release.notify_one();
        announcement
            .await
            .map_err(|error| format!("announcement failed: {error}"))?;
        tracker.end(13, AnalysisProgressEnd::Complete).await;
        tracker.end_all(AnalysisProgressEnd::Cancelled).await;
        let events = recorder.events();
        if !matches!(events.as_slice(), [
            ProgressEvent::Create { token: create },
            ProgressEvent::Begin { token: begin, message, .. },
            ProgressEvent::End { token: end, .. },
        ] if create == &progress_token(13) && begin == create && end == create
            && message == "analyzing workspace (did_save)")
        {
            return Err(format!(
                "delayed announcement used a stale phase or lost its end: {events:?}"
            ));
        }
        Ok(())
    })
}

/// A client that answered `create`, took `Begin`, then stopped reading:
/// every stage report send parks forever.
struct StalledReportsSink {
    events: std::sync::Mutex<Vec<&'static str>>,
}

impl ProgressSink for StalledReportsSink {
    fn create(&self, _token: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn notify(&self, _token: String, value: ProgressNotificationValue) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let kind = match value {
                ProgressNotificationValue::Begin { .. } => "begin",
                ProgressNotificationValue::Report { .. } => "report",
                ProgressNotificationValue::End { .. } => "end",
            };
            if let Ok(mut events) = self.events.lock() {
                events.push(kind);
            }
            if kind == "report" {
                std::future::pending::<()>().await;
            }
        })
    }
}

#[test]
fn stalled_held_stage_flush_cannot_pin_the_token_end() -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .map_err(|err| err.to_string())?;
    rt.block_on(async {
        let tracker = AnalysisProgressTracker::new(test_client());
        let sink = Arc::new(StalledReportsSink {
            events: std::sync::Mutex::new(Vec::new()),
        });
        tracker.install_test_sink(sink.clone());
        let request = test_request(1);
        if !tracker.register(&request, AnalysisProgressPhase::Analyzing) {
            return Err("token registration was refused".to_string());
        }
        tracker
            .report_stage(1, AnalysisProgressStage::LoadingInput)
            .await;
        tracker.announce(&request).await;
        tracker.end(1, AnalysisProgressEnd::Complete).await;
        let events = sink.events.lock().map(|e| e.clone()).unwrap_or_default();
        if events != ["begin", "report", "end"] {
            return Err(format!(
                "End must follow a stalled held-stage flush: {events:?}"
            ));
        }
        Ok(())
    })
}

#[test]
fn stage_reported_before_begin_is_queued_behind_it_not_dropped() -> Result<(), String> {
    // #9362: the detached announce leaves a window between registration
    // and Begin; a stage issued inside it must follow Begin, once, in order.
    runtime()?.block_on(async {
        let (tracker, recorder) = tracker_with_recorder();
        let sink = Arc::new(HeldProgressSink {
            recorder: Arc::clone(&recorder),
            hold_begin: false,
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        tracker.install_test_sink(sink.clone());
        let announcement = tracker
            .begin_detached(&test_request(14), AnalysisProgressPhase::Analyzing)
            .ok_or_else(|| "supported generation was not registered".to_string())?;
        sink.entered.notified().await;
        for stage in [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::Analyzing,
        ] {
            tracker.report_stage(14, stage).await;
        }
        sink.release.notify_one();
        announcement
            .await
            .map_err(|error| format!("announcement failed: {error}"))?;
        tracker
            .report_stage(14, AnalysisProgressStage::BuildingOutput)
            .await;
        tracker.end(14, AnalysisProgressEnd::Complete).await;
        let messages: Vec<String> = recorder
            .events()
            .into_iter()
            .map(|event| match event {
                ProgressEvent::Create { .. } => "create".to_string(),
                ProgressEvent::Begin { .. } => "begin".to_string(),
                ProgressEvent::Report { message, .. } => message,
                ProgressEvent::End { .. } => "end".to_string(),
            })
            .collect();
        let expected = [
            "create",
            "begin",
            "loading input",
            "analyzing workspace",
            "building output",
            "end",
        ];
        if messages != expected {
            return Err(format!(
                "pre-Begin stage was dropped or reordered: {messages:?}"
            ));
        }
        Ok(())
    })
}

#[test]
fn stages_queued_before_begin_stop_at_the_cap_in_producer_order() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, recorder) = tracker_with_recorder();
        let sink = Arc::new(HeldProgressSink {
            recorder: Arc::clone(&recorder),
            hold_begin: false,
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        tracker.install_test_sink(sink.clone());
        let announcement = tracker
            .begin_detached(&test_request(15), AnalysisProgressPhase::Analyzing)
            .ok_or_else(|| "supported generation was not registered".to_string())?;
        sink.entered.notified().await;
        for index in 0..(MAX_PENDING_STAGE_REPORTS + 4) {
            let stage = if index % 2 == 0 {
                AnalysisProgressStage::LoadingInput
            } else {
                AnalysisProgressStage::Analyzing
            };
            tracker.report_stage(15, stage).await;
        }
        sink.release.notify_one();
        announcement
            .await
            .map_err(|error| format!("announcement failed: {error}"))?;
        tracker.end(15, AnalysisProgressEnd::Complete).await;
        let reports: Vec<String> = recorder
            .events()
            .into_iter()
            .filter_map(|event| match event {
                ProgressEvent::Report { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        let expected: Vec<String> = (0..MAX_PENDING_STAGE_REPORTS)
            .map(|index| {
                if index % 2 == 0 {
                    "loading input".to_string()
                } else {
                    "analyzing workspace".to_string()
                }
            })
            .collect();
        if reports != expected {
            return Err(format!("queue did not stop at the cap: {reports:?}"));
        }
        Ok(())
    })
}

#[test]
fn stage_queued_before_begin_is_discarded_when_token_ends_first() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, recorder) = tracker_with_recorder();
        let sink = Arc::new(HeldProgressSink {
            recorder: Arc::clone(&recorder),
            hold_begin: false,
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        tracker.install_test_sink(sink.clone());
        let announcement = tracker
            .begin_detached(&test_request(15), AnalysisProgressPhase::Analyzing)
            .ok_or_else(|| "supported generation was not registered".to_string())?;
        sink.entered.notified().await;
        tracker
            .report_stage(15, AnalysisProgressStage::LoadingInput)
            .await;
        tracker.end(15, AnalysisProgressEnd::Cancelled).await;
        sink.release.notify_one();
        announcement
            .await
            .map_err(|error| format!("announcement failed: {error}"))?;
        if recorder.events()
            != [ProgressEvent::Create {
                token: progress_token(15),
            }]
        {
            return Err(format!(
                "ended token received queued stage or Begin: {:?}",
                recorder.events()
            ));
        }
        Ok(())
    })
}

#[test]
fn capability_absent_client_sees_no_progress_traffic() -> Result<(), String> {
    runtime()?.block_on(async {
        let (service, _socket) = LspService::new(ClientOnly);
        let tracker = AnalysisProgressTracker::new(service.inner().0.clone());
        let sink = Arc::new(RecordingSink::default());
        tracker.set_sink(sink.clone());
        // `supported` stays false: the client never advertised
        // window.workDoneProgress.
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        tracker.transition_to_analyzing(1).await;
        tracker.report_publishing(1).await;
        tracker.end(1, AnalysisProgressEnd::Complete).await;
        tracker.end_queued(AnalysisProgressEnd::Cancelled).await;
        tracker.end_all(AnalysisProgressEnd::Cancelled).await;

        if !sink.events().is_empty() {
            return Err(format!(
                "capability-absent client received progress traffic: {:?}",
                sink.events()
            ));
        }
        if tracker.is_supported() {
            return Err("tracker must stay unsupported without the client capability".into());
        }
        Ok(())
    })
}

#[test]
fn end_before_begin_notification_removes_token_silently() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        // Simulate the mid-create window: a registered but unstarted token.
        {
            let Ok(mut tokens) = tracker.tokens.lock() else {
                return Err("tracker lock poisoned".to_string());
            };
            tokens.insert(
                7,
                TokenRecord {
                    token: progress_token(7),
                    phase: AnalysisProgressPhase::Queued,
                    terminal: None,
                    notifications: Arc::new(tokio::sync::Mutex::new(TokenNotifications::default())),
                },
            );
        }
        tracker.end(7, AnalysisProgressEnd::Cancelled).await;
        if !sink.events().is_empty() {
            return Err(format!(
                "an unstarted token emitted progress traffic: {:?}",
                sink.events()
            ));
        }
        let Ok(tokens) = tracker.tokens.lock() else {
            return Err("tracker lock poisoned".to_string());
        };
        if tokens.contains_key(&7) {
            return Err("unstarted token was not removed by end".to_string());
        }
        Ok(())
    })
}

/// #5278: a create that never resolves (a client that never answers
/// `window/workDoneProgress/create`) must expire through the same
/// drop-and-log path as a failed create instead of pinning the refresh
/// path — and with it the transport's task pipeline — forever.
#[test]
fn unanswered_progress_create_expires_and_drops_the_token() -> Result<(), String> {
    struct PendingCreateSink;
    impl ProgressSink for PendingCreateSink {
        fn create(&self, _token: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(std::future::pending())
        }
        fn notify(&self, _token: String, _value: ProgressNotificationValue) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }
    }
    runtime()?.block_on(async {
        let tracker = Arc::new(AnalysisProgressTracker::with_client_request_timeout(
            test_client(),
            std::time::Duration::from_millis(100),
        ));
        tracker.set_supported(true);
        tracker.set_sink(Arc::new(PendingCreateSink));
        let request = test_request(11);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        {
            let Ok(tokens) = tracker.tokens.lock() else {
                return Err("tracker lock poisoned".to_string());
            };
            if tokens.contains_key(&11) {
                return Err(
                    "an expired create left a placeholder token that would leak or block retry"
                        .to_string(),
                );
            }
        }
        // The generation recovers once the client answers creates again.
        tracker.set_sink(Arc::new(RecordingSink::default()));
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        {
            let Ok(tokens) = tracker.tokens.lock() else {
                return Err("tracker lock poisoned".to_string());
            };
            if !tokens.contains_key(&11) {
                return Err("a healthy retry must register the token".to_string());
            }
        }
        Ok(())
    })
}

#[test]
fn create_failure_drops_placeholder_and_allows_retry() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        sink.set_fail_create(true);
        let request = test_request(9);
        tracker.begin(&request, AnalysisProgressPhase::Analyzing).await;
        {
            let Ok(tokens) = tracker.tokens.lock() else {
                return Err("tracker lock poisoned".to_string());
            };
            if tokens.contains_key(&9) {
                return Err(
                    "failed create left a placeholder token that would leak or block retry"
                        .to_string(),
                );
            }
        }
        sink.set_fail_create(false);
        tracker.begin(&request, AnalysisProgressPhase::Analyzing).await;
        let events = sink.events();
        let begins = events
            .iter()
            .filter(|event| matches!(event, ProgressEvent::Begin { token, .. } if token == &progress_token(9)))
            .count();
        if begins != 1 {
            return Err(format!(
                "retry after create failure did not begin exactly once: {events:?}"
            ));
        }
        Ok(())
    })
}

#[test]
fn create_failure_is_best_effort_and_never_sends_notifications() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        sink.set_fail_create(true);
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        // The failed create drops the token: every later lifecycle call
        // for the generation is a no-op and cannot corrupt analysis.
        tracker.transition_to_analyzing(1).await;
        tracker.report_publishing(1).await;
        tracker.end(1, AnalysisProgressEnd::Complete).await;

        let events = sink.events();
        if events
            != vec![ProgressEvent::Create {
                token: "ripr-analysis-1".to_string(),
            }]
        {
            return Err(format!(
                "failed create must not emit progress notifications: {events:?}"
            ));
        }

        // A later generation recovers once the client accepts creates.
        sink.set_fail_create(false);
        let request = test_request(2);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        tracker.end(2, AnalysisProgressEnd::Complete).await;
        let events = sink.events();
        if !events
            .iter()
            .any(|event| matches!(event, ProgressEvent::Begin { token, .. } if token == "ripr-analysis-2"))
        {
            return Err(format!("recovered create did not begin: {events:?}"));
        }
        Ok(())
    })
}

#[test]
fn end_queued_only_ends_queued_tokens_and_end_all_ends_everything() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        tracker
            .begin(&test_request(1), AnalysisProgressPhase::Analyzing)
            .await;
        tracker
            .begin(&test_request(2), AnalysisProgressPhase::Queued)
            .await;

        tracker.end_queued(AnalysisProgressEnd::Superseded).await;
        let events = sink.events();
        let ends: Vec<&ProgressEvent> = events
            .iter()
            .filter(|event| matches!(event, ProgressEvent::End { .. }))
            .collect();
        if ends.len() != 1 {
            return Err(format!(
                "end_queued must end exactly the queued token: {events:?}"
            ));
        }
        if !matches!(
            ends.first(),
            Some(ProgressEvent::End { token, message })
                if token == "ripr-analysis-2" && message.contains("superseded")
        ) {
            return Err(format!("wrong queued end: {events:?}"));
        }

        tracker.end_all(AnalysisProgressEnd::Cancelled).await;
        let events = sink.events();
        let end_count = events
            .iter()
            .filter(|event| matches!(event, ProgressEvent::End { .. }))
            .count();
        if end_count != 2 {
            return Err(format!("end_all must end the remaining token: {events:?}"));
        }
        // Everything is drained: further drains emit nothing.
        tracker.end_all(AnalysisProgressEnd::Cancelled).await;
        if sink.events().len() != events.len() {
            return Err("drained registry must stay drained".to_string());
        }
        Ok(())
    })
}

#[test]
fn terminal_messages_carry_no_paths_or_source_excerpts() -> Result<(), String> {
    let ends = vec![
        AnalysisProgressEnd::Complete,
        AnalysisProgressEnd::Limited,
        AnalysisProgressEnd::Failed(Some(AnalysisFailureKind::TaskFailure)),
        AnalysisProgressEnd::Failed(None),
        AnalysisProgressEnd::Cancelled,
        AnalysisProgressEnd::Superseded,
        AnalysisProgressEnd::NotStarted,
    ];
    for end in ends {
        let message = end.message();
        if message.contains('/') || message.contains('\\') || message.contains(".rs") {
            return Err(format!("terminal message leaks path content: {message}"));
        }
    }
    Ok(())
}

#[test]
fn limited_end_message_is_pinned_human_phrase_without_run_status_tag() -> Result<(), String> {
    // #5003: the raw run-status tag (`seams_deferred`, `cache_limited`,
    // ...) is machine-only vocabulary. The terminal work-done end message
    // must stay a human phrase; the tag remains available on the typed
    // `ripr/analysisStatus` payload.
    let message = AnalysisProgressEnd::Limited.message();
    if message != "analysis completed with limited evidence" {
        return Err(format!("limited end message drifted: {message:?}"));
    }
    let leaked_tags = [
        "run status",
        "seams_deferred",
        "cache_limited",
        "limited_partial_scope",
    ];
    for leaked in leaked_tags {
        if message.contains(leaked) {
            return Err(format!(
                "limited end message leaks the internal run-status tag {leaked:?}: {message:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn reports_and_ends_for_unknown_generations_are_no_ops() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        tracker.transition_to_analyzing(99).await;
        tracker.report_publishing(99).await;
        tracker.end(99, AnalysisProgressEnd::Complete).await;
        if !sink.events().is_empty() {
            return Err(format!(
                "unknown generations must not emit traffic: {:?}",
                sink.events()
            ));
        }
        Ok(())
    })
}

#[test]
fn report_stage_emits_one_bounded_report_per_stage_in_producer_order() -> Result<(), String> {
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        for stage in [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::Analyzing,
            AnalysisProgressStage::BuildingOutput,
        ] {
            tracker.report_stage(1, stage).await;
        }
        tracker.end(1, AnalysisProgressEnd::Complete).await;

        let events = sink.events();
        let token = "ripr-analysis-1".to_string();
        let expected = vec![
            ProgressEvent::Create {
                token: token.clone(),
            },
            ProgressEvent::Begin {
                token: token.clone(),
                title: "ripr analysis".to_string(),
                message: "analyzing workspace (did_save)".to_string(),
            },
            ProgressEvent::Report {
                token: token.clone(),
                message: "loading input".to_string(),
            },
            ProgressEvent::Report {
                token: token.clone(),
                message: "analyzing workspace".to_string(),
            },
            ProgressEvent::Report {
                token: token.clone(),
                message: "building output".to_string(),
            },
            ProgressEvent::End {
                token: token.clone(),
                message: "analysis complete".to_string(),
            },
        ];
        if events != expected {
            return Err(format!("stage-mapped reports drifted: {events:?}"));
        }
        Ok(())
    })
}

#[test]
fn report_stage_suppresses_consecutive_duplicate_stages() -> Result<(), String> {
    // Control 7: repeated equivalent stage events stay within the
    // declared record ceiling — one report per distinct stage.
    runtime()?.block_on(async {
        let (tracker, sink) = tracker_with_recorder();
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        for stage in [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::Analyzing,
            AnalysisProgressStage::Analyzing,
        ] {
            tracker.report_stage(1, stage).await;
        }
        tracker.end(1, AnalysisProgressEnd::Complete).await;

        let reports = sink
            .events()
            .iter()
            .filter(|event| matches!(event, ProgressEvent::Report { .. }))
            .count();
        if reports != 2 {
            return Err(format!(
                "duplicate stage events must collapse to one report each: {:?}",
                sink.events()
            ));
        }
        Ok(())
    })
}

#[test]
fn report_stage_is_silent_for_terminals_queued_unstarted_and_unknown() -> Result<(), String> {
    runtime()?.block_on(async {
        // Terminal stages never become reports: the outcome-derived end
        // owns the terminal disposition.
        let (tracker, sink) = tracker_with_recorder();
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        for stage in [
            AnalysisProgressStage::Completed,
            AnalysisProgressStage::Cancelled,
            AnalysisProgressStage::Failed,
        ] {
            tracker.report_stage(1, stage).await;
        }
        let mut reports = sink
            .events()
            .iter()
            .filter(|event| matches!(event, ProgressEvent::Report { .. }))
            .count();
        if reports != 0 {
            return Err(format!(
                "terminal stages must never be reported: {:?}",
                sink.events()
            ));
        }

        // Unknown generation is a no-op.
        tracker
            .report_stage(99, AnalysisProgressStage::LoadingInput)
            .await;

        // A queued (started) token must not carry stage reports: only
        // the active analyzing attempt may.
        let queued = test_request(2);
        tracker.begin(&queued, AnalysisProgressPhase::Queued).await;
        tracker
            .report_stage(2, AnalysisProgressStage::LoadingInput)
            .await;

        reports = sink
            .events()
            .iter()
            .filter(|event| matches!(event, ProgressEvent::Report { .. }))
            .count();
        if reports != 0 {
            return Err(format!(
                "queued/unknown generations must not receive stage reports: {:?}",
                sink.events()
            ));
        }
        Ok(())
    })
}

#[test]
fn report_stage_is_silent_without_client_capability() -> Result<(), String> {
    runtime()?.block_on(async {
        let (service, _socket) = LspService::new(ClientOnly);
        let tracker = AnalysisProgressTracker::new(service.inner().0.clone());
        let sink = Arc::new(RecordingSink::default());
        tracker.set_sink(sink.clone());
        // `supported` stays false: no stage traffic may reach the client.
        let request = test_request(1);
        tracker
            .begin(&request, AnalysisProgressPhase::Analyzing)
            .await;
        tracker
            .report_stage(1, AnalysisProgressStage::LoadingInput)
            .await;
        tracker
            .report_stage(1, AnalysisProgressStage::BuildingOutput)
            .await;
        if !sink.events().is_empty() {
            return Err(format!(
                "capability-absent client received stage reports: {:?}",
                sink.events()
            ));
        }
        Ok(())
    })
}
