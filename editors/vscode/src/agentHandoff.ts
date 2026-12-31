/**
 * Clipboard and agent-handoff commands extracted from client.ts (#2541).
 */
import { promises as fs } from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { copiedProjectPytestCommand } from './projectPytest';
import {
  cockpitUnavailableMessage,
  interpretCockpitObjectResponse,
  type CockpitRequestAbsence,
  type CockpitRequestResult
} from './cockpitRequest';
import {
  hasUnsafeShellMetacharacter,
  redirectTargetIsRiprArtifact,
  splitStdoutRedirect,
  serverShellArg,
  isWindowsHost,
  rootedTestRunnerVerifyCommandIsSafe
} from './packetJson';
import type { RiprConfig } from './config';
import type { ResolvedServer } from './serverResolver';
import type { RiprFirstPrPacketStatus } from './firstPrProjection';
import type {
  RiprClientRuntime,
  RiprContextTarget,
  RiprSuggestedAssertionTarget,
  RiprTargetedTestBriefTarget,
  RiprRelatedTestTarget,
  RiprAgentLoopCommandTarget,
  RiprLanguageClient,
  RiprSetupStatus,
  RiprStatusContext,
  RiprReceiptArtifactStatus
} from './client';
import type { RiprActionableGapQueueState, RiprActionableGapQueueStatus } from './gapQueue';
import {
  blockedRepairStart,
  fixSiteTestName,
  REPAIR_START_ACTION_NAME,
  REPAIR_START_NEEDS_SETTINGS_REASON,
  settingsFallbackStartMessage,
  type BlockedRepairStart
} from './repairStart';
import { repairUnavailableMessage } from './repairUnavailableMessage';
import { receiptStatusReportLines, receiptStatusSummary } from './statusPlainLanguage';
import { contextMissMessage, nearestFindingLine, parseContextMiss, type ContextMiss } from './contextMiss';
import { commandAtCursor, isRiprFinding, riprDiagnosticsAtCursor, type CursorActionRequest } from './cursorActions';

export interface AgentHandoffHost {
  readonly runtime: RiprClientRuntime;
  readonly output: vscode.LogOutputChannel;
  getClient(): RiprLanguageClient | undefined;
  getServer(): ResolvedServer | undefined;
  getWorkspaceRoot(): string | undefined;
  getStartGeneration(): number;
  sessionRootBlocker(): string | undefined;
  getStatusKind(): string;
  getSetupStatus(): RiprSetupStatus;
  statusContext(): RiprStatusContext;
  refreshSetupStatusFiles(): Promise<void>;
  resolveServerForCommand(config: RiprConfig): Promise<ResolvedServer | undefined>;
  copyActionRootBlocker(targetUri?: vscode.Uri): string | undefined;
  activeDocumentRootBlocker(document: vscode.TextDocument): string | undefined;
  actionRootStillCurrent(
    generation: number,
    uri?: vscode.Uri,
    rootBlocker?: (targetUri?: vscode.Uri) => string | undefined
  ): boolean;
  workspaceFolderForUri(uri: vscode.Uri): vscode.WorkspaceFolder | undefined;
  warnWithOutput(message: string): void;
  setupRepairBlocker(): string | undefined;
  isRiprFileDocument(document: vscode.TextDocument): boolean;
  openRelatedTest(target?: RiprRelatedTestTarget): Promise<boolean>;
  tryStartSharedRepairBefore(
    editor: vscode.TextEditor,
    actions: Array<vscode.CodeAction | vscode.Command>
  ): Promise<boolean>;
}

const DIAGNOSTIC_SCOPED_COMMAND_GUIDANCE =
  'ripr targeted-test commands run from a ripr diagnostic: open a file with ripr diagnostics, use Quick Fix (Ctrl+. or Cmd+.) on one, and pick the targeted-test command from there.';

export { DIAGNOSTIC_SCOPED_COMMAND_GUIDANCE };

const AGENT_COMMAND_GUIDANCE =
  'ripr agent loop commands run from a ripr diagnostic: open a file with ripr diagnostics, use Quick Fix (Ctrl+. or Cmd+.) on one, and pick the agent command from there.';

/** What each agent-loop command copies, for a line that does not offer it. */
const AGENT_COMMAND_NOUNS: Readonly<Record<string, string>> = {
  'ripr.copyAgentRepairCommand': 'repair start command',
  'ripr.copyAgentPacketCommand': 'agent packet command',
  'ripr.copyAgentBriefCommand': 'agent brief command',
  'ripr.copyBeforeSnapshotCommand': 'before-snapshot command',
  'ripr.copyAfterSnapshotCommand': 'after-snapshot command',
  'ripr.copyAgentVerifyCommand': 'verify command',
  'ripr.copyAgentReceiptCommand': 'result record command',
};

interface StartRepairAction {
  title: string;
  command: vscode.Command;
  priority: number;
}

type WorkspaceCommandResponse = CockpitRequestAbsence | {
  kind: 'response';
  result: CockpitRequestResult<Record<string, unknown>>;
  isCurrent(): boolean;
};

function actionableGapQueueAllowsCurrentRepairPacket(queue: RiprActionableGapQueueStatus): boolean {
  return queue.state === 'topActionableGap'
    && Boolean(queue.canonicalGapId)
    && Boolean(queue.topRepair)
    && Boolean(queue.relatedTest)
    && Boolean(queue.verifyCommand)
    && Boolean(queue.receiptCommandOrPath)
    && queue.languageStatus !== 'disabled'
    && queue.languageStatus !== 'unavailable'
    && queue.languageStatus !== 'unsupported';
}

function actionableGapQueueCanBecomeStale(state: RiprActionableGapQueueState): boolean {
  return state === 'topActionableGap'
    || state === 'noAction'
    || state === 'reportOnly'
    || state === 'staticLimitOnly'
    || state === 'blocked';
}

function actionableGapQueueSuppressedMessage(queue: RiprActionableGapQueueStatus): string {
  switch (queue.state) {
    case 'missing':
      return 'ripr actionable gap queue is not generated for this workspace; use the ripr diagnostic hover and code actions for the current finding.';
    case 'malformed':
      return 'ripr actionable gap queue is malformed; repair packet actions are suppressed.';
    case 'unsupportedSchema':
      return 'ripr actionable gap queue schema is unsupported; repair packet actions are suppressed.';
    case 'wrongRoot':
      return 'ripr actionable gap queue belongs to another workspace; repair packet actions are suppressed.';
    case 'stale':
      return 'ripr actionable gap queue is stale; refresh saved-workspace evidence before copying repair packets.';
    case 'unsafePath':
      return 'ripr actionable gap queue contains an unsafe path; repair packet actions are suppressed.';
    case 'unsafeCommand':
      return 'ripr actionable gap queue contains an unsafe command; repair packet actions are suppressed.';
    case 'blocked':
      return 'ripr actionable gap queue is blocked by missing typed fields or producer limitations; repair packet actions are suppressed.';
    case 'reportOnly':
      return 'ripr actionable gap queue is report-only; no current repair packet is available.';
    case 'staticLimitOnly':
      return 'ripr actionable gap queue is static-limit-only; no current repair packet is available.';
    case 'noAction':
      return 'ripr actionable gap queue has no actionable gap; no current repair packet is available.';
    case 'noWorkspace':
      return 'Open a workspace before copying a ripr current repair packet.';
    case 'topActionableGap':
      return 'ripr actionable gap queue is missing required repair packet fields; repair packet actions are suppressed.';
  }
}

function currentRepairPacket(queue: RiprActionableGapQueueStatus): string {
  const lines = [
    'RIPR current repair packet',
    '',
    'Task',
    `Repair this one canonical gap: ${queue.canonicalGapId ?? 'unknown'}.`,
    '',
    'Context'
  ];
  pushOptionalLine(lines, 'Source', queue.sourceFile);
  pushOptionalLine(lines, 'Language', queue.languageStatus ? `${queue.language ?? 'unknown'} (${queue.languageStatus})` : queue.language);
  pushOptionalLine(lines, 'Evidence class', queue.evidenceClass);
  pushOptionalLine(lines, 'Actionability', queue.actionability);
  pushOptionalLine(lines, 'Changed behavior', queue.changedBehavior);
  pushOptionalLine(lines, 'Why this matters', queue.why);
  pushOptionalLine(lines, 'Missing check', queue.missingDiscriminator);
  pushOptionalLine(lines, 'Focused proof intent', queue.focusedProofIntent);
  pushOptionalLine(lines, 'Confidence basis', queue.confidenceBasis);
  lines.push(`Related test: ${queue.relatedTest ?? 'not provided by typed queue artifact'}`);
  lines.push('');
  lines.push('Repair');
  pushOptionalLine(lines, 'Repair kind', queue.topRepair);
  pushOptionalLine(lines, 'Target test type', queue.targetTestType);
  pushOptionalLine(lines, 'Target assertion or output proof', queue.assertionShape);
  lines.push('');
  lines.push('Verification');
  lines.push(`Run: ${queue.verifyCommand}`);
  lines.push('');
  lines.push('Receipt');
  lines.push(`Record: ${queue.receiptCommandOrPath}`);
  lines.push('');
  lines.push('Stop conditions');
  lines.push('- Stop if the queue artifact is stale, wrong-root, malformed, or missing this canonical gap id.');
  lines.push('- Stop if the related test or target assertion no longer matches the changed behavior.');
  lines.push('- Stop if the verify command cannot be run safely in the current workspace.');
  lines.push('');
  lines.push('Do not do');
  lines.push('- Do not broaden scope beyond this one gap.');
  lines.push('- Do not edit production code unless the focused test exposes a real issue.');
  lines.push('- Do not generate tests automatically, call providers, run mutation execution, or claim runtime adequacy.');
  lines.push('- Do not treat this advisory static packet as a gate decision, merge approval, or policy eligibility claim.');
  return lines.join('\n');
}

