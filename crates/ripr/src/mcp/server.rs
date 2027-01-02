use super::{gaps, protocol, repair, repair_card, workspace};
use crate::workspace_status::WorkspaceStatus;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::*,
    service::{NotificationContext, RequestContext},
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Mutex;

/// Upper bound for the `ripr_refresh` `base` revision text; no real ref name
/// or commit id approaches it, and it keeps a hostile argument out of Git.
const MAX_BASE_REVISION_BYTES: usize = 256;
tokio::task_local! {
    /// Whether the tool call being dispatched carries the transport's
    /// [`super::transport::BesideRunningRefresh`] mark. Unset outside
    /// `call_tool` (direct handler calls in tests), which reads as `false`.
    static BESIDE_RUNNING_REFRESH: bool;
    /// The JSON-RPC id of the tool call being dispatched, which keys the
    /// refresh attempt's cancellation (#18022). Unset outside `call_tool`.
    static TOOL_CALL_REQUEST_ID: RequestId;
}

/// Application adapter only. The SDK owns RPC dispatch and lifecycle, except
/// initialize-session `ping`: method name wins over `params._meta` so a
/// handshake-shaped keepalive is not classified as a 2026-07-28 request
/// (#6022).
pub(super) struct McpServer {
    tools: ListToolsResult,
    resources: ListResourcesResult,
    resource_templates: ListResourceTemplatesResult,
    status: WorkspaceStatus,
    profile: workspace::SessionProfile,
    text_mode: protocol::TextContentMode,
    analysis_root: Option<PathBuf>,
    root_identity: Option<String>,
    session: Arc<Mutex<workspace::WorkspaceSession>>,
    /// Set from the moment a refresh claims the session until its handler
    /// returns. The transport reads it when it admits a repeated refresh
    /// (#15983); the session's own `in_flight` sits behind an async lock.
    attempt_running: Arc<AtomicBool>,
    /// The running attempt's cancellation token (#18022). The transport
    /// cancels it on `notifications/cancelled` for the refresh and on stdin
    /// EOF, the same bounded path a termination signal takes.
    attempt_cancel: super::transport::AttemptCancel,
}

/// Clears the transport-visible attempt flag and cancellation token on every
/// exit of `refresh_tool`, unwind and dropped handler included.
struct AttemptRunning(
    Arc<AtomicBool>,
    super::transport::AttemptCancel,
    Option<RequestId>,
);
impl Drop for AttemptRunning {
    fn drop(&mut self) {
        if let Ok(mut state) = self.1.lock() {
            state.clear(self.2.as_ref());
        }
        self.0.store(false, Ordering::SeqCst);
    }
}

impl McpServer {
    pub(super) fn new(
        status: WorkspaceStatus,
        analysis_root: Option<PathBuf>,
    ) -> Result<Self, ErrorData> {
        // The session profile resolves the workspace's own configuration
        // once at startup (#6825): the same `load_for_root` posture the
        // refresh attempt runs under, so `ripr_workspace_status` never
        // discloses a language gate the analysis does not have.
        let profile = workspace::SessionProfile::resolve(analysis_root.as_deref());
        let session = workspace::WorkspaceSession {
            workspace_failure: workspace::available_root(analysis_root.as_deref(), &status).err(),
            ..Default::default()
        };
        let mut server = Self {
            tools: typed(protocol::tools_list_result_for(
                protocol::ToolsListMode::from_env(),
            ))?,
            resources: typed(protocol::resources_list_result())?,
            resource_templates: typed(protocol::resource_templates_list_result())?,
            profile,
            text_mode: protocol::TextContentMode::from_env(),
            root_identity: status.root.identity.clone(),
            analysis_root,
            status,
            session: Arc::new(Mutex::new(session)),
            attempt_running: Arc::new(AtomicBool::new(false)),
            attempt_cancel: Default::default(),
        };
        // Domain JSON carries status/catalog data, not version-dependent SDK
        // result metadata. SDK constructors supply current result fields and
        // its handler owns stripping them for older peers.
        server.tools = ListToolsResult::with_all_items(server.tools.tools)
            .with_ttl_ms(0)
            .with_cache_scope(CacheScope::Private);
        server.resources = ListResourcesResult::with_all_items(server.resources.resources)
            .with_ttl_ms(0)
            .with_cache_scope(CacheScope::Private);
        server.resource_templates = ListResourceTemplatesResult::with_all_items(
            server.resource_templates.resource_templates,
        )
        .with_ttl_ms(0)
        .with_cache_scope(CacheScope::Private);
        Ok(server)
    }

    async fn status_tool(&self, max_envelope_bytes: usize) -> Result<CallToolResponse, ErrorData> {
        let session = self.session.lock().await;
        let envelope = match protocol::status_tool_result(
            &self.status,
            &session,
            &self.profile,
            super::MAX_MESSAGE_BYTES,
            super::MAX_RESPONSE_BYTES,
            max_envelope_bytes,
            self.text_mode,
        ) {
            Ok(envelope) => envelope,
            // The envelope builder fails closed when the structured
            // envelope cannot fit the bound (#6021, #7768): that is the
            // typed `result_too_large` state, not an instrument error, and
            // no text-only success replaces the structured copy.
            Err(detail) => {
                let failure = workspace::AttemptFailure::new(
                    workspace::CODE_RESULT_TOO_LARGE,
                    format!("serialize workspace status: {detail}"),
                    workspace::RECOVERY_STATUS_TOO_LARGE,
                );
                return self.typed_failure(failure, workspace::SESSION_SCHEMA_VERSION);
            }
        };
        // Status goes through the same bound as every other tool (#5254
        // item 4): only the writer backstop guarded it before.
        self.bounded_tool_envelope(
            envelope,
            workspace::SESSION_SCHEMA_VERSION,
            "serialize workspace status",
            workspace::RECOVERY_STATUS_TOO_LARGE,
            max_envelope_bytes,
        )
    }

