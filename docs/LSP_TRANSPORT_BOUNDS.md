# LSP Transport Bounds

Issue #2034. The bounded ingress/concurrency/egress policy for
`ripr lsp --stdio` and the evidence for each bound. The claim boundary is
narrow: this hardens the stdio transport against resource exhaustion and
malformed clients. It does not sandbox the operating system, prove
resistance to every denial-of-service technique, or authorize untrusted
network exposure.

## Enforcement points

tower-lsp-server 0.23 constructs its `LanguageServerCodec` inside
`Server::serve` and exposes no max-payload knob, so the framing cap cannot be
installed by configuring the codec. The sanctioned generic seam is
`Server::new(stdin, stdout, socket)`, which accepts any `AsyncRead + Unpin` /
`AsyncWrite` pair. ripr installs byte-transparent adapters there
(`crates/ripr/src/lsp/transport_bounds.rs`, wired in
`crates/ripr/src/lsp.rs::serve_streams`):

- `BoundedStdinReader` observes the `Content-Length` framing as bytes pass
  through (never modifying them) and trips on an oversized header block or an
  oversized declared `Content-Length`. A trip delivers one bounded
  `io::Error`; tokio-util's `FramedRead` fuses after the first decode error,
  so tower-lsp emits exactly one bounded `-32700` JSON-RPC response with a
  null id and the read loop ends — the same behavior class as a malformed
  frame (pinned in `crates/ripr/tests/lsp_lifecycle.rs` since #2030).
- `BoundedStdoutWriter` enforces the write-stall deadline below. On expiry it
  errors the write half and trips a shared session flag that wakes the stdin
  adapter to report EOF, so the server terminates cleanly instead of wedging
  on a dead reader.
- `Server::concurrency_level` is set explicitly so the in-flight request
  bound is owned and reviewed rather than inherited silently.

Typed payload bounds live in `crates/ripr/src/lsp/payload_bounds.rs` and run
at handler entry in `crates/ripr/src/lsp/backend.rs`, before any config load,
analysis, refresh scheduling, Git, filesystem, or subprocess work, and before
snapshot fast paths. Rejection is a bounded JSON-RPC `-32602`
(`InvalidParams`) error whose message names the bound — never attacker
input.

## Limits and how they were chosen

| Bound | Value | Justification |
| --- | --- | --- |
| Max message body (`Content-Length`) | 16 MiB | Largest legitimate ingress class is `didOpen`/`didSave` full document text; multi-MiB generated sources are plausible. Egress is independently bounded by the diagnostic budget (500 items / 64 KiB serialized caps in `lsp/diagnostic_budget.rs`), so ingress dominates; 16 MiB gives wide headroom while capping the bytes one frame can force the codec's read buffer to hold. |
| Max framing header block | 8 KiB | Legitimate headers are under ~100 bytes (`Content-Length` plus optional `Content-Type`); bounds a client streaming header bytes forever. |
| In-flight request concurrency | 4 | tower-lsp's own implicit default, made explicit. Must stay above 1 so the built-in `$/cancelRequest` notification and lifecycle messages stay serviceable under load. |
| Write-stall deadline | 120 s | Any successful write resets the clock; only a reader that has completely stopped draining stdout trips it. Converts a permanent bounded-memory wedge into clean process termination. |
| Server→client request liveness (#5278) | 30 s | One bound per outstanding ripr-issued client request (`workspace/configuration`, `client/registerCapability`, refresh/lens refresh requests, `workspace/workspaceFolders`). A client that never answers — a desynced or dead proxy — must not pin a handler task forever: after a framing violation the read loop has fused, so a response can never arrive, and an unbounded await left the sidecar alive but permanently silent mid-session. Expiry fails the one request through its ordinary error arm (logged, and the configuration pull records `ConfigPullState::Failed`); notifications are not requests and are bounded by the write-stall deadline instead. |
| `initialization_options` | 64 KiB (size estimate) | Only a handful of known keys are read (`lsp/config.rs`). |
| `previousResultIds` | 4096 entries; 4096 B/URI; 1024 B/value | One entry per tracked document must tolerate monorepo pull-diagnostic sessions; bounds the URI-set clone and per-document scan. |
| `executeCommand` arguments | 8 entries; 64 KiB total (size estimate) | Every RIPR command takes zero or one argument object; bounds all downstream identifiers (gap/seam/snapshot ids) transitively. |
| `ripr/listActionableItems` params | 16 KiB (size estimate) | The live handler reads no client-supplied fields (#1603); the bound caps the params blob as one opaque value at handler entry, before any snapshot access or early-return fast path. |
| JSON nesting depth | 128 | Enforced by serde_json's default recursion limit; the `unbounded_depth` feature is not enabled anywhere in the workspace. Over-deep bodies are bounded codec errors. |

Work-done progress creation uses that same 30-second request bound, but its
announcement runs separately from refresh completion (#9149). Tokens register
before announcement starts; terminal intent silences an unstarted token.
A late create success cannot begin a terminated token. Begin, report and end
notifications serialize per token, so one token's suspended send does not
hold another token's report or terminal removal. An already-started token
ends once, after its Begin. Terminal intent stays in the registry until
cleanup completes, so cancellation while waiting cannot drop the current or
unvisited drain records; retried cleanup retains custody. Late announcements
and reports check that intent before sending. Once a started token's End
send begins, an owned task retains its token lock and registry custody through
send completion even if its awaiting caller is canceled; retries wait for that
same send rather than enqueueing another End.
The full `end_all` drain still awaits in-flight notifications on the drained
tokens; this isolation does not establish a total shutdown latency bound.
Capability negotiation remains owned by
`ClientFeatureProfile` (#1971).

## Typed-size traversal work

The 64 KiB typed limits use the existing decoded-value estimate, not exact
serialized JSON bytes. Scalars retain their 16-byte allowance, strings and
keys contribute their UTF-8 byte lengths, and containers contribute their
entry counts. The limits are inclusive, and command arguments share one
budget rather than receiving a fresh budget per argument.

The validator stops at the first charge that cannot fit (#3844). Container
cardinality is checked before its children; an oversized object key skips
its value; a rejected argument skips all later arguments. It neither
serializes nor clones the payload. The existing depth guard is unchanged.

The payload-bound unit tests include a legacy-accounting parity oracle,
exact-limit and aggregate-limit controls, and test-only visit counters for
oversized containers, rejected array tails, object keys, and later command
arguments. These are deterministic work controls, not wall-clock thresholds,
and run in the existing Rust test lane without a new workflow.

This bounds avoidable typed-validation traversal only. JSON decoding,
already-allocated payload memory, value destruction, and transport delivery
remain separate costs; no end-to-end latency or peak-memory improvement is
claimed by these controls alone. Measured LSP envelopes remain #1578's scope.

## Composition with existing budget machinery

These bounds compose with, and do not duplicate, the existing authorities:

- expensive analysis work is already funneled through the refresh scheduler
  (`lsp/refresh_scheduler.rs`: one active attempt plus coalesced pending);
- egress payloads are bounded by the diagnostic budget
  (`lsp/diagnostic_budget.rs`) on two independent axes: a selection count
  (per document / per workspace) and a 64 KiB serialized-byte bound. The byte
  bound applies to every selected diagnostic — a lone diagnostic larger than
  the budget is omitted, never selected — and is re-applied to the complete
  per-document emitted list after the fallback disclosures and pull-only
  markers are added, so transport output cannot exceed it even when an exempt
  or omission item is present. When push delivery omits eligible diagnostics,
  it adds one informational `ripr-diagnostic-budget-omitted` summary for each
  affected document. The summary is delivery metadata outside the selection
  count and directs users to the governed retrieval route, while still
  counting against the serialized byte bound. The same typed limitation is
  appended on document and workspace pull diagnostics from the committed
  selection (#7770, #2596); packaged editor composition proof for Problems
  visibility remains separate from these server transport contracts; the
  passive `ripr-diagnostic-preview-withheld` Hint (#11296, #11798) does not
  consume a selection slot and is instead bounded by the producer (one marker
  per file; markers plus #13442 per-line rows share 50 per snapshot;
  RIPR-SPEC-0126), but it is still a diagnostic on the wire and counts against
  the serialized byte bound;
- hover and code-lens responses carry their own egress bounds because neither
  is part of the diagnostic budget: a hover is capped at
  `MAX_HOVER_SERIALIZED_BYTES` (16 KiB, with a visible truncation disclosure)
  and a code-lens response at `MAX_CODE_LENSES_PER_FILE` finding lenses plus
  one command-less disclosure lens naming the omitted count;
- cancellation is the tower-lsp built-in `$/cancelRequest` plus the ripr
  cancellation substrate (`analysis/cancellation.rs`), both of which stay
  serviceable because request concurrency is above 1;
- tower-lsp internally bounds queued request futures at 100 with read-loop
  backpressure — bounded, though the constant is not configurable without
  forking the transport.

## Named residuals

- **Recovery depends on whether a frame boundary exists (#14219).** A
  well-framed message whose body the codec refuses (not JSON, JSON that is
  not a JSON-RPC message, a lone surrogate escape such as a `didOpen` whose
  text `JSON.stringify` wrote as `"\ud800"`, or JSON nested past serde_json's
  recursion limit) gets the codec's own null-id `-32700` or `-32600` reply
  and the session keeps serving the next frame. `lsp/frame_recovery.rs`
  holds one whole frame (never more than the message cap, which is enforced
  upstream), checks it with the codec's own `Response | Request` decoding,
  passes accepted frames through byte for byte, and swaps a refused body for
  a private null-id request that `AnswerUndecodableMessages` answers before
  the language server sees it. Checking costs one extra parse per inbound
  frame. A header-level violation has no boundary to recover at: tokio-util
  fuses the framed stream after the first decode error, so a header without
  a parseable `Content-Length` or an ingress bound trip ends the session
  after one bounded `-32700`. That stop is deliberate ("terminate cleanly
  when framing cannot be recovered") and pinned by tests.
- **The session-end contract is uniform across lifecycle stages (#5278).**
  Any header-level framing violation — before `initialize`, after `initialized`, at any
  request — produces the same observable outcome: one bounded `-32700`
  response, then prompt session end and process exit (code 0; the pinned
  divergence from LSP §exit's non-zero recommendation is unchanged). Before
  #5278 the mid-session stage could wedge alive-but-silent: ripr's
  `initialized`/root-transition handlers awaited server→client requests with
  no timeout, the fused transport could never deliver their responses, and
  the outstanding handler tasks pinned tower-lsp-server's task pipeline.
  The server→client request liveness bound above removes that wedge; the
  documented recovery rule for any desynced transport is: **restart the
  process**. Because that exit is code 0, `ripr lsp --stdio` writes one
  stderr line naming it ("stopped while input was still open, typically
  after a message header it could not decode ... restart the language server")
  whenever the read loop stops while input is still open, so the client's
  server log shows why the session ended (#14219). That is a catch-all: a
  refused header or an oversized frame is the usual cause, but any other
  stop with input open (such as a failed write to the client) prints the
  same line. A closed input, the write-stall trip and `exit` stay silent.
- **Duplicate `Content-Length` headers are last-wins** in the vendored codec;
  `BoundedStdinReader` mirrors last-wins so both layers agree on which value
  governs the cap.
- **Header spellings the protocol allows are normalized (#20778).** The
  vendored codec matches header names case-sensitively, accepts a
  `Content-Type` charset only when spelled exactly `utf-8` or `utf8`
  (refusing one with no charset), and has room for two header lines, so a
  lowercase `content-length`, `charset=UTF-8`, a bare `Content-Type` or a
  third header ended the session. For a frame whose boundary is intact,
  `lsp/frame_recovery/headers.rs` hands the codec its `Content-Length`
  header only: names in any case, an absent or any-case UTF-8 charset and
  unknown headers are accepted. A conformant header block passes byte for
  byte; a line that is not `name: value`, a non-UTF-8 header line or a
  charset other than UTF-8 keeps its bytes and is refused as before. The
  header-block byte cap bounds the cost of extra headers.
- **`initialize.processId` is accepted but not monitored** (#2030). A dead
  client holding stdin open with output pending now trips the write-stall
  deadline; a fully idle half-open session is still only terminated by
  client EOF. Full lifecycle cleanup is #2030's scope.
- **The queued-future bound (100)** is a tower-lsp internal constant,
  bounded but not configurable without forking the transport.
- **`ripr/listActionableItems` is the one live `riprAgent/*` request** (#1603);
  its params blob is bounded at handler entry in `lsp/payload_bounds.rs`
  (16 KiB serialized estimate, rejected before any snapshot access). Any
  additional riprAgent handler must register its typed bounds there before
  it lands.
- **Slow-reader egress** cannot be given a per-message write deadline
  without forking the transport; the enforced posture is bounded memory
  (rendezvous response channel) plus the session-level write-stall trip.
- The LSP surface manifest gate (#1995) has not landed, so this document is
  the durable record of the limits; when the manifest exists these bounds
  should be represented there.

## Evidence

- `crates/ripr/src/lsp/transport_bounds.rs::tests` — adapter unit tests plus
  in-process end-to-end tests over the real `serve_streams` composition:
  an oversized frame yields one bounded `-32700` then a clean stop; a client
  that stops reading trips the write-stall deadline and ends the session
  instead of wedging it; and a mid-session framing violation with a
  `workspace/configuration` request left unanswered ends the session (#5278,
  the stage that previously wedged).
  `refused_header_is_the_only_ending_with_a_stderr_notice` pins which
  endings carry the stderr notice and that a refused well-framed body keeps
  the session serving (#14219).
- `crates/ripr/src/lsp/frame_recovery/tests.rs` — the frame-recovery
  adapter: accepted frames pass byte for byte, refused bodies are replaced
  with the codec's error class, header-level violations and truncated
  frames pass through unchanged, and one read never carries two frames.
- `crates/ripr/src/lsp/payload_bounds.rs::tests` — typed bound unit tests.
- `crates/ripr/tests/lsp_lifecycle.rs` section 9 (issue #2034) — real-binary
  adversarial cases: oversized declared `Content-Length` with no body,
  oversized header block, integer-overflow and negative `Content-Length`,
  deeply nested JSON, giant `previousResultIds` with duplicates, oversized
  result-id values, oversized `executeCommand` arguments (bytes and count),
  oversized `initialization_options` without session poisoning, a concurrent
  request burst with `$/cancelRequest`, and exit during request load. Each
  negative asserts a bounded response, no attacker echo, a responsive server
  afterwards (or prompt clean termination where framing cannot recover), and
  no orphan process.