function actionableGapQueueAllowsRepoGapMap(queue: RiprActionableGapQueueStatus): boolean {
  return queue.state === 'topActionableGap'
    || queue.state === 'noAction'
    || queue.state === 'reportOnly'
    || queue.state === 'staticLimitOnly'
    || queue.state === 'blocked';
}

function actionableGapQueueRepoMapSuppressedMessage(queue: RiprActionableGapQueueStatus): string {
  switch (queue.state) {
    case 'missing':
      return 'ripr actionable gap queue is not generated for this workspace, so there is no repo gap map to copy.';
    case 'malformed':
      return 'ripr actionable gap queue is malformed; repo gap map is suppressed.';
    case 'unsupportedSchema':
      return 'ripr actionable gap queue schema is unsupported; repo gap map is suppressed.';
    case 'wrongRoot':
      return 'ripr actionable gap queue belongs to another workspace; repo gap map is suppressed.';
    case 'unsafePath':
      return 'ripr actionable gap queue contains an unsafe path; repo gap map is suppressed.';
    case 'unsafeCommand':
      return 'ripr actionable gap queue contains an unsafe command; repo gap map is suppressed.';
    case 'noWorkspace':
      return 'Open a workspace before copying a ripr repo gap map.';
    case 'stale':
      return 'ripr actionable gap queue is stale; refresh saved-workspace evidence before copying a repo gap map.';
    case 'topActionableGap':
    case 'noAction':
    case 'reportOnly':
    case 'staticLimitOnly':
    case 'blocked':
      return 'ripr repo gap map is unavailable for the current queue state.';
  }
}

function repoGapMap(
  queue: RiprActionableGapQueueStatus,
  receipt: RiprReceiptArtifactStatus,
  firstPr: RiprFirstPrPacketStatus
): string {
  const lines = [
    'RIPR repo gap map',
    '',
    'Scope',
    `Artifact: ${queue.relativePath}`,
    `Queue state: ${queue.state}`,
    `Actionable gaps: ${queue.actionableGaps ?? 0}`,
    `Report-only gaps: ${queue.reportOnlyGaps ?? 0}`,
    `Static-limit-only gaps: ${queue.staticLimitOnlyGaps ?? 0}`,
    '',
    'Top queue item'
  ];
  if (queue.state === 'topActionableGap') {
    pushOptionalLine(lines, 'Canonical gap id', queue.canonicalGapId);
    pushOptionalLine(lines, 'Changed behavior', queue.changedBehavior);
    pushOptionalLine(lines, 'Why this matters', queue.why);
    pushOptionalLine(lines, 'Repair kind', queue.topRepair);
    pushOptionalLine(lines, 'Missing check', queue.missingDiscriminator);
    pushOptionalLine(lines, 'Focused proof intent', queue.focusedProofIntent);
    pushOptionalLine(lines, 'Language', queue.languageStatus ? `${queue.language ?? 'unknown'} (${queue.languageStatus})` : queue.language);
    pushOptionalLine(lines, 'Related test', queue.relatedTest);
    pushOptionalLine(lines, 'Verify', queue.verifyCommand);
    pushOptionalLine(lines, 'Receipt command or path', queue.receiptCommandOrPath);
  } else {
    lines.push(`No top repair packet is available in state ${queue.state}.`);
    if (queue.detail) {
      lines.push(`Detail: ${queue.detail}`);
    }
  }
  lines.push('');
  lines.push('Receipt state');
  lines.push(`State: ${receipt.state}`);
  pushOptionalLine(lines, 'Movement', receipt.movement);
  pushOptionalLine(lines, 'Receipt spot', receipt.seamId);
  lines.push('');
  lines.push('First PR packet state');
  lines.push(`State: ${firstPr.state}`);
  pushOptionalLine(lines, 'First PR gap id', firstPr.canonicalGapId ?? firstPr.gapId);
  lines.push('');
  lines.push('Safe next commands');
  lines.push('- Refresh saved-workspace evidence before acting on stale queue state.');
  lines.push('- Regenerate actionable-gaps artifacts with the tooling that produced them.');
  lines.push('- Use ripr: Start or Continue Repair to work on a validated top actionable gap.');
  lines.push('');
  lines.push('Non-claims');
  lines.push('- This map is read-only orientation.');
  lines.push('- It is not a gate decision, merge approval, runtime proof, mutation proof, coverage claim, or policy eligibility claim.');
  return lines.join('\n');
}

function pushOptionalLine(lines: string[], label: string, value: string | undefined): void {
  if (value) {
    lines.push(`${label}: ${value}`);
  }
}
export function uriFromTarget(target: RiprContextTarget | undefined): vscode.Uri | undefined {
  if (!target?.uri) {
    return undefined;
  }
  try {
    return vscode.Uri.parse(target.uri);
  } catch {
    return undefined;
  }
}

export function lineFromTarget(target: RiprContextTarget | undefined): number | undefined {
  if (typeof target?.line !== 'number' || !Number.isFinite(target.line) || target.line < 1) {
    return undefined;
  }
  return Math.floor(target.line);
}
interface AgentLoopCommandContract {
  targetArtifact?: string;
  // The exact command the server renders from this payload (`loop_commands.rs`
  // with `shell_arg` quoting), without the redirect; `undefined` when the
  // payload cannot have produced one. Equality leaves no room for an extra
  // token such as `$(cmd)` (#4225).
  expectedBody?: (target: RiprAgentLoopCommandTarget, commandRoot: string) => string | undefined;
  // Labels the payload does not pin down are checked by `<rootedPrefix> --root
  // <root>` and substrings, where `<root>` is `.` or a selected workspace
  // spelling (#4001).
  rootedPrefix?: string;
  includes?: string[];
  // The body an older server renders, where it differs from `expectedBody`.
  legacyBody?: (target: RiprAgentLoopCommandTarget, commandRoot: string) => string | undefined;
  // How the command reaches `targetArtifact`. `redirect`: it ends in
  // `> <targetArtifact>`, anchored at the resolved `--root` since #3938.
  // `out`: it ends in `--out <targetArtifact>`, relative to `--root`, so the
  // directory is created (#20525); an older server's redirect is accepted too.
  // Gap commands set none of these: their record chooses the file, and the
  // gap branch checks it.
  delivery?: 'redirect' | 'out';
}

const AGENT_LOOP_COMMAND_CONTRACTS: Record<string, AgentLoopCommandContract> = {
  // The server offers the repair start only for a seam `agent repair` would
  // accept (the fail-closed repair-packet flip, RIPR-SPEC-0087 §8, plus a
  // test-surface target; #3906); the attempt is retained under
  // target/ripr/repair-attempts.
  agent_repair: {
    targetArtifact: 'target/ripr/repair-attempts',
    expectedBody: withSeamId((seamId, commandRoot) => `ripr agent repair --root ${commandRoot} --seam-id ${seamId} --phase before`)
  },
  agent_packet: {
    targetArtifact: 'target/ripr/agent/agent-packet.json',
    expectedBody: withSeamId((seamId, commandRoot) => `ripr agent packet --root ${commandRoot} --seam-id ${seamId} --json`),
    delivery: 'out'
  },
  agent_brief: {
    targetArtifact: 'target/ripr/agent/agent-brief.json',
    expectedBody: withSeamId((seamId, commandRoot) => `ripr agent brief --root ${commandRoot} --seam-id ${seamId} --json`),
    delivery: 'out'
  },
  // `ripr pilot` writes the before snapshot the verify command reads.
  before_snapshot: {
    targetArtifact: 'target/ripr/pilot/repo-exposure.json',
    expectedBody: beforeSnapshotBody
  },
  after_snapshot: {
    targetArtifact: 'target/ripr/pilot/after.repo-exposure.json',
    expectedBody: afterSnapshotBody,
    legacyBody: legacyAfterSnapshotBody,
    delivery: 'redirect'
  },
  agent_verify: {
    targetArtifact: 'target/ripr/agent/agent-verify.json',
    expectedBody: (_target, commandRoot) => `ripr agent verify --root ${commandRoot} --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json`,
    delivery: 'out'
  },
  agent_receipt: {
    targetArtifact: 'target/ripr/agent/agent-receipt.json',
    expectedBody: withSeamId((seamId, commandRoot) =>
      `ripr agent receipt --root ${commandRoot} --verify-json target/ripr/agent/agent-verify.json --seam-id ${seamId} --json --out target/ripr/agent/agent-receipt.json`
    )
  },
  gap_verify: {
    rootedPrefix: 'ripr agent verify',
    includes: ['--json']
  },
  gap_receipt: {
    rootedPrefix: 'ripr agent receipt',
    includes: ['--json']
  }
};

function withSeamId(
  render: (seamId: string, commandRoot: string) => string
): (target: RiprAgentLoopCommandTarget, commandRoot: string) => string | undefined {
  return (target, commandRoot) =>
    boundedPayloadString(target.seam_id) ? render(serverShellArg(target.seam_id), commandRoot) : undefined;
}

function beforeSnapshotBody(target: RiprAgentLoopCommandTarget, commandRoot: string): string | undefined {
  return snapshotMode(target) === undefined
    ? undefined
    : `ripr pilot --root ${commandRoot} --mode ${target.mode}`;
}