    async fn refresh_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["base", "source"])?;
        let base = optional_nonempty_string_argument(&arguments, "base")?;
        let source = refresh_source_argument(&arguments)?;
        if let Some(base) = &base
            && base.len() > MAX_BASE_REVISION_BYTES
        {
            return Err(ErrorData::invalid_params(
                format!("base must be at most {MAX_BASE_REVISION_BYTES} bytes"),
                Some(serde_json::json!({
                    "argument": "base",
                    "expected": format!("a revision of at most {MAX_BASE_REVISION_BYTES} bytes"),
                })),
            ));
        }
        // No revision holds a NUL byte and no process argument can carry one,
        // so the value is refused here: started, the attempt fails inside Git
        // and its recovery repeats the value (#21582).
        if let Some(base) = &base
            && base.contains('\0')
        {
            return Err(ErrorData::invalid_params(
                "base must not contain a NUL byte",
                Some(serde_json::json!({
                    "argument": "base",
                    "expected": "a revision with no NUL byte",
                    "recovery": "call ripr_refresh with a `base` that names a revision, such as a branch or commit, or omit `base` to use the default",
                })),
            ));
        }
        let root = match workspace::available_root(self.analysis_root.as_deref(), &self.status) {
            Ok(root) => root.to_path_buf(),
            Err(failure) => {
                return self.typed_failure(failure, workspace::REFRESH_SCHEMA_VERSION);
            }
        };
        let root_identity = self.root_identity.clone();
        let session = self.session.clone();
        let attempt_token = workspace::new_attempt_token();
        let request_id = TOOL_CALL_REQUEST_ID.try_with(Clone::clone).ok();
        {
            let mut session = session.lock().await;
            // A refresh the transport admitted beside a running one is
            // refused even when that attempt has since committed (#15983):
            // the caller re-sent it while an analysis was running.
            let beside_running = BESIDE_RUNNING_REFRESH
                .try_with(|beside| *beside)
                .unwrap_or(false);
            if session.in_flight || beside_running {
                let failure = workspace::AttemptFailure::new(
                    workspace::CODE_ANALYSIS_IN_FLIGHT,
                    "an analysis attempt is already running",
                    "do not re-send ripr_refresh while it runs: poll ripr_workspace_status until attempt_state leaves in_flight, then use its snapshot or follow its failure recovery",
                );
                return self.typed_failure(failure, workspace::REFRESH_SCHEMA_VERSION);
            }
            session.in_flight = true;
            // Published before the default-source probe so a cancellation
            // that arrives during it still stops the attempt, and before the
            // running flag so a transport that sees the flag finds the token.
            // A cancel or EOF recorded for this request while it was
            // admitted but not yet running applies here.
            if let Ok(mut state) = self.attempt_cancel.lock() {
                state.publish(request_id.clone(), attempt_token.clone());
            }
            self.attempt_running.store(true, Ordering::SeqCst);
            session.desired_base = base.clone();
            // Expose a worktree source only once requested or selected. Clear
            // any previous worktree selection while the default probe runs.
            session.desired_source = source.unwrap_or_default();
            session.desired_source_defaulted = source.is_none();
        }
        let _attempt_running = AttemptRunning(
            self.attempt_running.clone(),
            self.attempt_cancel.clone(),
            request_id,
        );
        let mut attempt = workspace::InFlightAttempt::new(session.clone());
        // #13096: an omitted `source` takes `ripr check`'s default through the
        // one shared selection owner, so an agent that just edited a tracked
        // file analyzes that edit instead of an empty committed diff.
        let source = match source {
            Some(source) => source,
            None => {
                let probe_root = root.clone();
                // A probe that could not finish keeps committed history, the
                // same fallback the selection owner takes for a failed probe;
                // `requested_source: "default"` still discloses the choice.
                // The probe runs under the attempt's token, so a cancel or stdin
                // EOF also ends its Git process (#20782); the check below then
                // aborts on the same token.
                let probe_token = attempt_token.clone();
                let selected = tokio::task::spawn_blocking(move || {
                    crate::analysis::cancellation::with_token(&probe_token, || {
                        default_refresh_source(&probe_root)
                    })
                })
                .await
                .unwrap_or(workspace::RefreshSource::Committed);
                session.lock().await.desired_source = selected;
                selected
            }
        };
        #[cfg(test)]
        super::panic_containment::injected_tool_panic::fire(
            self.analysis_root.as_deref(),
            protocol::REFRESH_TOOL_NAME,
        );
        let request_base = base.clone();
        let worker = tokio::task::spawn_blocking(move || {
            workspace::run_check_cancellable(
                &root,
                root_identity.as_deref(),
                base.as_deref(),
                source,
                Some(&attempt_token),
            )
        });
        let outcome = match worker.await {
            Ok(outcome) => outcome,
            Err(_join_error) => Err(workspace::AttemptFailure::new(
                workspace::CODE_ANALYSIS_FAILED,
                "the analysis worker terminated before producing a snapshot",
                "retry with ripr_refresh",
            )),
        };
        let (document, attempt_failed) = {
            let mut session = session.lock().await;
            session.in_flight = false;
            attempt.disarm();
            match outcome {
                Ok(snapshot) => {
                    session.last_failure = None;
                    session.last_failure_base = None;
                    session.previous_good = session
                        .last_good
                        .as_deref()
                        .map(workspace::SnapshotDigest::of);
                    session.last_good = Some(Arc::new(snapshot));
                }
                Err(failure) => {
                    // A failed attempt never replaces the last-known-good
                    // snapshot and never commits a partial one.
                    session.last_failure = Some(failure);
                    session.last_failure_base = request_base;
                }
            }
            (
                workspace::refresh_document(&session),
                session.last_failure.is_some(),
            )
        };
        // A failed attempt is not a success: `isError` says so while the
        // document keeps the typed failure and the last-known-good pointer.
        self.bounded_tool_result_flagged(
            document,
            workspace::REFRESH_SCHEMA_VERSION,
            "serialize refresh result",
            workspace::RECOVERY_REFRESH_TOO_LARGE,
            max_envelope_bytes,
            attempt_failed,
        )
    }

    async fn list_gaps_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        #[cfg(test)]
        super::panic_containment::injected_tool_panic::fire(
            self.analysis_root.as_deref(),
            protocol::LIST_GAPS_TOOL_NAME,
        );
        reject_unknown_arguments(
            &arguments,
            &[
                "snapshot_id",
                "offset",
                "omitted_offset",
                "independent_pages",
                "limit",
                "file",
                "class",
                "language",
                "repair_ready",
            ],
        )?;
        let requested = optional_snapshot_id_argument(&arguments)?;
        let offset = optional_nonnegative_argument(&arguments, "offset")?;
        let omitted_offset = optional_nonnegative_argument(&arguments, "omitted_offset")?;
        let independent_pages = optional_bool_argument(&arguments, "independent_pages")?;
        let limit = optional_capped_page_limit(
            &arguments,
            "limit",
            crate::lsp::diagnostic_budget::DEFAULT_MAX_ITEMS_PER_WORKSPACE_RESPONSE,
        )?;
        let file = optional_nonempty_string_argument(&arguments, "file")?
            .map(|file| workspace_relative_file_filter(file, self.analysis_root.as_deref()))
            .transpose()?;
        let class = optional_nonempty_string_argument(&arguments, "class")?;
        // An unknown class token would narrow to an empty page that reads like
        // "no such gaps"; name the vocabulary instead (a typo like `weak`).
        if let Some(token) = class.as_deref()
            && !crate::domain::ExposureClass::ALL
                .iter()
                .any(|known| known.as_str() == token)
        {
            let allowed = crate::domain::ExposureClass::ALL
                .iter()
                .map(crate::domain::ExposureClass::as_str)
                .collect::<Vec<_>>();
            // The echoed token is caller-controlled and unbounded; the shared
            // helper escapes control and bidi characters and caps the echo so
            // the error stays well under the writer's response bound.
            const ECHO_CHARS: usize = 32;
            let mut echoed =
                super::escape_echoed_argument(&token.chars().take(ECHO_CHARS).collect::<String>());
            if token.chars().nth(ECHO_CHARS).is_some() {
                echoed.push_str("...");
            }
            return Err(ErrorData::invalid_params(
                format!("unknown class \"{echoed}\"; allowed: {allowed:?}"),
                Some(serde_json::json!({ "argument": "class", "allowed": allowed })),
            ));
        }
        let language = optional_nonempty_string_argument(&arguments, "language")?;
        if let Some(language) = language.as_deref()
            && crate::domain::LanguageId::display_name_for_wire(language).is_none()
        {
            // A typo would otherwise read as "no gaps in that language".
            let allowed: Vec<&str> = crate::domain::LanguageId::ALL
                .iter()
                .map(crate::domain::LanguageId::as_str)
                .collect();
            // Echo only a short value: a huge one would push the error past
            // the response cap and replace -32602 with a generic -32603.
            let shown =
                super::escape_echoed_argument(&language.chars().take(32).collect::<String>());
            return Err(ErrorData::invalid_params(
                format!("unknown language \"{shown}\"; allowed: {allowed:?}"),
                Some(serde_json::json!({ "allowed": allowed })),
            ));
        }
        let repair_ready = optional_bool_argument(&arguments, "repair_ready")?;
        let session = self.session.lock().await;
        match session.list_gaps(
            requested.as_deref(),
            workspace::GapListWindow {
                offset: offset.unwrap_or(0),
                limit,
                omitted_offset: omitted_offset.unwrap_or(0),
                independent_pages: independent_pages.unwrap_or(false),
            },
            &workspace::GapListFilter {
                file,
                class,
                language,
                repair_ready,
            },
            max_envelope_bytes,
        ) {
            Ok(document) => self.bounded_tool_result(
                document,
                gaps::GAP_LIST_SCHEMA_VERSION,
                "serialize gap list",
                workspace::RECOVERY_GAP_LIST_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, gaps::GAP_LIST_SCHEMA_VERSION),
        }
    }

    async fn get_gap_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["canonical_id", "snapshot_id"])?;
        let canonical_id = required_string_argument(&arguments, "canonical_id")?;
        let requested = optional_snapshot_id_argument(&arguments)?;
        let session = self.session.lock().await;
        let root = self.analysis_root.as_deref();
        match session
            .get_gap_with_recovery(&canonical_id, requested.as_deref())
            .and_then(|read| {
                session.require_item_sources_unchanged(
                    root,
                    &canonical_id,
                    requested.as_deref(),
                    "gap evidence",
                )?;
                Ok(read)
            }) {
            Ok((document, recovery)) => self.bounded_tool_result(
                document,
                gaps::GAP_SCHEMA_VERSION,
                "serialize gap evidence",
                &recovery,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, gaps::GAP_SCHEMA_VERSION),
        }
    }

    /// The gap resource and tool capture both evidence and its fallback while
    /// holding one session read; a refresh cannot switch source between them.
    async fn get_gap_resource(
        &self,
        uri: &str,
        canonical_id: &str,
        max_envelope_bytes: usize,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let session = self.session.lock().await;
        let root = self.analysis_root.as_deref();
        // The drift check runs on the id the lookup resolved, after the
        // percent-decoding ambiguity check, so it cannot mask an ambiguity.
        let result = resource_id_document(canonical_id, |id| {
            session
                .get_gap_with_recovery(id, None)
                .map(|read| (id.to_owned(), read))
        })
        .and_then(|(id, read)| {
            session.require_item_sources_unchanged(root, &id, None, "gap evidence")?;
            Ok(read)
        });
        match result {
            Ok((document, recovery)) => {
                self.resource_result(document, uri, &recovery, max_envelope_bytes)
            }
            Err(failure) => Err(resource_failure("gap", &failure, None)),
        }
    }

    async fn get_top_limitation_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["canonical_id", "snapshot_id"])?;
        let canonical_id = required_string_argument(&arguments, "canonical_id")?;
        let requested = optional_snapshot_id_argument(&arguments)?;
        let session = self.session.lock().await;
        let root = self.analysis_root.as_deref();
        match session
            .get_limitation(&canonical_id, requested.as_deref())
            .and_then(|document| {
                session.require_item_sources_unchanged(
                    root,
                    &canonical_id,
                    requested.as_deref(),
                    "gap limitation",
                )?;
                Ok(document)
            }) {
            Ok(document) => self.bounded_tool_result(
                document,
                gaps::LIMITATION_SCHEMA_VERSION,
                "serialize gap limitation",
                workspace::RECOVERY_LIMITATION_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, gaps::LIMITATION_SCHEMA_VERSION),
        }
    }

    /// `ripr://gap/{canonical_id}/limitation`: the same document as the tool.
    async fn get_limitation_resource(
        &self,
        uri: &str,
        canonical_id: &str,
        max_envelope_bytes: usize,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let session = self.session.lock().await;
        let root = self.analysis_root.as_deref();
        let result = resource_id_document(canonical_id, |id| {
            session
                .get_limitation(id, None)
                .map(|document| (id.to_owned(), document))
        })
        .and_then(|(id, document)| {
            session.require_item_sources_unchanged(root, &id, None, "gap limitation")?;
            Ok(document)
        });
        match result {
            Ok(document) => self.resource_result(
                document,
                uri,
                workspace::RECOVERY_LIMITATION_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => Err(resource_failure("gap-limitation", &failure, None)),
        }
    }

    async fn prepare_repair_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["canonical_id", "snapshot_id"])?;
        let canonical_id = required_string_argument(&arguments, "canonical_id")?;
        let requested = optional_snapshot_id_argument(&arguments)?;
        let result = match self.analysis_root.clone() {
            Some(root) => {
                self.prepare_repair_document_with(
                    &canonical_id,
                    requested.as_deref(),
                    move |lookup| lookup.read(&root),
                )
                .await
            }
            // No store to check: the session-only route, as before.
            None => self.session.lock().await.prepare_repair_checked(
                &canonical_id,
                requested.as_deref(),
                self.root_identity.as_deref(),
                None,
            ),
        };
        match result {
            Ok(document) => {
                // A refused item created no transaction: say so with
                // `isError`, the same convention `ripr_get_repair_card`
                // already uses for the same condition.
                let refused = document.get("repair_packet_ready") == Some(&Value::Bool(false));
                self.bounded_tool_result_flagged(
                    document,
                    repair::REPAIR_PACKET_SCHEMA_VERSION,
                    "serialize repair packet",
                    workspace::RECOVERY_REPAIR_TOO_LARGE,
                    max_envelope_bytes,
                    refused,
                )
            }
            Err(failure) => self.typed_failure(failure, repair::REPAIR_PACKET_SCHEMA_VERSION),
        }
    }

    /// `ripr_prepare_repair` without holding the session lock across the
    /// durable store read (#15244): the lookup is taken under the lock, read
    /// on a blocking worker (it runs git and the filesystem inventory, which
    /// would stall the current-thread runtime), and the session lock is
    /// re-taken to revalidate the admitted snapshot before any transaction is
    /// replayed or created.
    async fn prepare_repair_document_with(
        &self,
        canonical_id: &str,
        requested: Option<&str>,
        durable_read: impl FnOnce(
            repair::DurableLookup,
        ) -> Result<repair::DurableCheck, workspace::AttemptFailure>
        + Send
        + 'static,
    ) -> Result<Value, workspace::AttemptFailure> {
        let lookup = {
            let session = self.session.lock().await;
            session.prepare_repair_durable_lookup(canonical_id, requested)?
        };
        let durable = blocking_durable_worker(
            move || durable_read(lookup),
            "durable attempt store read worker failed",
            "retry ripr_prepare_repair",
        )
        .await?;
        let mut session = self.session.lock().await;
        session.prepare_repair_checked(
            canonical_id,
            requested,
            self.root_identity.as_deref(),
            Some(durable),
        )
    }

    async fn list_repair_attempts_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["inventory_id", "offset", "limit"])?;
        let requested = optional_string_argument(&arguments, "inventory_id")?;
        let offset = optional_nonnegative_argument(&arguments, "offset")?.unwrap_or(0);
        let limit = optional_capped_page_limit(
            &arguments,
            "limit",
            super::attempt_inventory::MAX_PAGE_ITEMS,
        )?;
        // `max_envelope_bytes` reserves the JSON-escaped request ID plus the
        // fixed outer overhead (#7768): the pinned rmcp adds the JSON-RPC
        // fields and the modern resultType after the tool envelope is
        // measured, so near-cap pages keep structuredContent.
        let root = self.analysis_root.clone();
        let root_identity = self.root_identity.clone();
        let result = blocking_repair_read(move || {
            super::attempt_inventory::list_document(
                root.as_deref(),
                root_identity.as_deref(),
                requested.as_deref(),
                offset,
                limit,
                max_envelope_bytes,
            )
        })
        .await;
        match result {
            Ok(document) => self.bounded_tool_result(
                document,
                super::attempt_inventory::SCHEMA_VERSION,
                "serialize durable attempt inventory",
                super::attempt_inventory::RECOVERY_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, super::attempt_inventory::SCHEMA_VERSION),
        }
    }

    async fn get_repair_attempt_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["attempt_id"])?;
        let attempt_wire = required_string_argument(&arguments, "attempt_id")?;
        let attempt_id =
            match crate::app::repair_attempt::RepairAttemptId::parse(attempt_wire.clone()) {
                Ok(id) => id,
                Err(_) => {
                    return self.typed_failure(
                        repair::unknown_attempt_identity(
                            &attempt_wire,
                            self.analysis_root.is_some(),
                        ),
                        repair::REPAIR_ATTEMPT_SCHEMA_VERSION,
                    );
                }
            };
        match self
            .repair_read_document(repair::RepairDurableReadId::Attempt(attempt_id.as_str()))
            .await
        {
            Ok(document) => self.bounded_tool_result(
                document,
                repair::REPAIR_ATTEMPT_SCHEMA_VERSION,
                "serialize repair attempt",
                workspace::RECOVERY_REPAIR_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, repair::REPAIR_ATTEMPT_SCHEMA_VERSION),
        }
    }

    async fn get_receipt_status_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["receipt_id"])?;
        let receipt_wire = required_string_argument(&arguments, "receipt_id")?;
        let receipt_id = match crate::domain::ReceiptId::parse(&receipt_wire) {
            Ok(id) => id,
            Err(_) => {
                return self.typed_failure(
                    repair::unknown_attempt_identity(&receipt_wire, self.analysis_root.is_some()),
                    repair::RECEIPT_STATUS_SCHEMA_VERSION,
                );
            }
        };
        match self
            .repair_read_document(repair::RepairDurableReadId::Receipt(&receipt_id))
            .await
        {
            Ok(document) => self.bounded_tool_result(
                document,
                repair::RECEIPT_STATUS_SCHEMA_VERSION,
                "serialize receipt status",
                workspace::RECOVERY_REPAIR_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, repair::RECEIPT_STATUS_SCHEMA_VERSION),
        }
    }

    /// Resolve session identities under the lock; only the independent durable
    /// fallback can perform Git/filesystem reads on the blocking worker. A
    /// session clone evaluated later could mistake a superseded snapshot for
    /// the current one, so session transactions never take that path.
    /// Public requests use BoundedTransport's admission gate through reply
    /// flush; a queued refresh cannot enter while this read is outstanding.
    async fn repair_read_document(
        &self,
        target: repair::RepairDurableReadId<'_>,
    ) -> Result<Value, workspace::AttemptFailure> {
        let root = self.analysis_root.clone();
        let root_identity = self.root_identity.clone();
        let owned = repair::OwnedRepairDurableRead::from_read_id(target);
        let worker_owned = owned.clone();
        self.repair_read_document_with(owned, move || {
            repair_document_from_session(
                &workspace::WorkspaceSession::default(),
                worker_owned.as_read_id(),
                root.as_deref(),
                root_identity.as_deref(),
            )
        })
        .await
    }

    async fn repair_read_document_with(
        &self,
        owned: repair::OwnedRepairDurableRead,
        durable_read: impl FnOnce() -> Result<Value, workspace::AttemptFailure> + Send + 'static,
    ) -> Result<Value, workspace::AttemptFailure> {
        let key = owned.storage_key();
        {
            let session = self.session.lock().await;
            if session.in_flight
                || session.repairs.contains_key(key)
                || session.superseded_attempts.contains_key(key)
                || self.analysis_root.is_none()
            {
                return repair_document_from_session(
                    &session,
                    owned.as_read_id(),
                    self.analysis_root.as_deref(),
                    self.root_identity.as_deref(),
                );
            }
        }
        blocking_repair_read(durable_read).await
    }

    async fn get_repair_card_tool(
        &self,
        arguments: Option<serde_json::Map<String, Value>>,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        reject_unknown_arguments(&arguments, &["canonical_id", "snapshot_id"])?;
        let canonical_id = required_string_argument(&arguments, "canonical_id")?;
        let requested = optional_snapshot_id_argument(&arguments)?;
        let session = self.session.lock().await;
        match session.repair_card_document(
            &canonical_id,
            requested.as_deref(),
            self.analysis_root.as_deref(),
        ) {
            Ok(document) => self.bounded_tool_result(
                document,
                repair_card::REPAIR_CARD_SCHEMA_VERSION,
                "serialize repair card",
                workspace::RECOVERY_REPAIR_TOO_LARGE,
                max_envelope_bytes,
            ),
            Err(failure) => self.typed_failure(failure, repair_card::REPAIR_CARD_SCHEMA_VERSION),
        }
    }

    /// Runs one tool call with panic containment (#11116). A panic in a
    /// non-refresh handler becomes a typed `analysis_failed` tool failure that
    /// names the tool and the next step; the session keeps serving.
    /// `ripr_refresh` is included for glue panics: worker and adapter panics
    /// are already typed at the analysis boundary (#11132), and its
    /// `InFlightAttempt` guard clears `in_flight` on unwind. Non-tool requests
    /// (`tools/list`, `resources/read`) are contained by
    /// `contain_request`. An unknown tool never reaches a handler.
    async fn call_tool_contained(
        &self,
        request: CallToolRequestParams,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        match self
            .call_tool_panic_contained(request, max_envelope_bytes)
            .await
        {
            // A model-fixable argument problem on a known tool is a typed
            // `invalid_argument` tool failure (`isError: true`), not a
            // JSON-RPC error many hosts flatten to an opaque failure
            // (#11621). An unknown tool and a malformed `tools/call` shape
            // stay protocol errors: no tool ran, so no tool result exists.
            Err(error) if error.code == ErrorCode::INVALID_PARAMS => {
                match contained_tool_schema_version(&name) {
                    Some(schema_version) => {
                        self.typed_failure(invalid_argument_failure(&error), schema_version)
                    }
                    None => Err(error),
                }
            }
            other => other,
        }
    }

    async fn call_tool_panic_contained(
        &self,
        request: CallToolRequestParams,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        let Some(schema_version) = contained_tool_schema_version(&name) else {
            return self.dispatch_tool(request, max_envelope_bytes).await;
        };
        match super::panic_containment::ContainPanic::new(
            self.dispatch_tool(request, max_envelope_bytes),
        )
        .await
        {
            Ok(response) => response,
            Err(super::panic_containment::Panicked) => {
                let failure = workspace::AttemptFailure::new(
                    workspace::CODE_ANALYSIS_FAILED,
                    format!(
                        "ripr hit an internal error while running `{name}` and contained it; the server is still running"
                    ),
                    format!(
                        "retry `{name}`; if it repeats, call ripr_refresh and retry, or restart `ripr mcp` and report the stderr panic message as a bug"
                    ),
                );
                self.typed_failure(failure, schema_version)
            }
        }
    }

    async fn dispatch_tool(
        &self,
        request: CallToolRequestParams,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        match request.name.as_ref() {
            protocol::STATUS_TOOL_NAME => {
                if request
                    .arguments
                    .as_ref()
                    .is_some_and(|arguments| !arguments.is_empty())
                {
                    return Err(ErrorData::invalid_params(
                        "ripr_workspace_status does not accept arguments",
                        Some(serde_json::json!({ "allowed": [] })),
                    ));
                }
                self.status_tool(max_envelope_bytes).await
            }
            protocol::REFRESH_TOOL_NAME => {
                self.refresh_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            protocol::LIST_GAPS_TOOL_NAME => {
                self.list_gaps_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            protocol::GET_GAP_TOOL_NAME => {
                self.get_gap_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            protocol::GET_TOP_LIMITATION_TOOL_NAME => {
                self.get_top_limitation_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            protocol::PREPARE_REPAIR_TOOL_NAME => {
                self.prepare_repair_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            protocol::GET_REPAIR_ATTEMPT_TOOL_NAME => {
                self.get_repair_attempt_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            protocol::GET_RECEIPT_STATUS_TOOL_NAME => {
                self.get_receipt_status_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            repair_card::GET_REPAIR_CARD_TOOL_NAME => {
                self.get_repair_card_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            super::attempt_inventory::TOOL_NAME => {
                self.list_repair_attempts_tool(request.arguments, max_envelope_bytes)
                    .await
            }
            // MCP: an unknown tool is a protocol error with Invalid Params
            // (-32602), not Method Not Found; the method `tools/call` exists.
            _other => Err(ErrorData::new(
                ErrorCode::INVALID_PARAMS,
                "unknown tool; available: ripr_workspace_status, ripr_refresh, ripr_list_gaps, ripr_get_gap, ripr_get_top_limitation, ripr_prepare_repair, ripr_get_repair_attempt, ripr_get_receipt_status, ripr_get_repair_card, ripr_list_repair_attempts",
                Some(serde_json::json!({
                    "available": [
                        protocol::STATUS_TOOL_NAME,
                        protocol::REFRESH_TOOL_NAME,
                        protocol::LIST_GAPS_TOOL_NAME,
                        protocol::GET_GAP_TOOL_NAME,
                        protocol::GET_TOP_LIMITATION_TOOL_NAME,
                        protocol::PREPARE_REPAIR_TOOL_NAME,
                        protocol::GET_REPAIR_ATTEMPT_TOOL_NAME,
                        protocol::GET_RECEIPT_STATUS_TOOL_NAME,
                        repair_card::GET_REPAIR_CARD_TOOL_NAME,
                        super::attempt_inventory::TOOL_NAME,
                    ]
                })),
            )),
        }
    }

    fn typed_failure(
        &self,
        failure: workspace::AttemptFailure,
        schema_version: &str,
    ) -> Result<CallToolResponse, ErrorData> {
        let result = protocol::tool_failure(&failure, schema_version)
            .map_err(|_error| ErrorData::internal_error("serialize typed failure", None))?;
        let mut result: CallToolResult = typed(result)?;
        result.result_type = Some(ResultType::COMPLETE);
        Ok(result.into())
    }

    /// Wrap a document in the tool envelope. The envelope builder measures
    /// the final form against the caller's id-aware response budget before
    /// it ships (#6021, #7768): an envelope over that budget fails closed
    /// with the typed `result_too_large` failure here — every tool
    /// advertises an `outputSchema`, so a text-only success without
    /// `structuredContent` is not a shippable outcome — and only a document
    /// whose complete envelope fits ships.
    fn bounded_tool_result(
        &self,
        document: Value,
        failure_version: &'static str,
        serialize_context: &'static str,
        recovery: &str,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        self.bounded_tool_result_flagged(
            document,
            failure_version,
            serialize_context,
            recovery,
            max_envelope_bytes,
            false,
        )
    }

    /// [`Self::bounded_tool_result`] with an explicit `isError`: a refused
    /// repair or a failed refresh keeps its typed document but is not a
    /// success on the wire.
    fn bounded_tool_result_flagged(
        &self,
        document: Value,
        failure_version: &'static str,
        serialize_context: &'static str,
        recovery: &str,
        max_envelope_bytes: usize,
        is_error: bool,
    ) -> Result<CallToolResponse, ErrorData> {
        let envelope = match protocol::tool_result_flagged(
            document,
            max_envelope_bytes,
            self.text_mode,
            is_error,
        ) {
            Ok(envelope) => envelope,
            Err(detail) => {
                let failure = workspace::AttemptFailure::new(
                    workspace::CODE_RESULT_TOO_LARGE,
                    format!("{serialize_context}: {detail}"),
                    recovery,
                );
                return self.typed_failure(failure, failure_version);
            }
        };
        self.bounded_tool_envelope(
            envelope,
            failure_version,
            serialize_context,
            recovery,
            max_envelope_bytes,
        )
    }

    /// The shared response bound for an already-built tool envelope, used
    /// by tools whose envelope comes from the protocol layer instead of
    /// [`tool_result_with`](protocol::tool_result_with). The budget is the caller's
    /// id-aware envelope budget (#7768), so the final re-measurement after
    /// a wrapper added text (the status recovery sentence) still cannot
    /// pass an envelope the wire would have to replace.
    fn bounded_tool_envelope(
        &self,
        envelope: Value,
        failure_version: &'static str,
        serialize_context: &'static str,
        recovery: &str,
        max_envelope_bytes: usize,
    ) -> Result<CallToolResponse, ErrorData> {
        let bytes = serde_json::to_vec(&envelope)
            .map_err(|_error| ErrorData::internal_error(serialize_context, None))?;
        if bytes.len() > max_envelope_bytes {
            let failure = workspace::AttemptFailure::new(
                workspace::CODE_RESULT_TOO_LARGE,
                format!(
                    "tool response is {} bytes; the id-aware MCP response envelope budget is {max_envelope_bytes} of the {}-byte bound",
                    bytes.len(),
                    super::MAX_RESPONSE_BYTES
                ),
                recovery,
            );
            return self.typed_failure(failure, failure_version);
        }
        let mut result: CallToolResult = typed(envelope)?;
        result.result_type = Some(ResultType::COMPLETE);
        Ok(result.into())
    }
}

fn optional_string_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
) -> Result<Option<String>, ErrorData> {
    let Some(arguments) = arguments else {
        return Ok(None);
    };
    match arguments.get(name) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(other) => Err(ErrorData::invalid_params(
            wrong_type_message(name, "a string", other),
            Some(serde_json::json!({ "argument": name, "expected": "string" })),
        )),
    }
}

/// A tool's optional `snapshot_id`: a string of the portable
/// `snapshot:sha256:<64 lowercase hex>` shape the server issues. A value of
/// any other shape can never name a snapshot, so it is a malformed argument
/// (`invalid_argument`) rather than a well-formed identity that merely is not
/// current (`stale_snapshot`). Resources keep their own stale handling.
fn optional_snapshot_id_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
) -> Result<Option<String>, ErrorData> {
    let Some(value) = optional_string_argument(arguments, "snapshot_id")? else {
        return Ok(None);
    };
    if workspace::is_snapshot_identity_wire(&value) {
        return Ok(Some(value));
    }
    // The form and the omit option come before the echoed preview: the
    // detail is bounded, and an escaped preview can fill that bound.
    Err(ErrorData::invalid_params(
        format!(
            "snapshot_id must be `snapshot:sha256:<64 lowercase hex characters>` as returned by ripr_refresh or ripr_workspace_status, or omit snapshot_id for the current snapshot; received \"{}\"",
            super::escape_echoed_argument(&value)
        ),
        Some(serde_json::json!({
            "argument": "snapshot_id",
            "expected": "snapshot:sha256:<64 lowercase hex characters>, or omit for the current snapshot",
        })),
    ))
}

/// The refusal sentence for a wrongly typed optional argument. Optional
/// arguments are omittable, not nullable (#7314), and a client that fills
/// every schema property sends `null` for the ones it has no value for, so the
/// null refusal names the fix: leave the argument out.
fn wrong_type_message(name: &str, expected: &str, value: &Value) -> String {
    if value.is_null() {
        format!("{name} must be {expected}, not null; omit {name} to use its default")
    } else {
        format!("{name} must be {expected}")
    }
}

/// The `file` filter as the workspace-relative path items are keyed by.
///
/// Items carry paths relative to the repository root, while an agent usually
/// holds the absolute path its editor or shell gave it. An absolute filter
/// can never equal, prefix or suffix a relative item path, so it used to
/// narrow to an empty page that reads like "no gaps in that file". An
/// absolute path under this workspace root is rewritten to its relative form
/// (lexically first, then on Unix through the filesystem so a symlinked
/// spelling of the canonical root still resolves); any other absolute path is refused
/// with the form to send. The refusal is the same whether or not the path
/// exists and never echoes a host path.
///
/// On Windows the root is the canonical analysis root, which is the verbatim
/// (`\\?\`-prefixed) form, while a client sends the plain drive spelling with
/// either separator, or the lower-case drive a VS Code URI carries. A
/// component-wise `strip_prefix` rejects all three, so the Windows rule
/// strips the root as text through the shared verbatim- and case-tolerant
/// owner, and a relative filter has `\` unified to the `/` item paths use
/// (#20653). Neither applies on Unix, where `\` is a file-name character.
fn workspace_relative_file_filter(
    file: String,
    root: Option<&std::path::Path>,
) -> Result<String, ErrorData> {
    workspace_relative_file_filter_on(file, root, cfg!(windows))
}

/// [`workspace_relative_file_filter`] with the host named, so the Windows
/// rule is tested on every host. With `windows` false this is the native
/// rule and never reads a Windows spelling.
fn workspace_relative_file_filter_on(
    file: String,
    root: Option<&std::path::Path>,
    windows: bool,
) -> Result<String, ErrorData> {
    let path = std::path::Path::new(&file);
    let absolute = if windows {
        crate::output::path::is_absolute_on(&file, true)
    } else {
        path.is_absolute()
    };
    if !absolute {
        return Ok(if windows {
            file.replace('\\', "/")
        } else {
            file
        });
    }
    let refuse = |message: &str| {
        ErrorData::invalid_params(
            message.to_string(),
            Some(serde_json::json!({
                "argument": "file",
                "expected": "path relative to the repository root",
            })),
        )
    };
    let relative = root.and_then(|root| {
        if windows {
            // Lexical only, like the native rule on this host: resolving a
            // caller path could contact a UNC share before containment is
            // known. A root-equal path strips to nothing and is refused
            // below as the root itself.
            let root_text = root.to_string_lossy();
            return crate::output::path::strip_windows_root_prefix_text(&root_text, &file)
                .map(PathBuf::from)
                .or_else(|| {
                    crate::output::path::strip_windows_root_prefix_text(
                        &root_text,
                        &format!("{file}/."),
                    )
                    .map(PathBuf::from)
                });
        }
        path.strip_prefix(root)
            .map(std::path::Path::to_path_buf)
            .ok()
            .or_else(|| resolved_below_root(path, root))
    });
    // A `..` segment could leave the root again and nothing resolves it here,
    // so only plain segments below the root count as inside.
    let relative = relative.filter(|relative| {
        relative.components().all(|component| {
            matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    });
    // Item paths are rendered by the shared stable-path owner (which escapes
    // a literal `%`), so the filter takes the same rendering to match them.
    let segments = relative.map(|relative| {
        crate::analysis::stable_path_text(&relative)
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .map(str::to_owned)
            .collect::<Vec<String>>()
    });
    match segments {
        None => Err(refuse(
            "file is an absolute path that does not resolve below this workspace root; send it relative to the repository root, for example \"src/lib.rs\", or omit file",
        )),
        Some(segments) if segments.is_empty() => Err(refuse(
            "file names the workspace root itself, which narrows nothing; omit file to list every item",
        )),
        Some(segments) => Ok(segments.join("/")),
    }
}

/// The filesystem spelling of `path` below `root`, for a root reached through
/// a symlink (macOS `/tmp`). Unix only: on Windows resolving a caller-supplied
/// path could contact a UNC share before containment is known, so an absolute
/// filter there is matched lexically or refused.
#[cfg(unix)]
fn resolved_below_root(path: &std::path::Path, root: &std::path::Path) -> Option<PathBuf> {
    let resolved = std::fs::canonicalize(path).ok()?;
    resolved
        .strip_prefix(root)
        .map(std::path::Path::to_path_buf)
        .ok()
}

#[cfg(not(unix))]
fn resolved_below_root(_path: &std::path::Path, _root: &std::path::Path) -> Option<PathBuf> {
    None
}

/// The source an omitted `ripr_refresh` `source` selects (#13096): the same
/// `app::diff_source` decision `ripr check` makes with no `--worktree` or
/// `--committed` flag. A clean or untracked-only tree, or a probe that could
/// not run, keeps committed history. The probe runs under the same
/// `RIPR_GIT_TIMEOUT` deadline as the refresh (#14386); an invalid value
/// selects under the default here and the refresh itself then fails closed
/// with `config_invalid`.
fn default_refresh_source(root: &std::path::Path) -> workspace::RefreshSource {
    let git_timeout = workspace::mcp_git_timeout()
        .unwrap_or_else(|_invalid| Some(crate::app::default_cli_git_timeout()));
    let selected = crate::app::diff_source::select_live_diff_source(
        root,
        crate::app::diff_source::DiffSourceRequest::Default,
        git_timeout,
    );
    if selected.is_working_tree() {
        workspace::RefreshSource::Worktree
    } else {
        workspace::RefreshSource::Committed
    }
}

/// The `ripr_refresh` `source` selector (#7357): `committed`, `worktree`, or
/// omitted (`None`, resolved by [`default_refresh_source`]). Any other value,
/// including an empty string, wrong case or a non-string, is invalid params;
/// nothing coerces.
fn refresh_source_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
) -> Result<Option<workspace::RefreshSource>, ErrorData> {
    match optional_string_argument(arguments, "source")?.as_deref() {
        None => Ok(None),
        Some(workspace::RefreshSource::COMMITTED_NAME) => {
            Ok(Some(workspace::RefreshSource::Committed))
        }
        Some(workspace::RefreshSource::WORKTREE_NAME) => {
            Ok(Some(workspace::RefreshSource::Worktree))
        }
        Some(_other) => Err(ErrorData::invalid_params(
            "source must be one of: committed, worktree",
            Some(serde_json::json!({
                "argument": "source",
                "expected": [
                    workspace::RefreshSource::COMMITTED_NAME,
                    workspace::RefreshSource::WORKTREE_NAME,
                ],
            })),
        )),
    }
}

/// A filter string (#7464): a non-empty JSON string. Empty strings stay
/// invalid params instead of silently matching nothing or everything.
fn optional_nonempty_string_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
) -> Result<Option<String>, ErrorData> {
    match optional_string_argument(arguments, name)? {
        Some(value) if value.is_empty() => Err(ErrorData::invalid_params(
            format!("{name} must be a non-empty string"),
            Some(serde_json::json!({ "argument": name, "expected": "non-empty string" })),
        )),
        other => Ok(other),
    }
}

/// An optional JSON boolean. Strings, integers and
/// nulls stay invalid params instead of silently coercing.
fn optional_bool_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
) -> Result<Option<bool>, ErrorData> {
    let Some(arguments) = arguments else {
        return Ok(None);
    };
    match arguments.get(name) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(other) => Err(ErrorData::invalid_params(
            wrong_type_message(name, "a boolean", other),
            Some(serde_json::json!({ "argument": name, "expected": "boolean" })),
        )),
    }
}

/// A paging offset (#6021): a JSON integer `>= 0`. Booleans, floats,
/// strings and negatives stay invalid params instead of silently coercing.
fn optional_nonnegative_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
) -> Result<Option<usize>, ErrorData> {
    optional_integer_argument(arguments, name, 0, u64::MAX)
}

/// A paging limit (#6021): a JSON integer `>= 1`. Production list tools use
/// the capped variant; this uncapped form pins the shared validator in tests.
#[cfg(test)]
fn optional_positive_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
) -> Result<Option<usize>, ErrorData> {
    optional_integer_argument(arguments, name, 1, u64::MAX)
}

/// The shared integer validator behind `offset` and `limit` (#9895). Every
/// refusal names the real constraint (a whole JSON integer from `minimum` to
/// the effective maximum: the declared maximum capped at this platform's
/// `usize::MAX`, so `data.maximum`, the message and the recovery never
/// disagree on a 32-bit build), why this value misses it, and a
/// `data.recovery`. A negative number, a non-number, a fractional or exponent-form number and an integer
/// past `u64::MAX` are different mistakes that used to share the single wrong
/// sentence "must be a non-negative integer". A JSON number that does not fit
/// `u64` reaches this adapter as a float, so `18446744073709551616` and `1e30`
/// are reported as too large instead of as non-integers.
fn optional_integer_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
    minimum: u64,
    maximum: u64,
) -> Result<Option<usize>, ErrorData> {
    optional_integer_argument_for_platform(
        arguments,
        name,
        minimum,
        maximum,
        u64::try_from(usize::MAX).unwrap_or(u64::MAX),
    )
}

/// The bound a request is actually held to: the declared maximum, never above
/// what the platform's `usize` can represent.
fn effective_integer_maximum(declared: u64, platform_max: u64) -> u64 {
    declared.min(platform_max)
}

/// `optional_integer_argument` with the platform's largest `usize` as a
/// parameter so the effective-bound behavior is testable on any target.
fn optional_integer_argument_for_platform(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
    minimum: u64,
    declared_maximum: u64,
    platform_max: u64,
) -> Result<Option<usize>, ErrorData> {
    let maximum = effective_integer_maximum(declared_maximum, platform_max);
    let Some(value) = arguments.as_ref().and_then(|arguments| arguments.get(name)) else {
        return Ok(None);
    };
    let expected = if maximum != u64::MAX {
        format!("integer at most {maximum}")
    } else if minimum == 0 {
        "non-negative integer".to_string()
    } else {
        "integer at least 1".to_string()
    };
    let refuse = |message: String, recovery: String| {
        ErrorData::invalid_params(
            message,
            Some(serde_json::json!({
                "argument": name,
                "expected": expected,
                "minimum": minimum,
                "maximum": maximum,
                "recovery": recovery,
            })),
        )
    };
    let in_range = format!("send {name} as an integer from {minimum} to {maximum}, or omit it");
    let Value::Number(number) = value else {
        let kind = match value {
            Value::String(_) => "a string",
            Value::Bool(_) => "a boolean",
            Value::Null => "null",
            Value::Array(_) => "an array",
            _ => "an object",
        };
        return Err(refuse(
            format!("{name} must be a whole JSON integer from {minimum} to {maximum}, not {kind}"),
            in_range,
        ));
    };
    let raw = if let Some(raw) = number.as_u64() {
        raw
    } else if number.as_i64().is_some() || number.as_f64().is_some_and(f64::is_sign_negative) {
        return Err(refuse(
            format!("{name} must be at least {minimum}; {number} is negative"),
            in_range,
        ));
    } else if number.as_f64().is_some_and(|float| {
        // `u64::MAX as f64` rounds up to 2^64, which no `u64` equals.
        float > maximum as f64 || (maximum == u64::MAX && float >= maximum as f64)
    }) {
        return Err(refuse(
            format!(
                "{name} is larger than the largest accepted integer {maximum}{}",
                if maximum == u64::MAX {
                    " (u64 maximum)"
                } else {
                    ""
                }
            ),
            format!(
                "{in_range}; a smaller value is enough because replies are byte-bounded and continuation walks the rest"
            ),
        ));
    } else {
        return Err(refuse(
            format!(
                "{name} must be a whole JSON integer from {minimum} to {maximum} without a fraction or exponent, not {number}"
            ),
            in_range,
        ));
    };
    if raw < minimum {
        return Err(refuse(
            format!("{name} must be at least {minimum}"),
            in_range,
        ));
    }
    if raw > maximum {
        return Err(refuse(
            format!("{name} must be at most {maximum}"),
            in_range,
        ));
    }
    // The effective maximum already caps at `usize::MAX`, so this checked
    // conversion cannot fail for an in-range value; it stays as the guard and
    // reports the same bound if it ever does.
    usize::try_from(raw).map(Some).map_err(|_error| {
        refuse(
            format!("{name} must be at most {maximum}"),
            in_range.clone(),
        )
    })
}