function snapshotMode(target: RiprAgentLoopCommandTarget): string | undefined {
  const mode = target.mode;
  return typeof mode === 'string' && ['instant', 'draft', 'fast', 'deep', 'ready'].includes(mode) ? mode : undefined;
}

// `editor_agent_commands`: the snapshot names no `--base`, because the before
// snapshot it is compared with records none (#20524).
function afterSnapshotBody(target: RiprAgentLoopCommandTarget, commandRoot: string): string | undefined {
  return afterSnapshotBodyWithBase(target, commandRoot, '');
}

// A server older than #20524 adds `--base` when the payload names one.
function legacyAfterSnapshotBody(target: RiprAgentLoopCommandTarget, commandRoot: string): string | undefined {
  if (!boundedPayloadString(target.base)) {
    return undefined;
  }
  return afterSnapshotBodyWithBase(target, commandRoot, ` --base ${serverShellArg(target.base)}`);
}

function afterSnapshotBodyWithBase(
  target: RiprAgentLoopCommandTarget,
  commandRoot: string,
  base: string
): string | undefined {
  const mode = snapshotMode(target);
  if (mode === undefined) {
    return undefined;
  }
  return `ripr check --root ${commandRoot}${base} --mode ${mode} --format repo-exposure-json`;
}

export function validatedAgentLoopCommand(
  target: RiprAgentLoopCommandTarget | undefined,
  redirectRoots: readonly string[]
): string | undefined {
  if (!target) {
    return undefined;
  }
  const label = typeof target?.label === 'string' ? target.label : '';
  const contract = AGENT_LOOP_COMMAND_CONTRACTS[label];
  if (!contract) {
    return undefined;
  }
  const command = typeof target?.command === 'string' ? target.command.trim() : '';
  if (!command || target.root !== '.') {
    return undefined;
  }
  if (
    contract.targetArtifact !== undefined &&
    (typeof target.target_artifact !== 'string' ||
      target.target_artifact !== contract.targetArtifact)
  ) {
    return undefined;
  }
  if (contract.expectedBody) {
    // LSP copy actions bind the selected absolute root in the command, even
    // though the payload keeps its portable root role (`"."`). Compare the
    // entire server-rendered body and, when present, its `--out` or redirect
    // against the SAME selected spelling. An absolute command with a relative
    // or other-root redirect is never equivalent (#4396).
    for (const { displayRoot, commandRoot } of selectedCommandRoots(redirectRoots)) {
      let body = command;
      if (contract.delivery !== undefined && contract.targetArtifact !== undefined) {
        const outTail = ` --out ${contract.targetArtifact}`;
        const redirectTail = ` > ${serverShellArg(
          `${displayRoot.replace(/\/$/, '')}/${contract.targetArtifact}`
        )}`;
        const tail = contract.delivery === 'out' && command.endsWith(outTail) ? outTail : redirectTail;
        if (!command.endsWith(tail)) {
          continue;
        }
        body = command.slice(0, -tail.length);
      }
      const bodies = [
        contract.expectedBody(target, commandRoot),
        contract.legacyBody?.(target, commandRoot)
      ];
      if (
        bodies.includes(body) &&
        !hasUnsafeShellMetacharacter(body.replace(`--root ${commandRoot}`, '--root .'), isWindowsHost())
      ) {
        return command;
      }
    }
    return undefined;
  }
  // Gap commands retain their separate, legacy prefix contract. Since #4001
  // the server binds the gap route's `--root .` to the selected workspace; the
  // legacy portable form is still accepted, without a redirect.
  const roots = [{ displayRoot: undefined, commandRoot: '.' }, ...selectedCommandRoots(redirectRoots)];
  const named = roots.find(({ commandRoot }) => {
    const prefix = `${contract.rootedPrefix ?? ''} --root ${commandRoot}`;
    return command === prefix || command.startsWith(`${prefix} `);
  });
  if (named === undefined) {
    if (label === 'gap_verify' && rootedTestRunnerVerifyCommandIsSafe(command, redirectRoots)) {
      return command;
    }
    return undefined;
  }
  // The root token is replaced by `.` before the redirect scan and the
  // metacharacter check, as for exact bodies, so a workspace path's quoted
  // `&`, `;` or `>` is not read as an operator.
  const split = splitStdoutRedirect(
    command.replace(`--root ${named.commandRoot}`, () => '--root .'),
    isWindowsHost()
  );
  if (split === undefined || hasUnsafeShellMetacharacter(split.body, isWindowsHost())) {
    return undefined;
  }
  // The one redirect the server anchors must write under the `target/ripr/`
  // of the same root the command names, so the command may name only one.
  if (
    split.tail !== undefined &&
    (named.displayRoot === undefined ||
      split.body.split('--root').length !== 2 ||
      !redirectTargetIsRiprArtifact(split.tail, named.displayRoot, isWindowsHost()))
  ) {
    return undefined;
  }
  // The scan left only quoted `>` in the body, such as a gap id that names
  // `amount>=threshold`. cmd.exe does not read a single quote as one, so on
  // Windows any `>` is still refused.
  if (
    (isWindowsHost() && split.body.includes('>')) ||
    !(contract.includes ?? []).every((expected) => split.body.includes(expected))
  ) {
    return undefined;
  }
  return command;
}

/**
 * The selected workspace spellings a bound command may name, each with the
 * `shell_arg` rendering the server writes after `--root`. Apostrophe and
 * backslash quoting is not portable across supported shells, so roots that
 * would need it, or that carry characters able to end or alter a quoted span,
 * are skipped.
 */