/// Protocol-level list pagination (#9895): these catalog lists are static and
/// small, so the server returns the complete list in one response and never
/// issues a `nextCursor`. A client-supplied cursor can only be stale or
/// fabricated; ignoring it would let an agent believe paging worked, so the
/// request fails closed with the recovery spelled out.
fn reject_pagination_cursor(
    params: Option<PaginatedRequestParams>,
    method: &str,
) -> Result<(), ErrorData> {
    if params
        .as_ref()
        .is_some_and(|params| params.cursor.is_some())
    {
        return Err(pagination_cursor_error(method));
    }
    Ok(())
}

fn pagination_cursor_error(method: &str) -> ErrorData {
    ErrorData::invalid_params(
        format!(
            "{method} does not paginate: this server returns the complete list in one response and never issues a nextCursor; drop the cursor argument"
        ),
        Some(serde_json::json!({
            "argument": "cursor",
            "expected": "omit; the complete list fits one page",
        })),
    )
}

/// A paging limit with a typed row cap: a JSON integer `>= 1` and `<= max`.
/// A request above the cap is refused (an `invalid_argument` tool failure at
/// the call boundary, #11621) instead of being silently clamped, so the typed `page.limit` echo always names a
/// limit the server actually honors (#8735).
fn optional_capped_page_limit(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
    max: usize,
) -> Result<Option<usize>, ErrorData> {
    optional_integer_argument(arguments, name, 1, u64::try_from(max).unwrap_or(u64::MAX))
}

/// Resolve one captured resource-id segment through an exact-id lookup with
/// the #8736 URI-decoding rules and the collision fail-closed follow-up:
///
/// - the raw capture is tried first (legacy raw URI support);
/// - when the raw capture misses with `item_not_found`, the segment decodes
///   once and the decoded form is tried instead;
/// - when the raw capture succeeds *and* the segment also decodes to a
///   different existing id, both spellings name two distinct items (for
///   example `a%20b.py` raw versus `a b.py` decoded), so the route fails
///   closed with `id_ambiguous` instead of silently picking one — the wire
///   form cannot say which file the client meant.
///
/// Recovery for every ambiguous or unresolved read names the equivalent
/// tool route, which takes the canonical id as a plain JSON string with no
/// URI encoding.
fn resource_id_document<T>(
    captured: &str,
    lookup: impl Fn(&str) -> Result<T, workspace::AttemptFailure>,
) -> Result<T, workspace::AttemptFailure> {
    match lookup(captured) {
        Ok(document) => {
            if let Some(decoded) = gaps::percent_decode_resource_id(captured)
                && lookup(&decoded).is_ok()
            {
                return Err(workspace::AttemptFailure::new(
                    workspace::CODE_ID_AMBIGUOUS,
                    format!(
                        "the resource id is ambiguous: the captured segment resolves both as sent ({captured}) and as its percent-decoded form ({decoded}), which name two distinct canonical items"
                    ),
                    "read the item through the equivalent tool (ripr_get_gap or ripr_get_repair_card) with the canonical_id as a plain JSON string, which carries no URI encoding",
                ));
            }
            Ok(document)
        }
        Err(failure) if failure.code == workspace::CODE_ITEM_NOT_FOUND => {
            match gaps::percent_decode_resource_id(captured) {
                Some(decoded) => lookup(&decoded),
                None => Err(failure),
            }
        }
        Err(failure) => Err(failure),
    }
}