function selectedCommandRoots(
  redirectRoots: readonly string[]
): { displayRoot: string; commandRoot: string }[] {
  const roots: { displayRoot: string; commandRoot: string }[] = [];
  for (const root of redirectRoots) {
    if (!path.isAbsolute(root) || (process.platform !== 'win32' && root.includes('\\'))) {
      continue;
    }
    const displayRoot = path.normalize(root).replace(/\\/g, '/');
    if (/[\r\n\0\x60\\"'\u2018-\u201f]/.test(displayRoot)) {
      continue;
    }
    roots.push({ displayRoot, commandRoot: serverShellArg(displayRoot) });
  }
  return roots;
}

/**
 * Selected workspace spellings accepted for a bound command and redirect.
 * The server may render the real path when the workspace folder is a symlink.
 */
async function workspaceRedirectRoots(workspaceRoot: string | undefined): Promise<string[]> {
  if (!workspaceRoot) {
    return [];
  }
  try {
    return [workspaceRoot, await fs.realpath(workspaceRoot)];
  } catch {
    return [workspaceRoot];
  }
}

function boundedPayloadString(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.length <= 256;
}

function nearestGapDiagnostic(editor: vscode.TextEditor): vscode.Diagnostic | undefined {
  return nearestDiagnostic(editor, isRiprGapDiagnostic);
}

/**
 * The diagnostic Start Current Repair works from: the gap or seam diagnostic
 * under or nearest the selection (#13636). Seam diagnostics carry the
 * seam-bound repair start, so a Rust file with seam evidence and no gap
 * record still reaches the start (or its blocked reason).
 */
function nearestRepairDiagnostic(editor: vscode.TextEditor): vscode.Diagnostic | undefined {
  return nearestDiagnostic(
    editor,
    (diagnostic) => isRiprGapDiagnostic(diagnostic) || isRiprSeamDiagnostic(diagnostic)
  );
}

function nearestDiagnostic(
  editor: vscode.TextEditor,
  accept: (diagnostic: vscode.Diagnostic) => boolean
): vscode.Diagnostic | undefined {
  const position = editor.selection.active;
  return vscode.languages
    .getDiagnostics(editor.document.uri)
    .filter(accept)
    .map((diagnostic) => ({
      diagnostic,
      containsSelection: diagnostic.range.contains(position),
      lineDistance: Math.abs(diagnostic.range.start.line - position.line),
      characterDistance: Math.abs(diagnostic.range.start.character - position.character)
    }))
    .sort((left, right) =>
      Number(right.containsSelection) - Number(left.containsSelection) ||
      left.lineDistance - right.lineDistance ||
      left.characterDistance - right.characterDistance
    )[0]?.diagnostic;
}

/**
 * The ripr finding diagnostic (one carrying a `finding_id`, with no gap or
 * seam record) under or nearest the selection (#13636).
 */
function nearestFindingDiagnostic(editor: vscode.TextEditor): vscode.Diagnostic | undefined {
  return nearestDiagnostic(editor, isRiprFindingDiagnostic);
}

function rangeCoversLine(range: vscode.Range, line: number): boolean {
  return range.start.line <= line && line <= range.end.line;
}

/** The finding diagnostic whose range covers the cursor line, if any. */
function findingOnCursorLine(editor: vscode.TextEditor): vscode.Diagnostic | undefined {
  const line = editor.selection.active.line;
  return nearestDiagnostic(
    editor,
    (diagnostic) => isRiprFindingDiagnostic(diagnostic) && rangeCoversLine(diagnostic.range, line)
  );
}

/**
 * The related test a finding diagnostic names as its fix site: the server's
 * related-information row "Fix site: related test `name` ...". `undefined`
 * when the diagnostic has no such row.
 */
function fixSiteTestTarget(diagnostic: vscode.Diagnostic): RiprRelatedTestTarget | undefined {
  for (const row of diagnostic.relatedInformation ?? []) {
    const name = fixSiteTestName(row.message);
    if (name !== undefined) {
      return {
        uri: row.location.uri.toString(),
        line: row.location.range.start.line + 1,
        test_name: name,
      };
    }
  }
  return undefined;
}

/** Finding codes the server's repair start exists for (`is_actionable_gap_class`). */
const REPAIR_GAP_FINDING_CODES = new Set(['weakly_exposed', 'reachable_unrevealed', 'no_static_path']);

function isRiprFindingDiagnostic(diagnostic: vscode.Diagnostic): boolean {
  // Only the gap classes can carry a repair start; an `exposed` or
  // `*_unknown` finding has none for the server to explain.
  if (
    diagnostic.source !== 'ripr'
    || isRiprGapDiagnostic(diagnostic)
    || isRiprSeamDiagnostic(diagnostic)
    || !REPAIR_GAP_FINDING_CODES.has(diagnosticCodeText(diagnostic))
  ) {
    return false;
  }
  const data = (diagnostic as { data?: unknown }).data;
  return typeof data === 'object' && data !== null
    && typeof (data as { finding_id?: unknown }).finding_id === 'string';
}

function isRiprSeamDiagnostic(diagnostic: vscode.Diagnostic): boolean {
  return diagnostic.source === 'ripr' && diagnosticCodeText(diagnostic).startsWith('ripr-seam-');
}

/**
 * The LSP wire form of an editor diagnostic for a direct
 * `textDocument/codeAction` request (#13636). The server binds seam and gap
 * actions through `data`, which the language client keeps on the diagnostic
 * it published.
 */
function protocolDiagnostic(diagnostic: vscode.Diagnostic): Record<string, unknown> {
  const wire: Record<string, unknown> = {
    range: protocolRange(diagnostic.range),
    severity: diagnostic.severity + 1,
    message: diagnostic.message,
  };
  if (diagnostic.source !== undefined) {
    wire.source = diagnostic.source;
  }
  const code = diagnostic.code;
  if (typeof code === 'string' || typeof code === 'number') {
    wire.code = code;
  } else if (code && typeof code === 'object' && 'value' in code) {
    wire.code = code.value;
  }
  const data = (diagnostic as { data?: unknown }).data;
  if (data !== undefined) {
    wire.data = data;
  }
  return wire;
}

function protocolRange(range: vscode.Range): Record<string, unknown> {
  return {
    start: { line: range.start.line, character: range.start.character },
    end: { line: range.end.line, character: range.end.character },
  };
}

function containingGapDiagnostic(editor: vscode.TextEditor): vscode.Diagnostic | undefined {
  const position = editor.selection.active;
  return vscode.languages
    .getDiagnostics(editor.document.uri)
    .find((diagnostic) => isRiprGapDiagnostic(diagnostic) && diagnostic.range.contains(position));
}

function isRiprGapDiagnostic(diagnostic: vscode.Diagnostic): boolean {
  return diagnostic.source === 'ripr' && diagnosticCodeText(diagnostic).startsWith('ripr-gap-');
}

function diagnosticCodeText(diagnostic: vscode.Diagnostic): string {
  const code = diagnostic.code;
  if (typeof code === 'string' || typeof code === 'number') {
    return String(code);
  }
  if (code && typeof code === 'object' && 'value' in code) {
    return String(code.value);
  }
  return '';
}

function startRepairActions(actions: Array<vscode.CodeAction | vscode.Command>): StartRepairAction[] {
  const candidates: StartRepairAction[] = [];
  for (const action of actions) {
    const command = commandForAction(action);
    if (!command) {
      continue;
    }
    const title = action.title || command.title;
    const priority = startRepairActionPriority(title, command);
    if (priority === undefined) {
      continue;
    }
    candidates.push({ title, command, priority });
  }
  return candidates.sort((left, right) =>
    left.priority - right.priority || left.title.localeCompare(right.title)
  );
}

function commandForAction(action: vscode.CodeAction | vscode.Command): vscode.Command | undefined {
  const codeActionCommand = (action as vscode.CodeAction).command;
  if (codeActionCommand && typeof codeActionCommand !== 'string') {
    return codeActionCommand;
  }
  const command = (action as vscode.Command).command;
  return typeof command === 'string' ? action as vscode.Command : undefined;
}

function startRepairActionPriority(title: string, command: vscode.Command): number | undefined {
  if (
    command.command === 'ripr.copyContext' &&
    firstArgumentLabelIs(command, 'first_repair_packet')
  ) {
    return 0;
  }
  if (
    command.command === 'ripr.copyContext' &&
    (title === 'Agent handoff: copy Python packet' || firstArgumentLabelIs(command, 'python_agent_packet'))
  ) {
    return 1;
  }
  if (
    command.command === 'ripr.copyContext' &&
    (title === 'Inspect gap: copy repair packet' || firstArgumentLabelIs(command, 'gap_repair_packet'))
  ) {
    return 2;
  }
  if (
    command.command === 'ripr.copyContext' &&
    (firstArgumentLabelIs(command, 'typescript_repair_packet') ||
      firstArgumentLabelIs(command, 'python_repair_instructions'))
  ) {
    return 2;
  }
  if (command.command === 'ripr.openRelatedTest') {
    return 3;
  }
  if (command.command === 'ripr.copyAgentVerifyCommand' && firstArgumentLabelIs(command, 'gap_verify')) {
    return 4;
  }
  if (command.command === 'ripr.copyAgentReceiptCommand' && firstArgumentLabelIs(command, 'gap_receipt')) {
    return 5;
  }
  if (
    command.command === 'ripr.copyContext' &&
    (title === 'Inspect gap: copy static-limit note' || firstArgumentLabelIs(command, 'static_limit_note'))
  ) {
    return 6;
  }
  return undefined;
}

function firstArgumentLabelIs(command: vscode.Command, expected: string): boolean {
  const first = command.arguments?.[0];
  return Boolean(
    first &&
    typeof first === 'object' &&
    'label' in first &&
    (first as { label?: unknown }).label === expected
  );
}

async function pickStartRepairAction(actions: StartRepairAction[]): Promise<StartRepairAction | undefined> {
  const items = actions.map((action) => ({
    label: action.title,
    description: startRepairActionDescription(action.command),
    action
  }));
  const selected = await vscode.window.showQuickPick(items, {
    placeHolder: 'Start current ripr repair',
    matchOnDescription: true
  });
  return selected?.action;
}

function startRepairActionDescription(command: vscode.Command): string | undefined {
  switch (command.command) {
    case 'ripr.copyContext':
      if (firstArgumentLabelIs(command, 'first_repair_packet')) {
        return 'Copy the bounded packet';
      }
      if (firstArgumentLabelIs(command, 'python_agent_packet')) {
        return 'Copy the bounded Python agent packet';
      }
      return 'Copy the gap context';
    case 'ripr.openRelatedTest':
      return 'Open the likely repair target';
    case 'ripr.copyAgentVerifyCommand':
      return 'Copy the verify command';
    case 'ripr.copyAgentReceiptCommand':
      return 'Copy the receipt command';
    default:
      return undefined;
  }
}

/**
 * What Start Current Repair says when it found no repair to start and opened
 * the spot's closest related test instead (#18817).
 */
function relatedTestFallbackMessage(command: vscode.Command): string {
  const first = command.arguments?.[0] as { test_name?: unknown } | undefined;
  const testName = typeof first?.test_name === 'string' && first.test_name.trim() !== ''
    ? first.test_name.trim()
    : undefined;
  return `ripr has no repair to start for this spot, so it opened the closest related test${testName ? `, ${testName}` : ''}. `
    + 'Check whether that test runs the changed code before adding a test.';
}

/** One ripr finding the palette `Copy Context` can copy from the cursor line. */
interface CursorFindingChoice extends vscode.QuickPickItem {
  target: RiprContextTarget;
}

/**
 * The finding diagnostics on the cursor line, as the context targets their
 * own Inspect quick fix carries. Run from the Command Palette, `Copy Context`
 * has no target, and the line selector it fell back to is refused when the
 * line holds more than one finding (a changed comparison is usually both a
 * `predicate` and a `return_value` finding), so the copy failed on exactly
 * the lines a user points at. Diagnostics under the cursor win over the rest
 * of the line; one finding per id.
 */
function cursorFindingChoices(editor: vscode.TextEditor, documentUri: vscode.Uri): CursorFindingChoice[] {
  if (editor.document.uri.toString() !== documentUri.toString()) {
    return [];
  }
  const position = editor.selection.active;
  const onLine = vscode.languages
    .getDiagnostics(documentUri)
    .filter((diagnostic) =>
      diagnostic.source === 'ripr'
      && diagnostic.range.start.line <= position.line
      && diagnostic.range.end.line >= position.line
      && typeof diagnosticFindingId(diagnostic) === 'string'
    );
  const containing = onLine.filter((diagnostic) => diagnostic.range.contains(position));
  const candidates = containing.length > 0 ? containing : onLine;
  const choices = new Map<string, CursorFindingChoice>();
  for (const diagnostic of candidates) {
    const findingId = diagnosticFindingId(diagnostic);
    if (!findingId || choices.has(findingId)) {
      continue;
    }
    const data = (diagnostic as { data?: Record<string, unknown> }).data ?? {};
    const probeId = typeof data.probe_id === 'string' ? data.probe_id : findingId;
    const family = typeof data.probe_family === 'string' ? data.probe_family : undefined;
    const code = diagnosticCodeText(diagnostic);
    choices.set(findingId, {
      label: [code, family].filter(Boolean).join(' · ') || findingId,
      description: findingId,
      detail: diagnostic.message,
      target: {
        uri: documentUri.toString(),
        line: diagnostic.range.start.line + 1,
        finding_id: findingId,
        probe_id: probeId,
      },
    });
  }
  return [...choices.values()];
}

function diagnosticFindingId(diagnostic: vscode.Diagnostic): string | undefined {
  const data = (diagnostic as { data?: unknown }).data;
  if (typeof data !== 'object' || data === null) {
    return undefined;
  }
  const findingId = (data as { finding_id?: unknown }).finding_id;
  return typeof findingId === 'string' && findingId.trim() !== '' ? findingId : undefined;
}

/** The test-gap Inspect action's target: a seam id and no packet label. */
function isSeamContextCommand(command: vscode.Command): boolean {
  const first = command.arguments?.[0] as { seam_id?: unknown; label?: unknown } | undefined;
  return typeof first?.seam_id === 'string' && first.label === undefined;
}

/** How many findings a refused `ripr context` line selector matched, if it says. */
function ambiguousSelectorMatchCount(message: string): number | undefined {
  const match = /selector "[^"]*" matched (\d+) findings/.exec(message);
  return match ? Number(match[1]) : undefined;
}