/// Diagnostic-only bound: validation always compares the complete key.
const MAX_ARGUMENT_NAME_PREVIEW_CHARS: usize = 128;

/// The declared input schemas set `additionalProperties: false`; the adapter
/// enforces the same bound at the dispatch edge instead of trusting the SDK
/// or the client to reject unknown argument names.
fn reject_unknown_arguments(
    arguments: &Option<serde_json::Map<String, Value>>,
    allowed: &[&str],
) -> Result<(), ErrorData> {
    let Some(arguments) = arguments else {
        return Ok(());
    };
    for name in arguments.keys() {
        if !allowed.contains(&name.as_str()) {
            // Validate the full key, but never copy an input-sized key into
            // failure data: the response cap is smaller than the input cap.
            // Bound on Unicode scalar boundaries before Debug/JSON escaping.
            let mut chars = name.chars();
            let preview: String = chars
                .by_ref()
                .take(MAX_ARGUMENT_NAME_PREVIEW_CHARS)
                .collect();
            let truncated = chars.next().is_some();
            let mut data = serde_json::json!({ "argument": preview, "allowed": allowed });
            let detail = if truncated {
                data["argument_truncated"] = serde_json::json!(true);
                data["argument_bytes"] = serde_json::json!(name.len());
                // Put the remedy before the preview so escaped characters
                // cannot displace it from the bounded human detail.
                format!("unknown argument (name truncated; allowed: {allowed:?}): {preview:?}")
            } else {
                format!("unknown argument {preview:?}; allowed: {allowed:?}")
            };
            return Err(ErrorData::invalid_params(detail, Some(data)));
        }
    }
    Ok(())
}

fn required_string_argument(
    arguments: &Option<serde_json::Map<String, Value>>,
    name: &str,
) -> Result<String, ErrorData> {
    // A required argument has no default to fall back to, so its wrong-type
    // refusal never borrows the optional parser's "omit it" sentence.
    let value = match arguments.as_ref().and_then(|arguments| arguments.get(name)) {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_other) => {
            return Err(ErrorData::invalid_params(
                format!("{name} must be a string"),
                Some(serde_json::json!({ "argument": name, "expected": "string" })),
            ));
        }
    };
    value.filter(|value| !value.is_empty()).ok_or_else(|| {
        ErrorData::invalid_params(
            format!("{name} is required and must be a non-empty string"),
            Some(serde_json::json!({ "argument": name, "expected": "non-empty string" })),
        )
    })
}

/// The typed failure for a rejected argument. `message` becomes `detail`;
/// the machine-readable `data` (`argument`, `expected`, `allowed`, ...) rides
/// through unchanged, and `data.recovery` (when the validator named one)
/// becomes the top-level `recovery` so the model reads one shape.
fn invalid_argument_failure(error: &ErrorData) -> workspace::AttemptFailure {
    let data = match &error.data {
        Some(data @ Value::Object(_)) => data.clone(),
        _ => serde_json::json!({}),
    };
    let recovery = data
        .get("recovery")
        .and_then(Value::as_str)
        .map_or_else(
            || {
                "correct the named argument as described in `detail` and `data` (see the tool's inputSchema) and call the tool again".to_string()
            },
            str::to_string,
        );
    workspace::AttemptFailure::new(
        workspace::CODE_INVALID_ARGUMENT,
        error.message.to_string(),
        recovery,
    )
    .with_data(data)
}

/// An unknown method can fit the input cap while its diagnostic exceeds the
/// response cap. Bound only the echo, after routing the complete method name.
fn unknown_method_error(method: &str) -> ErrorData {
    const MAX_METHOD_NAME_PREVIEW_CHARS: usize = 128;
    let mut chars = method.chars();
    let preview: String = chars.by_ref().take(MAX_METHOD_NAME_PREVIEW_CHARS).collect();
    let truncated = chars.next().is_some();
    let (message, data) = if truncated {
        (
            format!("Method not found: {preview} (name truncated)"),
            Some(serde_json::json!({
                "method": preview,
                "method_truncated": true,
                "method_bytes": method.len(),
            })),
        )
    } else {
        (format!("Method not found: {preview}"), None)
    };
    ErrorData::new(ErrorCode::METHOD_NOT_FOUND, message, data)
}

/// Failure schema version of each tool whose handler panics are contained at
/// the call boundary, `ripr_refresh` included: its `InFlightAttempt` guard
/// clears `in_flight` on unwind, so a glue panic leaves the session usable.
fn contained_tool_schema_version(name: &str) -> Option<&'static str> {
    match name {
        protocol::STATUS_TOOL_NAME => Some(workspace::SESSION_SCHEMA_VERSION),
        protocol::REFRESH_TOOL_NAME => Some(workspace::REFRESH_SCHEMA_VERSION),
        protocol::LIST_GAPS_TOOL_NAME => Some(gaps::GAP_LIST_SCHEMA_VERSION),
        protocol::GET_GAP_TOOL_NAME => Some(gaps::GAP_SCHEMA_VERSION),
        protocol::GET_TOP_LIMITATION_TOOL_NAME => Some(gaps::LIMITATION_SCHEMA_VERSION),
        protocol::PREPARE_REPAIR_TOOL_NAME => Some(repair::REPAIR_PACKET_SCHEMA_VERSION),
        protocol::GET_REPAIR_ATTEMPT_TOOL_NAME => Some(repair::REPAIR_ATTEMPT_SCHEMA_VERSION),
        protocol::GET_RECEIPT_STATUS_TOOL_NAME => Some(repair::RECEIPT_STATUS_SCHEMA_VERSION),
        repair_card::GET_REPAIR_CARD_TOOL_NAME => Some(repair_card::REPAIR_CARD_SCHEMA_VERSION),
        super::attempt_inventory::TOOL_NAME => Some(super::attempt_inventory::SCHEMA_VERSION),
        _ => None,
    }
}

fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, ErrorData> {
    serde_json::from_value(value)
        .map_err(|_error| ErrorData::internal_error("invalid status projection", None))
}

fn repair_document_from_session(
    session: &workspace::WorkspaceSession,
    target: repair::RepairDurableReadId<'_>,
    root: Option<&std::path::Path>,
    root_identity: Option<&str>,
) -> Result<Value, workspace::AttemptFailure> {
    match target {
        repair::RepairDurableReadId::Receipt(receipt_id) => {
            session.receipt_status_document(receipt_id, root, root_identity)
        }
        repair::RepairDurableReadId::Attempt(attempt_id) => {
            session.repair_attempt_document(attempt_id, root, root_identity)
        }
    }
}

async fn blocking_repair_read(
    read: impl FnOnce() -> Result<Value, workspace::AttemptFailure> + Send + 'static,
) -> Result<Value, workspace::AttemptFailure> {
    blocking_durable_worker(
        read,
        "durable repair read worker failed",
        "retry the exact attempt or receipt read",
    )
    .await
}

async fn blocking_durable_worker<T: Send + 'static>(
    read: impl FnOnce() -> Result<T, workspace::AttemptFailure> + Send + 'static,
    failure: &str,
    recovery: &str,
) -> Result<T, workspace::AttemptFailure> {
    tokio::task::spawn_blocking(read).await.map_err(|error| {
        workspace::AttemptFailure::new(
            workspace::CODE_ANALYSIS_FAILED,
            format!("{failure}: {error}"),
            recovery,
        )
    })?
}

impl ServerHandler for McpServer {
    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .cloned()
    }
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_instructions(protocol::INSTRUCTIONS)
        .with_server_info(Implementation::new("ripr", env!("CARGO_PKG_VERSION")))
    }
    /// The SDK decodes a request whose params fail typed validation as a
    /// custom request and the default answers `-32601` with only the method
    /// name. A method this server serves is not missing: report the shape
    /// violation as `-32602` so a client can tell a bad call from a bad
    /// method (#8504). `initialize` is served too: a repeated `initialize`
    /// without its required params is a params error, not a missing method.
    /// A method that is missing says so conventionally (`Method not found:`).
    async fn on_custom_request(
        &self,
        mut request: CustomRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        // #20567: the transport renames a malformed `tools/call` so the SDK
        // lets it reach this handler; give it its real name back. The SDK
        // moves a request's extensions into its context before dispatch.
        if request.method == super::transport::MALFORMED_TOOL_CALL_METHOD
            && context
                .extensions
                .get::<super::transport::MalformedToolCall>()
                .is_some()
        {
            request.method = "tools/call".to_owned();
        }
        if matches!(
            request.method.as_str(),
            "tools/list" | "prompts/list" | "resources/list" | "resources/templates/list"
        ) && request
            .params
            .as_ref()
            .and_then(|params| params.get("cursor"))
            .is_some_and(|cursor| !cursor.is_null() && !cursor.is_string())
        {
            return Err(pagination_cursor_error(&request.method));
        }
        const SERVED_METHODS: [&str; 9] = [
            "initialize",
            "server/discover",
            "completion/complete",
            "tools/call",
            "tools/list",
            "resources/read",
            "resources/list",
            "resources/templates/list",
            "prompts/list",
        ];
        if SERVED_METHODS.contains(&request.method.as_str()) {
            let message = if request.method == "initialize" {
                // The same description the pre-handshake path gives, so a
                // repeated malformed `initialize` names its bad field too.
                super::transport::describe_malformed_initialize(request.params.as_ref())
                    .unwrap_or_else(|| {
                        "invalid params for `initialize`: expected `protocolVersion`, `capabilities` and `clientInfo`"
                            .to_owned()
                    })
            } else {
                match request.method.as_str() {
                    "tools/call" => "invalid params for `tools/call`: `name` (string) is required and `arguments`, when present, must be an object".to_owned(),
                    "resources/read" => "invalid params for `resources/read`: `uri` (string) is required".to_owned(),
                    other => format!("invalid params for `{other}`"),
                }
            };
            return Err(ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "method": request.method })),
            ));
        }
        Err(unknown_method_error(&request.method))
    }
    async fn list_tools(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        #[cfg(test)]
        super::panic_containment::injected_tool_panic::fire(
            self.analysis_root.as_deref(),
            "tools/list",
        );
        reject_pagination_cursor(params, "tools/list")?;
        Ok(self.tools.clone())
    }
    async fn list_prompts(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        // #9895: the SDK default returns an empty catalog and would silently
        // ignore a client-supplied cursor; the static catalog rule is the
        // same one tools/list and resources/list enforce.
        reject_pagination_cursor(params, "prompts/list")?;
        Ok(ListPromptsResult::default())
    }
    async fn list_resources(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        reject_pagination_cursor(params, "resources/list")?;
        Ok(self.resources.clone())
    }
    async fn list_resource_templates(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        reject_pagination_cursor(params, "resources/templates/list")?;
        Ok(self.resource_templates.clone())
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // Every producer measures against this one id-aware budget (#7768):
        // the response bound minus the JSON-escaped request id of the call
        // being answered minus the fixed outer reserve.
        let max_envelope_bytes = super::outer_envelope_budget(&context.id);
        let beside_running = context
            .extensions
            .get::<super::transport::BesideRunningRefresh>()
            .is_some();
        BESIDE_RUNNING_REFRESH
            .scope(
                beside_running,
                TOOL_CALL_REQUEST_ID.scope(
                    context.id.clone(),
                    self.call_tool_contained(request, max_envelope_bytes),
                ),
            )
            .await
    }
    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        // The same id-aware budget the tool path uses (#7768): a resource
        // read answers one request whose echoed id rides the same wire cap.
        let max_envelope_bytes = super::outer_envelope_budget(&context.id);
        #[cfg(test)]
        super::panic_containment::injected_tool_panic::fire(
            self.analysis_root.as_deref(),
            "resources/read",
        );
        self.dispatch_resource_read(&request, max_envelope_bytes)
            .await
    }
}

impl McpServer {
    #[cfg(test)]
    pub(super) async fn read_resource_uri_for_test(
        &self,
        uri: &str,
    ) -> Result<ReadResourceResponse, ErrorData> {
        self.dispatch_resource_read(
            &ReadResourceRequestParams::new(uri),
            super::MAX_RESPONSE_BYTES,
        )
        .await
    }

    async fn dispatch_resource_read(
        &self,
        request: &ReadResourceRequestParams,
        max_envelope_bytes: usize,
    ) -> Result<ReadResourceResponse, ErrorData> {
        // The well-known status resource gets the same one-trailing-slash
        // tolerance the id routes normalize (#9895); the id parsers trim
        // their own captures, so `uri` is used only for this exact match.
        let uri = gaps::trim_one_trailing_slash(&request.uri);
        if uri == protocol::STATUS_RESOURCE_URI {
            let session = self.session.lock().await;
            let result = protocol::status_resource_result(
                &self.status,
                &session,
                &self.profile,
                super::MAX_MESSAGE_BYTES,
                super::MAX_RESPONSE_BYTES,
            )
            .map_err(|_error| ErrorData::internal_error("serialize workspace status", None))?;
            let bytes = serde_json::to_vec(&result)
                .map_err(|_error| ErrorData::internal_error("serialize resource", None))?
                .len();
            if bytes > max_envelope_bytes {
                return Err(resource_budget_failure(
                    bytes,
                    max_envelope_bytes,
                    workspace::RECOVERY_STATUS_TOO_LARGE,
                ));
            }
            let result: ReadResourceResult = typed(result)?;
            return Ok(ReadResourceResult::new(result.contents)
                .with_ttl_ms(0)
                .with_cache_scope(CacheScope::Private)
                .into());
        }
        if let Some(snapshot_id) = gaps::snapshot_resource_id(&request.uri) {
            let session = self.session.lock().await;
            return match session.snapshot_document(snapshot_id.as_ref()) {
                Ok(document) => self.resource_result(
                    document,
                    &request.uri,
                    workspace::RECOVERY_SNAPSHOT_TOO_LARGE,
                    max_envelope_bytes,
                ),
                Err(failure) => Err(resource_failure(
                    "snapshot",
                    &failure,
                    session
                        .last_good
                        .as_ref()
                        .map(|snapshot| snapshot.snapshot_id.as_str()),
                )),
            };
        }
        // A canonical id may itself end in `/limitation`; an existing item with
        // that exact id keeps the plain gap route (checked before the suffix
        // is stripped), so the limitation route never shadows a real item.
        if let Some(canonical_id) = gaps::limitation_resource_id(&request.uri)
            && !self
                .session
                .lock()
                .await
                .has_current_item(gaps::gap_resource_id(&request.uri).unwrap_or_default())
        {
            return self
                .get_limitation_resource(&request.uri, canonical_id, max_envelope_bytes)
                .await;
        }
        if let Some(canonical_id) = gaps::gap_resource_id(&request.uri) {
            return self
                .get_gap_resource(&request.uri, canonical_id, max_envelope_bytes)
                .await;
        }
        if let Some(attempt_id) = repair::repair_attempt_resource_id(&request.uri) {
            return match self
                .repair_read_document(repair::RepairDurableReadId::Attempt(attempt_id))
                .await
            {
                Ok(document) => self.resource_result(
                    document,
                    &request.uri,
                    workspace::RECOVERY_REPAIR_TOO_LARGE,
                    max_envelope_bytes,
                ),
                Err(failure) => Err(resource_failure("repair-attempt", &failure, None)),
            };
        }
        if let Some(receipt_wire) = repair::receipt_resource_wire(&request.uri) {
            let receipt_id = match crate::domain::ReceiptId::parse(receipt_wire) {
                Ok(id) => id,
                Err(_) => {
                    return Err(resource_failure(
                        "receipt",
                        &repair::unknown_attempt_identity(
                            receipt_wire,
                            self.analysis_root.is_some(),
                        ),
                        None,
                    ));
                }
            };
            return match self
                .repair_read_document(repair::RepairDurableReadId::Receipt(&receipt_id))
                .await
            {
                Ok(document) => self.resource_result(
                    document,
                    &request.uri,
                    workspace::RECOVERY_REPAIR_TOO_LARGE,
                    max_envelope_bytes,
                ),
                Err(failure) => Err(resource_failure("receipt", &failure, None)),
            };
        }
        if let Some(item_id) = repair_card::repair_card_resource_id(&request.uri) {
            let session = self.session.lock().await;
            let root = self.analysis_root.clone();
            let result = resource_id_document(item_id, |id| {
                session.repair_card_document(id, None, root.as_deref())
            });
            return match result {
                Ok(document) => self.resource_result(
                    document,
                    &request.uri,
                    workspace::RECOVERY_REPAIR_TOO_LARGE,
                    max_envelope_bytes,
                ),
                Err(failure) => Err(resource_failure("repair-card", &failure, None)),
            };
        }
        let resource_templates = [
            protocol::SNAPSHOT_RESOURCE_TEMPLATE,
            protocol::GAP_RESOURCE_TEMPLATE,
            protocol::LIMITATION_RESOURCE_TEMPLATE,
            repair::REPAIR_ATTEMPT_TEMPLATE,
            repair::RECEIPT_TEMPLATE,
            repair_card::REPAIR_CARD_TEMPLATE,
        ];
        Err(ErrorData::resource_not_found(
            format!(
                "unknown resource; available: {}; templates: {}",
                protocol::STATUS_RESOURCE_URI,
                resource_templates.join(", ")
            ),
            Some(serde_json::json!({
                "available": [protocol::STATUS_RESOURCE_URI],
                "resource_templates": resource_templates,
            })),
        ))
    }