export {
  actionableGapQueueSuppressedMessage,
  commandForAction,
  containingGapDiagnostic,
  firstArgumentLabelIs,
  nearestGapDiagnostic,
  workspaceRedirectRoots
};

export class AgentHandoffController {
  constructor(private readonly host: AgentHandoffHost) {}

  async copyContext(target?: RiprContextTarget): Promise<void> {
    const targetUri = uriFromTarget(target);
    const rootBlocker = this.host.copyActionRootBlocker(targetUri);
    if (rootBlocker) {
      this.host.runtime.showInformationMessage(rootBlocker);
      return;
    }
    const generation = this.host.getStartGeneration();

    const directPacketLabel = target?.label === 'first_repair_packet'
      ? 'first repair packet'
      : target?.label === 'gap_repair_packet'
        ? 'gap repair packet'
        : target?.label === 'repair_card'
          ? 'repair card'
          : target?.label === 'typescript_repair_packet' || target?.label === 'python_repair_instructions'
            ? 'repair instructions'
            : undefined;
    if (directPacketLabel && target && typeof target.packet === 'string') {
      const packet = target.packet.trim();
      if (!packet) {
        this.host.runtime.showInformationMessage(`No ripr ${directPacketLabel} is available for this diagnostic.`);
        return;
      }
      try {
        await this.host.runtime.writeClipboard(packet);
        this.host.runtime.showInformationMessage(`Copied ripr ${directPacketLabel} to clipboard.`);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.host.output.appendLine(`ripr copy ${directPacketLabel} failed: ${message}`);
        this.host.warnWithOutput(`ripr could not copy the ${directPacketLabel}.`);
      }
      return;
    }

    if (target?.label === 'static_limit_note' && typeof target.note === 'string') {
      const note = target.note.trim();
      if (!note) {
        this.host.runtime.showInformationMessage('No ripr static-limit note is available for this diagnostic.');
        return;
      }
      try {
        await this.host.runtime.writeClipboard(note);
        this.host.runtime.showInformationMessage('Copied ripr static-limit note to clipboard.');
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.host.output.appendLine(`ripr copy static-limit note failed: ${message}`);
        this.host.warnWithOutput('ripr could not copy the static-limit note.');
      }
      return;
    }

    const editor = vscode.window.activeTextEditor;
    const documentUri = targetUri ?? editor?.document.uri;
    if (!documentUri) {
      this.host.runtime.showInformationMessage('Open a Rust file before copying ripr context.');
      return;
    }

    if (!target && editor) {
      // From the Command Palette: copy the finding the cursor is on, the way
      // its Inspect quick fix would, instead of a line selector that the CLI
      // refuses when the line holds several findings.
      const choices = cursorFindingChoices(editor, documentUri);
      if (choices.length > 1) {
        const picked = await this.host.runtime.showQuickPick(choices, {
          placeHolder: 'This line has several ripr findings: pick the one to copy context for',
          matchOnDescription: true,
          matchOnDetail: true,
        });
        if (!picked) {
          return;
        }
        target = picked.target;
      } else if (choices.length === 1) {
        target = choices[0].target;
      } else if (riprDiagnosticsAtCursor(editor).some(isRiprSeamDiagnostic)) {
        // A test-gap diagnostic has no finding id, so the line selector would
        // miss it: copy what its Inspect quick fix copies.
        const inspect = await this.commandAtCursorOf(editor, {
          command: 'ripr.copyContext',
          noun: 'context',
          fallback: 'Open a file with ripr diagnostics before copying ripr context.',
          accept: isSeamContextCommand,
        });
        if (!inspect) {
          return;
        }
        target = inspect.arguments?.[0] as RiprContextTarget;
      }
    }

    const client = this.host.getClient();
    if (client && (target?.finding_id || target?.seam_id || target?.gap_id)) {
      try {
        const collectContextTarget: RiprContextTarget = {
          finding_id: target.finding_id,
          probe_id: target.probe_id,
          seam_id: target.seam_id,
          seam_kind: target.seam_kind,
          uri: target.uri,
          line: target.line,
        };
        if (target.evidence_identity !== undefined) {
          collectContextTarget.evidence_identity = target.evidence_identity;
        }
        if (target.gap_id) {
          collectContextTarget.gap_id = target.gap_id;
          collectContextTarget.canonical_gap_id = target.canonical_gap_id;
          collectContextTarget.gap_kind = target.gap_kind;
          collectContextTarget.gap_ledger = target.gap_ledger;
        }
        const packet = await client.sendRequest('workspace/executeCommand', {
          command: 'ripr.collectContext',
          arguments: [collectContextTarget],
        });
        if (!this.host.actionRootStillCurrent(generation, documentUri, (target) => this.host.copyActionRootBlocker(target))) {
          return;
        }
        if (packet && typeof packet === 'object') {
          await this.host.runtime.writeClipboard(JSON.stringify(packet, null, 2));
          this.host.runtime.showInformationMessage('Copied ripr context to clipboard.');
          return;
        }
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.host.output.appendLine(`ripr collectContext via LSP failed: ${message}`);
      }
    }

    if (!this.host.actionRootStillCurrent(generation, documentUri, (target) => this.host.copyActionRootBlocker(target))) {
      return;
    }
    const workspaceFolder = this.host.workspaceFolderForUri(documentUri);
    if (!workspaceFolder) {
      this.host.runtime.showInformationMessage('ripr context requires a workspace folder.');
      return;
    }

    const config = this.host.runtime.getConfig();
    const server = this.host.getServer() ?? await this.host.resolveServerForCommand(config);
    if (!server || !this.host.actionRootStillCurrent(generation, documentUri, (target) => this.host.copyActionRootBlocker(target))) {
      return;
    }
    // ripr names files with `/` on every platform; a Windows `path.relative`
    // gives `\`, which the CLI accepts but every ripr location spells with `/`.
    const relativePath = path.relative(workspaceFolder.uri.fsPath, documentUri.fsPath).split(path.sep).join('/');
    const activeLine = editor ? editor.selection.active.line + 1 : undefined;
    const line = lineFromTarget(target) ?? activeLine ?? 1;
    const lineSelector = `${relativePath}:${line}`;
    // A known finding id names exactly one finding; the line selector is
    // refused when its line holds several.
    const findingId = typeof target?.finding_id === 'string' && target.finding_id.trim() !== ''
      ? target.finding_id.trim()
      : undefined;
    const selector = findingId ?? lineSelector;
    // An empty base lets `ripr context` resolve the repository's default
    // branch the same way the language server does.
    const baseRef = config.baseRef.trim();
    const args = [
      'context',
      '--root',
      workspaceFolder.uri.fsPath,
      ...(baseRef ? ['--base', baseRef] : []),
      '--at',
      selector,
      '--json'
    ];

    try {
      const context = await this.host.runtime.runRipr(server.command, args, workspaceFolder.uri.fsPath);
      if (!this.host.actionRootStillCurrent(generation, documentUri, (target) => this.host.copyActionRootBlocker(target))) {
        return;
      }
      await this.host.runtime.writeClipboard(context.trim());
      this.host.runtime.showInformationMessage('Copied ripr context to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr context failed: ${message}`);
      const matched = findingId ? undefined : ambiguousSelectorMatchCount(message);
      if (matched !== undefined && matched > 1) {
        this.warnAmbiguousContextLine(lineSelector, matched, config);
        return;
      }
      const miss = findingId ? undefined : parseContextMiss(message, lineSelector);
      if (miss) {
        this.tellContextMiss(miss, documentUri, relativePath, line);
        return;
      }
      this.host.warnWithOutput(`ripr context failed for ${selector}.`);
    }
  }

  /**
   * A line with no finding is an answer, not a failure. Not awaited, like the
   * other notifications with a button.
   */
  private tellContextMiss(miss: ContextMiss, uri: vscode.Uri, file: string, line: number): void {
    const target = nearestFindingLine(miss, line);
    const action = target === undefined ? 'Show Output' : `Go to Line ${target}`;
    let message = contextMissMessage(miss, file.replace(/\\/g, '/'), line);
    const editor = vscode.window.activeTextEditor;
    if (editor?.document.uri.toString() === uri.toString() && riprDiagnosticsAtCursor(editor).some(isRiprFinding)) {
      message += ' Quick Fix (Ctrl+. or Cmd+.) on the ripr diagnostic here lists what ripr offers.';
    }
    void Promise.resolve(this.host.runtime.showInformationMessage(message, action))
      .then(async (choice) => {
        if (choice !== action) {
          return;
        }
        if (target === undefined) {
          this.host.output.show();
          return;
        }
        const shown = await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri));
        const position = new vscode.Position(target - 1, 0);
        shown.selection = new vscode.Selection(position, position);
        shown.revealRange(new vscode.Range(position, position), vscode.TextEditorRevealType.InCenterIfOutsideViewport);
      })
      .catch((error) => {
        this.host.output.appendLine(`ripr information notification failed: ${String(error)}`);
      });
  }

  /**
   * The command a palette invocation stands for: the one the cursor line
   * offers. Says why and returns `undefined` when there is none.
   */
  async commandAtCursorOf(
    editor: vscode.TextEditor | undefined,
    request: CursorActionRequest
  ): Promise<vscode.Command | undefined> {
    const ripr = editor && this.host.isRiprFileDocument(editor.document) ? editor : undefined;
    const rootBlocker = ripr ? this.host.activeDocumentRootBlocker(ripr.document) : undefined;
    if (rootBlocker) {
      this.host.runtime.showInformationMessage(rootBlocker);
      return undefined;
    }
    try {
      return await commandAtCursor(ripr, this.host.runtime, request);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr could not collect the actions at the cursor: ${message}`);
      this.host.warnWithOutput('ripr could not collect the actions at the cursor.');
      return undefined;
    }
  }

  /**
   * What `Copy Repair Packet at Cursor` says when the line has no packet. When
   * Quick Fix offers a repair start there, name it and offer to run it, so the
   * two surfaces agree (#19697 treated a test-gap line as not repairable).
   */
  async explainNoRepairPacket(editor: vscode.TextEditor, fallback: string): Promise<void> {
    const here = riprDiagnosticsAtCursor(editor);
    if (here.length > 0) {
      const range = editor.document.lineAt(editor.selection.active.line).range;
      let start: vscode.Command | undefined;
      try {
        const actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
          'vscode.executeCodeActionProvider',
          editor.document.uri,
          range
        );
        start = (actions ?? [])
          .map(commandForAction)
          .find((command) => command?.command === 'ripr.copyAgentRepairCommand');
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.host.output.appendLine(`ripr could not collect the actions at the cursor: ${message}`);
      }
      if (start) {
        const copy = 'Copy Repair Command';
        const offered = start;
        void Promise.resolve(this.host.runtime.showInformationMessage(
          'There is no repair packet to copy for this line. Its Quick Fix (Ctrl+. or Cmd+.) offers "Start repair: copy repair command" instead.',
          copy
        ))
          .then(async (choice) => {
            if (choice === copy) {
              await vscode.commands.executeCommand(offered.command, ...(offered.arguments ?? []));
            }
          })
          .catch((error) => {
            this.host.output.appendLine(`ripr information notification failed: ${String(error)}`);
          });
        return;
      }
      const blocked = await this.serverBlockedStart(editor.document.uri, range);
      if (blocked?.actionName === REPAIR_START_ACTION_NAME) {
        this.host.runtime.showInformationMessage(
          `There is no repair packet to copy for this line, and ripr cannot start a repair here yet. ${blocked.reason}`
        );
        return;
      }
    }
    this.host.runtime.showInformationMessage(repairUnavailableMessage(
      vscode.languages.getDiagnostics(editor.document.uri),
      editor.selection.active.line,
      'copy',
      fallback,
      editor.document.isDirty
    ));
  }

  /**
   * The several-findings refusal of a line selector, said as what to do
   * instead of a bare "context failed". Not awaited, like every other
   * warning: the copy command ends while the notification stays open.
   */
  private warnAmbiguousContextLine(lineSelector: string, matched: number, config: RiprConfig): void {
    const showAll = 'Show All Findings';
    const hidden = config.diagnosticProfile !== 'full';
    const message = hidden
      ? `${lineSelector} has ${matched} ripr findings, and the actionable profile hides them. `
        + 'Show all findings (set ripr.diagnosticProfile to "full"), then put the cursor on the one you want and run Copy Context again.'
      : `${lineSelector} has ${matched} ripr findings. Put the cursor on the one you want, or use its Quick Fix (Ctrl+. or Cmd+.), and copy its context from there.`;
    const shown = hidden
      ? this.host.runtime.showWarningMessage(message, showAll)
      : this.host.runtime.showWarningMessage(message);
    void Promise.resolve(shown)
      .then(async (choice) => {
        if (choice === showAll) {
          await vscode.commands.executeCommand('workbench.action.openSettings', 'ripr.diagnosticProfile');
        }
      })
      .catch((error) => {
        this.host.output.appendLine(`ripr warning notification failed: ${String(error)}`);
      });
  }

  /**
   * Run the TypeScript or Python repair-instructions action the server offers on the
   * finding at `range`. `false` when it offers none or cannot be asked, so
   * the caller goes on to say why there is no repair to start.
   */
  private async tryCopyFindingRepairInstructions(uri: vscode.Uri, range: vscode.Range): Promise<boolean> {
    let actions: Array<vscode.CodeAction | vscode.Command> | undefined;
    try {
      actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
        'vscode.executeCodeActionProvider',
        uri,
        range
      );
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr start current repair failed to collect code actions: ${message}`);
      return false;
    }
    const instructions = startRepairActions(actions ?? []).find((candidate) =>
      firstArgumentLabelIs(candidate.command, 'typescript_repair_packet') ||
      firstArgumentLabelIs(candidate.command, 'python_repair_instructions')
    );
    if (!instructions) {
      return false;
    }
    await vscode.commands.executeCommand(
      instructions.command.command,
      ...(instructions.command.arguments ?? [])
    );
    return true;
  }

  async startCurrentRepair(): Promise<void> {
    const editor = vscode.window.activeTextEditor;
    if (!editor || !this.host.isRiprFileDocument(editor.document)) {
      this.host.runtime.showInformationMessage('Open a Rust, TypeScript/JavaScript, or Python file before starting a ripr repair.');
      return;
    }
    const rootBlocker = this.host.activeDocumentRootBlocker(editor.document);
    if (rootBlocker) {
      this.host.runtime.showInformationMessage(rootBlocker);
      return;
    }
    const setupBlocker = this.host.setupRepairBlocker();
    if (setupBlocker) {
      this.host.runtime.showInformationMessage(setupBlocker);
      return;
    }
    const diagnostic = nearestRepairDiagnostic(editor);
    // #23060: a gap or seam record on another line must not take the command
    // away from a finding on the cursor line that has a start of its own.
    // A record on the cursor line keeps priority, and so does the nearest
    // record when the finding has nothing to offer.
    if (diagnostic && !rangeCoversLine(diagnostic.range, editor.selection.active.line)) {
      const cursorFinding = findingOnCursorLine(editor);
      if (cursorFinding && await this.tryStartFromCursorFinding(editor, cursorFinding)) {
        return;
      }
    }
    if (!diagnostic) {
      // #13636: a finding with no gap or seam record may still have a start
      // the server withholds (for example after a save that ran the quick
      // analysis, which skips repair spots). Ask before saying there is nothing here.
      const finding = nearestFindingDiagnostic(editor);
      // A TypeScript finding with a ready packet has no gap or seam record;
      // its start is the instructions action the server offers on it.
      if (finding && await this.tryCopyFindingRepairInstructions(editor.document.uri, finding.range)) {
        return;
      }
      if (finding) {
        const generation = this.host.getStartGeneration();
        // Send only this finding: the server answers for the first finding
        // diagnostic it is given, so an overlapping marker or exposed
        // finding must not shadow it.
        const blocked = await this.serverBlockedStart(editor.document.uri, finding.range, finding);
        if (
          !this.host.actionRootStillCurrent(generation, editor.document.uri, (target) =>
            this.host.copyActionRootBlocker(target)
          )
        ) {
          return;
        }
        if (blocked?.actionName === REPAIR_START_ACTION_NAME) {
          // #21633: under settings that never offer a guided start, the
          // shown finding still has a related test and a context packet.
          // Use those instead of only asking for two setting changes.
          // Only for a finding on the cursor line: the nearest finding can
          // be far away, and a jump to its test would come as a surprise.
          const cursorLine = editor.selection.active.line;
          if (
            blocked.reasonCode === REPAIR_START_NEEDS_SETTINGS_REASON
            && finding.range.start.line <= cursorLine
            && cursorLine <= finding.range.end.line
            && await this.tryOpenFindingRelatedTest(editor.document.uri, finding)
          ) {
            return;
          }
          this.host.runtime.showInformationMessage(`ripr cannot start this repair yet. ${blocked.reason}`);
          return;
        }
      }
      this.host.runtime.showInformationMessage(repairUnavailableMessage(
        vscode.languages.getDiagnostics(editor.document.uri),
        editor.selection.active.line,
        'start',
        'No current ripr repair gap is available near the active selection.',
        editor.document.isDirty
      ));
      return;
    }

    try {
      await vscode.commands.executeCommand('editor.action.showHover');
    } catch {
      // Hover is an ergonomic hint only; code actions remain the source of truth.
    }

    let actions: Array<vscode.CodeAction | vscode.Command> | undefined;
    try {
      actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
        'vscode.executeCodeActionProvider',
        editor.document.uri,
        diagnostic.range
      );
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr start current repair failed to collect code actions: ${message}`);
      this.host.warnWithOutput('ripr could not collect current repair actions.');
      return;
    }

    if (await this.host.tryStartSharedRepairBefore(editor, actions ?? [])) {
      return;
    }

    // #13636: no enabled start here. Ask the server why before falling back
    // to another action: when the start itself is inert (for example while
    // source files are uncommitted), say so instead of silently opening the
    // related test or suggesting a refresh that cannot help.
    const generation = this.host.getStartGeneration();
    const blocked = await this.serverBlockedStart(editor.document.uri, diagnostic.range);
    if (
      !this.host.actionRootStillCurrent(generation, editor.document.uri, (target) =>
        this.host.copyActionRootBlocker(target)
      )
    ) {
      return;
    }
    if (blocked?.actionName === REPAIR_START_ACTION_NAME) {
      this.host.runtime.showInformationMessage(`ripr cannot start this repair yet. ${blocked.reason}`);
      return;
    }

    const candidates = startRepairActions(actions ?? []);
    if (candidates.length === 0) {
      this.host.runtime.showInformationMessage(
        blocked
          ? `ripr cannot start this repair yet. ${blocked.reason}`
          : 'No bounded ripr repair action is available for the current gap. Refresh saved-workspace analysis if this looks stale.'
      );
      return;
    }

    const selected = candidates.length === 1
      ? candidates[0]
      : await pickStartRepairAction(candidates);
    if (!selected) {
      return;
    }
    // Opened by this controller, not through the global command, so the
    // status that allowed this start also decides the open.
    const result = selected.command.command === 'ripr.openRelatedTest'
      ? await this.host.openRelatedTest(selected.command.arguments?.[0] as RiprRelatedTestTarget | undefined)
      : await vscode.commands.executeCommand<unknown>(
        selected.command.command,
        ...(selected.command.arguments ?? [])
      );
    if (candidates.length === 1 && selected.command.command === 'ripr.openRelatedTest' && result === true) {
      // #18817: with no repair packet here the only candidate is the related
      // test. Opening it without a word read as a jump to an unrelated file
      // (semver: an activation_unknown spot opened `test_wildcard`). A
      // refused open has already said why, so it gets no note.
      this.host.runtime.showInformationMessage(relatedTestFallbackMessage(selected.command));
    }
  }

  /**
   * The starts a finding on the cursor line owns without a gap or seam
   * record (#23060): its ready repair instructions (#21612), or its fix-site
   * test when the settings offer no guided start (#21633). `true` when one
   * of them ran, or when the workspace changed under the request and the
   * command must stop; `false` leaves the caller on the nearest gap or seam.
   */
  private async tryStartFromCursorFinding(editor: vscode.TextEditor, finding: vscode.Diagnostic): Promise<boolean> {
    const uri = editor.document.uri;
    if (await this.tryCopyFindingRepairInstructions(uri, finding.range)) {
      return true;
    }
    const generation = this.host.getStartGeneration();
    const blocked = await this.serverBlockedStart(uri, finding.range, finding);
    if (!this.host.actionRootStillCurrent(generation, uri, (target) => this.host.copyActionRootBlocker(target))) {
      return true;
    }
    return blocked?.actionName === REPAIR_START_ACTION_NAME
      && blocked.reasonCode === REPAIR_START_NEEDS_SETTINGS_REASON
      && await this.tryOpenFindingRelatedTest(uri, finding);
  }

  /**
   * The settings fallback of Start Current Repair (#21633): open the test
   * the finding's own diagnostic names as its fix site, then run that
   * finding's copy-context action. Both are bound to this finding: the test
   * comes from the diagnostic's related information, and the copy action
   * must carry the diagnostic's `finding_id`. Code lenses are not used,
   * because one lens can stand for several findings and sit on another row.
   * `false` when the diagnostic names no fix site or the open is refused,
   * so the caller says why there is no start; nothing is copied then. Runs
   * no repair command and edits nothing.
   */
  private async tryOpenFindingRelatedTest(uri: vscode.Uri, finding: vscode.Diagnostic): Promise<boolean> {
    const target = fixSiteTestTarget(finding);
    if (!target) {
      return false;
    }
    const findingId = diagnosticFindingId(finding);
    let copy: vscode.Command | undefined;
    if (findingId) {
      try {
        const actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
          'vscode.executeCodeActionProvider',
          uri,
          finding.range
        );
        copy = (actions ?? [])
          .map(commandForAction)
          .find((command) =>
            command?.command === 'ripr.copyContext'
            && (command.arguments?.[0] as { finding_id?: unknown } | undefined)?.finding_id === findingId);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.host.output.appendLine(`ripr start current repair could not read the finding's actions: ${message}`);
      }
    }
    if (!await this.host.openRelatedTest(target)) {
      return false;
    }
    // After the open, so a refused open leaves the clipboard alone. The
    // copy names the finding by id and reports its own result.
    if (copy) {
      try {
        await vscode.commands.executeCommand(copy.command, ...(copy.arguments ?? []));
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.host.output.appendLine(`ripr start current repair could not copy the finding context: ${message}`);
      }
    }
    this.host.runtime.showInformationMessage(settingsFallbackStartMessage(target.test_name));
    return true;
  }

  /**
   * Why the server withholds the repair start at `range`, read from its inert
   * code actions (#13636). `vscode.executeCodeActionProvider` drops
   * `CodeAction.disabled`, so this asks the language server directly with
   * the same ripr diagnostics VS Code would attach. `undefined` when no
   * client is running, the request fails, or no inert action names a reason.
   */
  private async serverBlockedStart(
    uri: vscode.Uri,
    range: vscode.Range,
    only?: vscode.Diagnostic
  ): Promise<BlockedRepairStart | undefined> {
    const client = this.host.getClient();
    if (!client) {
      return undefined;
    }
    const diagnostics = (only
      ? [only]
      : vscode.languages
        .getDiagnostics(uri)
        .filter((diagnostic) => diagnostic.source === 'ripr' && diagnostic.range.intersection(range) !== undefined))
      .map(protocolDiagnostic);
    try {
      const actions = await client.sendRequest('textDocument/codeAction', {
        textDocument: { uri: uri.toString() },
        range: protocolRange(range),
        context: { diagnostics, triggerKind: 1 },
      });
      return blockedRepairStart(actions);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr start current repair could not read the blocked-start reason: ${message}`);
      return undefined;
    }
  }

  async copySuggestedAssertion(target?: RiprSuggestedAssertionTarget): Promise<void> {
    if (!target) {
      const offered = await this.commandAtCursorOf(vscode.window.activeTextEditor, {
        command: 'ripr.copySuggestedAssertion',
        noun: 'suggested assertion',
        fallback: DIAGNOSTIC_SCOPED_COMMAND_GUIDANCE,
      });
      target = offered?.arguments?.[0] as RiprSuggestedAssertionTarget | undefined;
      if (!target) {
        return;
      }
    }
    const assertion = typeof target?.assertion === 'string' ? target.assertion.trim() : '';
    if (!assertion) {
      this.host.runtime.showInformationMessage('No ripr suggested assertion is available for this diagnostic.');
      return;
    }
    try {
      await this.host.runtime.writeClipboard(assertion);
      this.host.runtime.showInformationMessage('Copied ripr suggested assertion to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copy suggested assertion failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the suggested assertion.');
    }
  }

  async copyTargetedTestBrief(target?: RiprTargetedTestBriefTarget): Promise<void> {
    if (!target) {
      const offered = await this.commandAtCursorOf(vscode.window.activeTextEditor, {
        command: 'ripr.copyTargetedTestBrief',
        noun: 'targeted test brief',
        fallback: DIAGNOSTIC_SCOPED_COMMAND_GUIDANCE,
      });
      target = offered?.arguments?.[0] as RiprTargetedTestBriefTarget | undefined;
      if (!target) {
        return;
      }
    }
    const brief = typeof target?.brief === 'string' ? target.brief.trim() : '';
    if (!brief) {
      this.host.runtime.showInformationMessage('No ripr targeted test brief is available for this diagnostic.');
      return;
    }
    try {
      await this.host.runtime.writeClipboard(brief);
      this.host.runtime.showInformationMessage('Copied ripr targeted test brief to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copy targeted test brief failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the targeted test brief.');
    }
  }

  async copyAgentLoopCommand(target?: RiprAgentLoopCommandTarget, commandId?: string): Promise<void> {
    // Invoked from the palette without a diagnostic target: take the one the
    // cursor line offers, or say what to do (#2083). This must precede the
    // root blocker check, which would otherwise swallow the guidance when no
    // editor is active. Platform-neutral: Quick Fix is Ctrl+. on
    // Windows/Linux and Cmd+. on macOS.
    if (!target && commandId) {
      const offered = await this.commandAtCursorOf(vscode.window.activeTextEditor, {
        command: commandId,
        noun: AGENT_COMMAND_NOUNS[commandId] ?? 'agent command',
        fallback: AGENT_COMMAND_GUIDANCE,
        blockedReason: commandId === 'ripr.copyAgentRepairCommand'
          ? async (range) => {
            const editor = vscode.window.activeTextEditor;
            const blocked = editor ? await this.serverBlockedStart(editor.document.uri, range) : undefined;
            return blocked?.actionName === REPAIR_START_ACTION_NAME
              ? `ripr cannot start this repair yet. ${blocked.reason}`
              : undefined;
          }
          : undefined,
      });
      target = offered?.arguments?.[0] as RiprAgentLoopCommandTarget | undefined;
      if (!target) {
        return;
      }
    }
    if (!target) {
      this.host.runtime.showInformationMessage(AGENT_COMMAND_GUIDANCE);
      return;
    }

    const rootBlocker = this.host.copyActionRootBlocker(uriFromTarget(target));
    if (rootBlocker) {
      this.host.runtime.showInformationMessage(rootBlocker);
      return;
    }

    const generation = this.host.getStartGeneration();
    const roots = await workspaceRedirectRoots(this.host.getWorkspaceRoot());
    const command = target.label === 'gap_project_verify'
      ? await copiedProjectPytestCommand(target, roots)
      : validatedAgentLoopCommand(target, roots);
    if (!this.host.actionRootStillCurrent(generation, uriFromTarget(target), (checkTarget) => this.host.copyActionRootBlocker(checkTarget))) {
      return;
    }
    if (!command) {
      this.host.runtime.showInformationMessage('No ripr agent loop command is available for this diagnostic.');
      return;
    }
    try {
      await this.host.runtime.writeClipboard(command);
      this.host.runtime.showInformationMessage('Copied ripr agent loop command to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copy agent loop command failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the agent loop command.');
    }
  }

  async copyCurrentRepairPacket(): Promise<void> {
    if (!this.host.runtime.isWorkspaceTrusted()) {
      this.host.runtime.showInformationMessage('ripr workspace is not trusted; repair packets are unavailable.');
      return;
    }
    await this.host.refreshSetupStatusFiles();
    const queue = this.host.getSetupStatus().actionableQueue;
    if (this.host.getStatusKind() === 'stale' && actionableGapQueueCanBecomeStale(queue.state)) {
      this.host.runtime.showInformationMessage('ripr current repair packet requires current saved-workspace evidence; save or refresh first.');
      return;
    }
    if (!actionableGapQueueAllowsCurrentRepairPacket(queue)) {
      this.host.runtime.showInformationMessage(actionableGapQueueSuppressedMessage(queue));
      return;
    }
    try {
      await this.host.runtime.writeClipboard(currentRepairPacket(queue));
      this.host.runtime.showInformationMessage('ripr current repair packet copied.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copy current repair packet failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the current repair packet.');
    }
  }

  async copyRepoGapMap(): Promise<void> {
    await this.host.refreshSetupStatusFiles();
    const queue = this.host.getSetupStatus().actionableQueue;
    if (!actionableGapQueueAllowsRepoGapMap(queue)) {
      this.host.runtime.showInformationMessage(actionableGapQueueRepoMapSuppressedMessage(queue));
      return;
    }
    try {
      await this.host.runtime.writeClipboard(repoGapMap(queue, this.host.getSetupStatus().receipt, this.host.getSetupStatus().firstPr));
      this.host.runtime.showInformationMessage('ripr repo gap map copied.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copy repo gap map failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the repo gap map.');
    }
  }
  private async fetchWorkspaceCommand(
    command: string,
    failedLogLabel: string
  ): Promise<WorkspaceCommandResponse> {
    const client = this.host.getClient();
    if (!client) {
      return { kind: 'no_client' };
    }
    if (this.host.sessionRootBlocker()) {
      return { kind: 'session_changed' };
    }
    const generation = this.host.getStartGeneration();
    const root = this.host.getWorkspaceRoot();
    const isCurrent = () => this.host.getClient() === client
      && this.host.getStartGeneration() === generation
      && this.host.getWorkspaceRoot() === root
      && !this.host.sessionRootBlocker();
    try {
      const response = await client.sendRequest('workspace/executeCommand', {
        command,
        arguments: []
      });
      return { kind: 'response', result: interpretCockpitObjectResponse(response), isCurrent };
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr ${failedLogLabel} failed: ${message}`);
      return { kind: 'response', result: { kind: 'unavailable' }, isCurrent };
    }
  }

  private workspaceCommandPacket(
    response: WorkspaceCommandResponse,
    unavailableMessage: string
  ): Record<string, unknown> | undefined {
    // Check in the consuming continuation: another session can become current
    // after the request settles but before its caller resumes. Workspace
    // commands use the session guard, so no active file editor is required.
    const result = response.kind === 'response'
      ? response.isCurrent() ? response.result : { kind: 'session_changed' as const }
      : response;
    if (result.kind !== 'ok') {
      this.showCockpitUnavailable(result, unavailableMessage);
      return undefined;
    }
    return result.value;
  }

  private showCockpitUnavailable(
    result: CockpitRequestAbsence,
    unavailableMessage: string
  ): void {
    this.host.runtime.showInformationMessage(cockpitUnavailableMessage(result, unavailableMessage));
  }

  /** Shared helper: calls ripr.collectRepairPacket (top packet, no args) once. */
  private async fetchTopRepairPacket(): Promise<WorkspaceCommandResponse> {
    return this.fetchWorkspaceCommand('ripr.collectRepairPacket', 'collectRepairPacket');
  }

  async copyTopRepairPacket(): Promise<void> {
    const response = await this.fetchTopRepairPacket();
    const packet = this.workspaceCommandPacket(response, 'ripr server did not respond — no repair packet available.');
    if (!packet) {
      return;
    }
    const status = typeof packet['status'] === 'string' ? packet['status'] : undefined;
    if (status === 'not_actionable_or_incomplete' || packet['kind'] !== 'repair_packet') {
      const reason = typeof packet['reason'] === 'string' ? packet['reason'] : undefined;
      // #4427: the server says whether a refresh is in flight (retry shortly)
      // or ended without a result (recover); surface its guidance.
      const recovery = typeof packet['recovery'] === 'string' ? packet['recovery'] : undefined;
      // Show only the hint when present; the raw reason token is not user text.
      this.host.runtime.showInformationMessage(
        recovery ?? reason ?? 'No complete repair packet available.',
      );
      return;
    }
    try {
      await this.host.runtime.writeClipboard(JSON.stringify(packet, null, 2));
      this.host.runtime.showInformationMessage('Copied top repair packet to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copyTopRepairPacket clipboard write failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the repair packet.');
    }
  }

  async copyTopVerifyCommand(): Promise<void> {
    const response = await this.fetchTopRepairPacket();
    const packet = this.workspaceCommandPacket(response, 'No verify command available.');
    if (!packet) {
      return;
    }
    const status = typeof packet['status'] === 'string' ? packet['status'] : undefined;
    if (status === 'not_actionable_or_incomplete' || packet['kind'] !== 'repair_packet') {
      this.host.runtime.showInformationMessage('No verify command available.');
      return;
    }
    const clipboardCommand = typeof packet['verify_command_clipboard'] === 'string'
      ? packet['verify_command_clipboard'].trim()
      : '';
    const verifyCommand = clipboardCommand
      || (typeof packet['verify_command'] === 'string'
        ? packet['verify_command'].trim()
        : '');
    if (!verifyCommand) {
      this.host.runtime.showInformationMessage('No verify command available.');
      return;
    }
    try {
      await this.host.runtime.writeClipboard(verifyCommand);
      this.host.runtime.showInformationMessage('Copied verify command to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copyTopVerifyCommand clipboard write failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the verify command.');
    }
  }

  async copyTopReceiptCommand(): Promise<void> {
    const response = await this.fetchTopRepairPacket();
    const packet = this.workspaceCommandPacket(response, 'No receipt command available.');
    if (!packet) {
      return;
    }
    const status = typeof packet['status'] === 'string' ? packet['status'] : undefined;
    if (status === 'not_actionable_or_incomplete' || packet['kind'] !== 'repair_packet') {
      this.host.runtime.showInformationMessage('No receipt command available.');
      return;
    }
    const receiptCommand = typeof packet['receipt_command'] === 'string'
      ? packet['receipt_command'].trim()
      : '';
    if (!receiptCommand) {
      this.host.runtime.showInformationMessage('No receipt command available.');
      return;
    }
    try {
      await this.host.runtime.writeClipboard(receiptCommand);
      this.host.runtime.showInformationMessage('Copied receipt command to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copyTopReceiptCommand clipboard write failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the receipt command.');
    }
  }

  // ---------------------------------------------------------------------------
  // Receipt status / route-quality inspection commands (ripr.collectReceiptStatus)
  // ---------------------------------------------------------------------------

  /** Shared helper: calls ripr.collectReceiptStatus once and returns the response. */
  private async fetchReceiptStatus(): Promise<WorkspaceCommandResponse> {
    return this.fetchWorkspaceCommand('ripr.collectReceiptStatus', 'collectReceiptStatus');
  }

  async showReceiptStatus(): Promise<void> {
    const response = await this.fetchReceiptStatus();
    const packet = this.workspaceCommandPacket(response, 'No receipt status available — server not responding.');
    if (!packet) {
      return;
    }
    const receiptStatus = typeof packet['receipt_status'] === 'string'
      ? packet['receipt_status']
      : 'not_available';
    const latestOutcome = typeof packet['latest_attempt_outcome'] === 'string'
      ? packet['latest_attempt_outcome']
      : 'not_available';
    const missingReason = typeof packet['missing_receipt_reason'] === 'string'
      ? packet['missing_receipt_reason']
      : 'not_available';

    const status = typeof packet['status'] === 'string' ? packet['status'] : undefined;
    const fields = { receiptStatus, latestOutcome, missingReason, status };
    for (const line of receiptStatusReportLines(fields)) {
      this.host.output.appendLine(line);
    }
    this.host.output.show();

    const summary = receiptStatusSummary(fields);
    this.host.runtime.showInformationMessage(summary);
  }

  async copyReceiptCommand(): Promise<void> {
    const response = await this.fetchReceiptStatus();
    const packet = this.workspaceCommandPacket(response, 'No receipt command is available — server not responding.');
    if (!packet) {
      return;
    }
    const copyReceiptCommand = typeof packet['copy_receipt_command'] === 'string'
      ? packet['copy_receipt_command'].trim()
      : '';
    if (!copyReceiptCommand || copyReceiptCommand === 'not_available') {
      this.host.runtime.showInformationMessage('No receipt command is available for the current state.');
      return;
    }
    try {
      await this.host.runtime.writeClipboard(copyReceiptCommand);
      this.host.runtime.showInformationMessage('Copied receipt command to clipboard.');
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.host.output.appendLine(`ripr copyReceiptCommand clipboard write failed: ${message}`);
      this.host.warnWithOutput('ripr could not copy the receipt command.');
    }
  }

}