    fn resource_result(
        &self,
        document: Value,
        uri: &str,
        recovery: &str,
        max_envelope_bytes: usize,
    ) -> Result<ReadResourceResponse, ErrorData> {
        // Resource payloads serialize compact, the same encoding tool
        // payloads use (`bounded_tool_envelope`): a resource is LLM-facing
        // text, and pretty-print inflation spends tokens on whitespace a
        // JSON parser discards. Tool/resource equivalence (#7145) stays
        // pinned over the parsed document, never over the wire bytes.
        let text = serde_json::to_string(&document)
            .map_err(|_error| ErrorData::internal_error("serialize resource", None))?;
        let envelope = json_envelope(uri, text);
        let bytes = serde_json::to_vec(&envelope)
            .map_err(|_error| ErrorData::internal_error("serialize resource", None))?
            .len();
        if bytes > max_envelope_bytes {
            return Err(resource_budget_failure(bytes, max_envelope_bytes, recovery));
        }
        let result: ReadResourceResult = typed(envelope)?;
        Ok(ReadResourceResult::new(result.contents)
            .with_ttl_ms(0)
            .with_cache_scope(CacheScope::Private)
            .into())
    }
}

/// The typed resource refusal for an envelope that cannot fit the caller's
/// id-aware response budget (#7768): the same `result_too_large` code and
/// per-surface recovery the tool path returns, rendered through the
/// standard resource failure shape.
fn resource_budget_failure(bytes: usize, max_envelope_bytes: usize, recovery: &str) -> ErrorData {
    let failure = workspace::AttemptFailure::new(
        workspace::CODE_RESULT_TOO_LARGE,
        format!(
            "resource response is {bytes} bytes; the id-aware MCP response envelope budget is {max_envelope_bytes} of the {}-byte bound",
            super::MAX_RESPONSE_BYTES
        ),
        recovery,
    );
    resource_failure("bounded", &failure, None)
}

fn json_envelope(uri: &str, text: String) -> Value {
    serde_json::json!({
        "contents": [{
            "uri": uri,
            "mimeType": "application/json",
            "text": text
        }]
    })
}

/// Typed resource-failure semantics with the typed failure as data: the
/// message stays bounded and human-readable, and `data.code` carries the
/// typed state (`no_snapshot`, `stale_snapshot`, `item_not_found`, …).
///
/// #9854: the JSON-RPC code now categorizes the failure instead of reading
/// "not found" for every kind. Identity misses — the requested id does not
/// exist (`item_not_found`, `attempt_not_found`) — keep ResourceNotFound
/// (`-32002`, upgraded to `-32602` for 2026-07-28 peers by the SDK, keeping
/// `current_snapshot_id` disclosure). Every other kind is a server state or
/// a bound, not an identity claim: `no_snapshot`, `stale_snapshot`,
/// `analysis_in_flight`, `workspace_unavailable`, `result_too_large`,
/// `attempt_invalid`, `superseded`, `seam_not_found`, … answer InternalError
/// (`-32603`), the closest standard JSON-RPC code, with the same `data`
/// payload and the same human sentence. `data.code` stays the stable
/// machine signal for existing clients, so a client branching on the
/// JSON-RPC code no longer mistakes a retryable state for a missing
/// namespace.
fn resource_failure(
    kind: &str,
    failure: &workspace::AttemptFailure,
    current_snapshot_id: Option<&str>,
) -> ErrorData {
    let mut data = serde_json::json!({
        "code": failure.code,
        "recovery": failure.recovery,
        "detail": failure.detail,
        "failure": failure.value(),
    });
    if let Some(snapshot_id) = current_snapshot_id {
        data["current_snapshot_id"] = Value::from(snapshot_id);
    }
    let message = format!("unavailable {kind} resource: {}", failure.code);
    match failure.code {
        workspace::CODE_ITEM_NOT_FOUND | repair::CODE_ATTEMPT_NOT_FOUND => {
            ErrorData::resource_not_found(message, Some(data))
        }
        _ => ErrorData::internal_error(message, Some(data)),
    }
}

/// Serve adapter that answers `ping` by method name on an `initialize`
/// session. The pinned SDK treats a post-init ping whose `params._meta`
/// names `2026-07-28` as a discovery-lifecycle request and replies
/// `-32601`; pre-init ping already bypasses that match. Discovery sessions
/// keep ping as method-not-found.
pub(super) struct InitializeSessionService {
    inner: McpServer,
    handshake_seen: AtomicBool,
}

impl InitializeSessionService {
    pub(super) fn new(
        status: WorkspaceStatus,
        analysis_root: Option<PathBuf>,
    ) -> Result<Self, ErrorData> {
        Ok(Self {
            inner: McpServer::new(status, analysis_root)?,
            handshake_seen: AtomicBool::new(false),
        })
    }
    /// The flag the transport reads when it admits a repeated refresh.
    pub(super) fn attempt_running(&self) -> Arc<AtomicBool> {
        self.inner.attempt_running.clone()
    }
    /// The slot the transport cancels the running attempt through (#18022).
    pub(super) fn attempt_cancel(&self) -> super::transport::AttemptCancel {
        self.inner.attempt_cancel.clone()
    }
}

fn initialize_session_answers_ping(context: &RequestContext<RoleServer>) -> bool {
    context
        .peer
        .peer_info()
        .is_some_and(|info| info.protocol_version.has_initialize())
}

async fn answer_initialize_session_ping(
    handler: &McpServer,
    context: RequestContext<RoleServer>,
) -> Result<ServerResult, ErrorData> {
    if !initialize_session_answers_ping(&context) {
        return Err(ErrorData::method_not_found::<PingRequestMethod>());
    }
    let mut result = handler.ping(context).await.map(ServerResult::empty)?;
    // Initialize peers are older than `2026-07-28`; keep the empty `{}`
    // wire shape the existing stdio ping control asserts.
    result.strip_result_type_for_legacy_peer();
    Ok(result)
}

/// The pinned SDK answers a method it can type but this server does not
/// serve (`prompts/get`, `logging/setLevel`, `resources/subscribe`, the task
/// methods, a discovery-session `ping`) with a `-32601` whose whole message is
/// the bare method name. Give those the same `Method not found: <method>`
/// wording as a method the SDK cannot type (#14186). Only that exact SDK
/// shape is rewritten: the code is unchanged, and an error that already
/// carries a message or data of its own passes through.
fn name_missing_method(error: ErrorData, method: &str) -> ErrorData {
    if error.code == ErrorCode::METHOD_NOT_FOUND && error.message == method && error.data.is_none()
    {
        unknown_method_error(method)
    } else {
        error
    }
}

impl InitializeSessionService {
    async fn route_request(
        &self,
        request: ClientRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<ServerResult, ErrorData> {
        if matches!(request, ClientRequest::PingRequest(_)) {
            return answer_initialize_session_ping(&self.inner, context).await;
        }
        if matches!(request, ClientRequest::InitializeRequest(_))
            && self.handshake_seen.swap(true, Ordering::SeqCst)
        {
            // The first `initialize` is the handshake itself and flows
            // through this adapter; any later one is a lifecycle violation
            // on a live session, not a missing method (#9895).
            return Err(ErrorData::invalid_request(
                ALREADY_INITIALIZED_MESSAGE,
                None,
            ));
        }
        contain_request(<McpServer as rmcp::Service<RoleServer>>::handle_request(
            &self.inner,
            request,
            context,
        ))
        .await
    }
}

impl rmcp::Service<RoleServer> for InitializeSessionService {
    async fn handle_request(
        &self,
        request: ClientRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<ServerResult, ErrorData> {
        let method = request.method().to_owned();
        self.route_request(request, context)
            .await
            .map_err(|error| name_missing_method(error, &method))
    }

    async fn handle_notification(
        &self,
        notification: ClientNotification,
        context: NotificationContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        <McpServer as rmcp::Service<RoleServer>>::handle_notification(
            &self.inner,
            notification,
            context,
        )
        .await
    }

    fn get_info(&self) -> ServerConfig {
        ServerHandler::get_info(&self.inner)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        <McpServer as rmcp::Service<RoleServer>>::supported_protocol_versions(&self.inner)
    }
}

/// Contains a panic in the glue of a post-handshake request (`tools/list`,
/// `resources/read`; tool calls are also contained per tool) as a typed
/// `analysis_failed` JSON-RPC error instead of ending the stdio session
/// (#11116). The payload is not echoed.
async fn contain_request(
    request: impl std::future::Future<Output = Result<ServerResult, ErrorData>>,
) -> Result<ServerResult, ErrorData> {
    match super::panic_containment::ContainPanic::new(request).await {
        Ok(result) => result,
        Err(super::panic_containment::Panicked) => {
            let failure = workspace::AttemptFailure::new(
                workspace::CODE_ANALYSIS_FAILED,
                "ripr hit an internal error while serving the request and contained it; the server is still running",
                "retry the request; if it repeats, restart `ripr mcp` and report the stderr panic message as a bug",
            );
            Err(resource_failure("request", &failure, None))
        }
    }
}

const ALREADY_INITIALIZED_MESSAGE: &str = "session already initialized: `initialize` is accepted once per connection; continue with the existing session or restart `ripr mcp --stdio`";

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tool_panic_tests.rs"]
mod tool_panic_tests;

#[cfg(test)]
#[path = "source_recovery_tests.rs"]
mod source_recovery_tests;

#[cfg(test)]
#[path = "worktree_custody_tests.rs"]
mod worktree_custody_tests;

#[cfg(test)]
#[path = "owner_opt_out_tests.rs"]
mod owner_opt_out_tests;

#[cfg(test)]
#[path = "stale_marker_tests.rs"]
mod stale_marker_tests;
