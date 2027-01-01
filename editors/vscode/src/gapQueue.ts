/**
 * Actionable-gap queue projection extracted from client.ts (#2952).
 *
 * Pure functions and the data model for the ripr actionable-gaps queue artifact:
 * validation against the schema, workspace/path/command safety, status predicates,
 * and setup/status-line text builders.
 */
import { promises as fs } from 'fs';
import {
  setupFilePath,
  stringField,
  objectField,
  numberFieldValue,
  rootMatchesWorkspace,
  hasUnsafeShellMetacharacter,
  isWindowsHost,
  redirectStaysInWorkspace,
  normalizePath,
  TEST_RUNNER_VERIFY_COMMAND_PREFIXES,
  testRunnerCommandLeavesScope,
} from './packetJson';
import { firstPrPathIsWorkspaceLocal } from './firstPrProjection';
import type { RiprStatusKind } from './statusRender';

export const ACTIONABLE_GAP_QUEUE_RELATIVE_PATH = 'target/ripr/reports/actionable-gaps.json';

export type ActionableGapQueueFileReader = (absolutePath: string) => Promise<string | undefined>;

export type RiprActionableGapQueueState =
  | 'topActionableGap'
  | 'noAction'
  | 'reportOnly'
  | 'staticLimitOnly'
  | 'blocked'
  | 'missing'
  | 'malformed'
  | 'unsupportedSchema'
  | 'wrongRoot'
  | 'stale'
  | 'unsafePath'
  | 'unsafeCommand'
  | 'noWorkspace';

export interface RiprActionableGapQueueStatus {
  relativePath: string;
  path?: string;
  state: RiprActionableGapQueueState;
  detail?: string;
  repoRoot?: string;
  actionableGaps?: number;
  packetsEmitted?: number;
  reportOnlyGaps?: number;
  staticLimitOnlyGaps?: number;
  topRepair?: string;
  sourceFile?: string;
  evidenceClass?: string;
  actionability?: string;
  changedBehavior?: string;
  missingDiscriminator?: string;
  focusedProofIntent?: string;
  why?: string;
  canonicalGapId?: string;
  seamId?: string;
  findingId?: string;
  language?: string;
  languageStatus?: string;
  relatedTest?: string;
  targetTestType?: string;
  assertionShape?: string;
  verifyCommand?: string;
  receiptCommandOrPath?: string;
  confidenceBasis?: string;
  projectionExclusionReasons?: string[];
}

export function actionableGapQueueStoredInTarget(queue: RiprActionableGapQueueStatus): boolean {
  return queue.state !== 'missing'
    && queue.state !== 'noWorkspace'
    && queue.relativePath.startsWith('target/ripr/');
}

export function actionableGapQueueCanBecomeStale(state: RiprActionableGapQueueState): boolean {
  return state === 'topActionableGap'
    || state === 'noAction'
    || state === 'reportOnly'
    || state === 'staticLimitOnly'
    || state === 'blocked';
}

/** Why a saved gap report offers no repair, in words. */
const NO_REPAIR_REASON: Record<Exclude<RiprActionableGapQueueState, 'topActionableGap'>, string> = {
  noAction: 'the report lists nothing to repair',
  reportOnly: 'the report lists gaps to read, none ready to repair',
  staticLimitOnly: 'the report has no gap ready to repair, and some hit a static analysis limit',
  blocked: 'the report is blocked',
  missing: 'there is no saved report',
  malformed: 'the report cannot be read',
  unsupportedSchema: 'the report comes from an incompatible ripr version',
  wrongRoot: 'the report is for another folder',
  stale: 'the report is out of date',
  unsafePath: 'the report names a path outside this folder',
  unsafeCommand: 'the report holds a command ripr would not write',
  noWorkspace: 'no folder is open'
};

export function workspaceActionableState(queue: RiprActionableGapQueueStatus): string {
  if (queue.state === 'topActionableGap') {
    const gaps = queue.actionableGaps ?? 1;
    return `${gaps} ${gaps === 1 ? 'gap' : 'gaps'} ready to repair (${queue.relativePath})`;
  }
  const reason = NO_REPAIR_REASON[queue.state];
  return queue.state === 'noWorkspace' ? reason : `${reason} (${queue.relativePath})`;
}

export function currentFileActionableState(
  queue: RiprActionableGapQueueStatus,
  activeRelativePath: string | undefined
): string {
  if (!activeRelativePath) {
    return 'no file that ripr reads in this folder is active';
  }
  if (queue.state !== 'topActionableGap') {
    return `no repair offered, because ${NO_REPAIR_REASON[queue.state]} (${activeRelativePath})`;
  }
  if (queue.sourceFile && sameWorkspaceRelativePath(activeRelativePath, queue.sourceFile)) {
    return `has the gap to repair first (${activeRelativePath})`;
  }
  return `the gap to repair first is in ${queue.sourceFile ?? 'a file the report does not name'}, not here (${activeRelativePath})`;
}

function sameWorkspaceRelativePath(left: string, right: string): boolean {
  return normalizePath(left) === normalizePath(right);
}

export function actionableGapQueueStatusLines(
  statusKind: RiprStatusKind,
  queue: RiprActionableGapQueueStatus,
  workspaceRoot: string | undefined
): string[] {
  if (queue.state === 'noWorkspace') {
    return [];
  }
  if (statusKind === 'stale' && actionableGapQueueCanBecomeStale(queue.state)) {
    return [
      `Actionable gap queue: stale; ${queue.relativePath} exists, but editor evidence is stale.`,
      'Refresh saved-workspace evidence before acting on the queue.',
      'Actionable gap queue is advisory static evidence only; it does not prove runtime adequacy, mutation coverage, policy eligibility, or gate status.'
    ];
  }
  switch (queue.state) {
    case 'missing':
      return [
        `Actionable gap queue: missing; ${queue.relativePath} was not found.`,
        'Next safe queue action: none required. The queue is optional repository evidence; ripr diagnostics, hover and code actions work without it.'
      ];
    case 'malformed':
      return [
        `Actionable gap queue: malformed; ${queue.relativePath} could not be parsed as an actionable-gaps packet.`,
        queue.detail ?? 'No parser detail was reported.',
        'Queue repair actions are suppressed.'
      ];
    case 'unsupportedSchema':
      return [
        `Actionable gap queue: malformed; ${queue.relativePath} uses an unsupported actionable-gaps schema.`,
        queue.detail ?? 'No schema detail was reported.',
        'Queue repair actions are suppressed.'
      ];
    case 'wrongRoot':
      return [
        `Actionable gap queue: wrong root; queue root ${queue.repoRoot ?? 'unknown'} does not match this workspace.`,
        `Expected workspace root: ${workspaceRoot ?? 'unknown'}.`,
        'Queue repair actions are suppressed.'
      ];
    case 'stale':
      return [
        `Actionable gap queue: stale; ${queue.relativePath} reports stale upstream evidence.`,
        queue.detail ?? 'Refresh saved-workspace evidence before acting on the queue.',
        'Queue repair actions are suppressed.'
      ];
    case 'unsafePath':
      return [
        `Actionable gap queue: unsafe path; ${queue.relativePath} references a path outside this workspace.`,
        queue.detail ?? 'No path detail was reported.',
        'Queue repair actions are suppressed.'
      ];
    case 'unsafeCommand':
      return [
        `Actionable gap queue: unsafe command; ${queue.relativePath} contains a command payload outside the editor safety contract.`,
        queue.detail ?? 'No command detail was reported.',
        'Queue repair actions are suppressed.'
      ];
    case 'blocked':
      return [
        `Actionable gap queue: blocked; ${queue.relativePath} has bounded run limitations or producer exclusion reasons.`,
        queue.detail ?? 'No limitation detail was reported.',
        'Queue repair actions are suppressed.'
      ];
    case 'topActionableGap':
      return actionableGapQueueTopLines(queue);
    case 'reportOnly':
      return [
        `Actionable gap queue: report-only; ${queue.relativePath} has no repairable queue item.`,
        `Report-only gaps: ${queue.reportOnlyGaps ?? 0}. Static-limit-only gaps: ${queue.staticLimitOnlyGaps ?? 0}.`,
        'No local queue repair action is projected from report-only evidence.'
      ];
    case 'staticLimitOnly':
      return [
        `Actionable gap queue: static-limit-only; ${queue.relativePath} has no repairable queue item.`,
        `Static-limit-only gaps: ${queue.staticLimitOnlyGaps ?? 0}.`,
        'Static-limit-only evidence is advisory and must not become a repair packet without a typed repair route.'
      ];
    case 'noAction':
      return [
        `Actionable gap queue: no actionable gap; ${queue.relativePath} reports zero safe repair packets.`,
        'No local queue repair action is projected from this packet.',
        'No-action queue state does not prove runtime adequacy, mutation coverage, policy eligibility, or gate status.'
      ];
  }
}

export function actionableGapQueueTopLines(queue: RiprActionableGapQueueStatus): string[] {
  const lines = [
    `Actionable gap queue: top repair ready; ${queue.relativePath} is advisory.`,
    `Actionable gaps: ${queue.actionableGaps ?? 1}. Report-only gaps: ${queue.reportOnlyGaps ?? 0}. Static-limit-only gaps: ${queue.staticLimitOnlyGaps ?? 0}.`
  ];
  if (queue.topRepair) {
    lines.push(`Top repair: ${queue.topRepair}`);
  }
  const identity = queue.canonicalGapId ?? queue.seamId ?? queue.findingId;
  if (identity) {
    lines.push(`Gap identity: ${identity}`);
  }
  if (queue.changedBehavior) {
    lines.push(`Changed behavior: ${queue.changedBehavior}`);
  }
  if (queue.why) {
    lines.push(`Why this matters: ${queue.why}`);
  }
  if (queue.missingDiscriminator) {
    lines.push(`Missing check: ${queue.missingDiscriminator}`);
  }
  if (queue.focusedProofIntent) {
    lines.push(`Focused proof intent: ${queue.focusedProofIntent}`);
  }
  if (queue.language) {
    lines.push(`Language: ${queue.language}${queue.languageStatus ? ` (${queue.languageStatus})` : ''}`);
  }
  if (queue.relatedTest) {
    lines.push(`Related test: ${queue.relatedTest}`);
  }
  if (queue.targetTestType) {
    lines.push(`Target test type: ${queue.targetTestType}`);
  }
  if (queue.assertionShape) {
    lines.push(`Target assertion: ${queue.assertionShape}`);
  }
  if (queue.verifyCommand) {
    lines.push(`Verify: ${queue.verifyCommand}`);
  }
  if (queue.receiptCommandOrPath) {
    lines.push(`Receipt: ${queue.receiptCommandOrPath}`);
  }
  if (queue.confidenceBasis) {
    lines.push(`Confidence basis: ${queue.confidenceBasis}`);
  }
  lines.push('Next safe queue action: inspect the related test or matching diagnostic; copying the repair packet is a later queue action.');
  lines.push('Actionable gap queue is advisory static evidence only; it does not prove runtime adequacy, mutation coverage, policy eligibility, or gate status.');
  return lines;
}


async function workspaceRedirectRoots(workspaceRoot: string): Promise<string[]> {
  try {
    return [workspaceRoot, await fs.realpath(workspaceRoot)];
  } catch {
    return [workspaceRoot];
  }
}

export async function readActionableGapQueueStatus(
  workspaceRoot: string,
  readFile: ActionableGapQueueFileReader
): Promise<RiprActionableGapQueueStatus> {
  const filePath = setupFilePath(workspaceRoot, ACTIONABLE_GAP_QUEUE_RELATIVE_PATH);
  let raw: string | undefined;
  try {
    raw = await readFile(filePath);
  } catch (error) {
    return {
      relativePath: ACTIONABLE_GAP_QUEUE_RELATIVE_PATH,
      path: filePath,
      state: 'malformed',
      detail: error instanceof Error ? error.message : String(error)
    };
  }
  if (raw === undefined) {
    return {
      relativePath: ACTIONABLE_GAP_QUEUE_RELATIVE_PATH,
      path: filePath,
      state: 'missing',
      detail: 'actionable-gaps queue not generated; optional repository evidence'
    };
  }
  return validateActionableGapQueue(raw, workspaceRoot, filePath, await workspaceRedirectRoots(workspaceRoot));
}

function staleFreshness(value: Record<string, unknown>): boolean {
  const freshness = stringField(value, 'freshness');
  if (freshness === 'stale') {
    return true;
  }
  const editorContext = objectField(value, 'editor_context');
  return editorContext ? stringField(editorContext, 'freshness') === 'stale' : false;
}

export function validateActionableGapQueue(
  raw: string,
  workspaceRoot: string,
  filePath: string,
  redirectRoots: readonly string[]
): RiprActionableGapQueueStatus {
  const base = {
    relativePath: ACTIONABLE_GAP_QUEUE_RELATIVE_PATH,
    path: filePath
  };
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    return {
      ...base,
      state: 'malformed',
      detail: error instanceof Error ? error.message : String(error)
    };
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return {
      ...base,
      state: 'malformed',
      detail: 'actionable-gaps JSON root is not an object'
    };
  }
  const queue = parsed as Record<string, unknown>;
  if (
    stringField(queue, 'schema_version') !== '0.1' ||
    stringField(queue, 'tool') !== 'ripr' ||
    stringField(queue, 'report') !== 'actionable-gaps'
  ) {
    return {
      ...base,
      state: 'unsupportedSchema',
      detail: 'expected ripr actionable-gaps report schema_version 0.1'
    };
  }
  const repoRoot = stringField(queue, 'root');
  if (!rootMatchesWorkspace(repoRoot, workspaceRoot)) {
    return {
      ...base,
      state: 'wrongRoot',
      repoRoot,
      detail: 'actionable-gaps root does not match the active workspace'
    };
  }
  if (stringField(queue, 'status') === 'stale' || staleFreshness(queue)) {
    return {
      ...base,
      state: 'stale',
      detail: 'actionable-gaps report freshness is stale'
    };
  }
  const runLimitations = queue['run_limitations'];
  if (Array.isArray(runLimitations) && runLimitations.length > 0) {
    return {
      ...base,
      state: 'blocked',
      detail: 'actionable-gaps report carries run_limitations, so counts are not complete repo truth'
    };
  }
  const packets = queue['packets'];
  if (!Array.isArray(packets)) {
    return {
      ...base,
      state: 'malformed',
      detail: 'actionable-gaps report must contain packets[]'
    };
  }
  const summary = objectField(queue, 'summary');
  const actionableGaps = summary ? numberFieldValue(summary, 'actionable_gaps') : undefined;
  const packetsEmitted = summary ? numberFieldValue(summary, 'packets_emitted') : undefined;
  if (packets.length === 0) {
    if (actionableGaps === 0 && packetsEmitted === 0) {
      return {
        ...base,
        state: 'noAction',
        actionableGaps,
        packetsEmitted
      };
    }
    return {
      ...base,
      state: 'malformed',
      detail: 'empty actionable-gaps report must carry completed zero-count summary'
    };
  }

  let reportOnlyGaps = 0;
  let staticLimitOnlyGaps = 0;
  let noActionGaps = 0;
  let topActionable: Record<string, unknown> | undefined;
  for (const packet of packets) {
    if (!packet || typeof packet !== 'object' || Array.isArray(packet)) {
      return {
        ...base,
        state: 'malformed',
        detail: 'actionable-gaps packets must be objects'
      };
    }
    const packetObject = packet as Record<string, unknown>;
    const packetPaths = actionableGapQueuePacketPaths(packetObject);
    if (packetPaths.some((packetPath) => !firstPrPathIsWorkspaceLocal(packetPath))) {
      return {
        ...base,
        state: 'unsafePath',
        detail: 'actionable-gaps packet path is outside the workspace'
      };
    }
    const relatedVerifyIsBounded = actionableGapQueueRelatedVerifyIsBounded(packetObject);
    for (const { command, role } of actionableGapQueuePacketCommands(packetObject)) {
      if (
        !actionableGapQueueCommandIsSafe(command, redirectRoots)
        && !(role === 'verify' && relatedVerifyIsBounded)
      ) {
        return {
          ...base,
          state: 'unsafeCommand',
          detail: 'actionable-gaps packet command payload is not safe for editor projection'
        };
      }
    }
    if (stringField(packetObject, 'gap_state') === 'actionable') {
      const exclusions = packetObject.projection_exclusion_reasons;
      if (
        stringField(packetObject, 'repair_route_source') !== 'canonical_item.repair_route'
        || !(stringField(packetObject, 'verify_command_source') === 'canonical_item.verify_command' || relatedVerifyIsBounded)
        || packetObject.public_projection_eligible !== true
        || !Array.isArray(exclusions)
        || !exclusions.every(reason => typeof reason === 'string')
        || exclusions.length > 0
      ) {
        return {
          ...base, state: 'blocked',
          detail: Array.isArray(exclusions) && exclusions.length > 0
            && exclusions.every(reason => typeof reason === 'string')
            ? `producer excluded packet from projection: ${exclusions.join(', ')}`
            : 'producer did not mark every actionable packet safe for public projection'
        };
      }
      if (!stringField(packetObject, 'canonical_gap_id')) {
        return {
          ...base,
          state: 'blocked',
          detail: 'actionable packet is missing canonical_gap_id'
        };
      }
      if (!stringField(packetObject, 'verify_command') || !stringField(packetObject, 'receipt_command_or_path')) {
        return {
          ...base,
          state: 'malformed',
          detail: 'actionable packet is missing verify or receipt payload'
        };
      }
      topActionable ??= packetObject;
    } else if (packetIsStaticLimitOnly(packetObject)) {
      staticLimitOnlyGaps += 1;
    } else if (packetIsReportOnly(packetObject)) {
      reportOnlyGaps += 1;
    } else if (packetIsNoAction(packetObject)) {
      noActionGaps += 1;
    }
  }

  if (!topActionable) {
    if (staticLimitOnlyGaps > 0) {
      return {
        ...base,
        state: 'staticLimitOnly',
        actionableGaps,
        packetsEmitted,
        reportOnlyGaps,
        staticLimitOnlyGaps
      };
    }
    if (reportOnlyGaps > 0) {
      return {
        ...base,
        state: 'reportOnly',
        actionableGaps,
        packetsEmitted,
        reportOnlyGaps,
        staticLimitOnlyGaps
      };
    }
    if (noActionGaps === packets.length) {
      return {
        ...base,
        state: 'noAction',
        actionableGaps,
        packetsEmitted,
        reportOnlyGaps,
        staticLimitOnlyGaps
      };
    }
    return {
      ...base,
      state: 'blocked',
      detail: 'actionable-gaps report has no validated actionable packet'
    };
  }

  const verifyCommand = stringField(topActionable, 'verify_command');
  const receiptCommandOrPath = stringField(topActionable, 'receipt_command_or_path');
  const canonicalGapId = stringField(topActionable, 'canonical_gap_id');
  return {
    ...base,
    state: 'topActionableGap',
    actionableGaps,
    packetsEmitted,
    reportOnlyGaps,
    staticLimitOnlyGaps,
    topRepair: stringField(topActionable, 'repair_kind'),
    sourceFile: stringField(topActionable, 'source_file'),
    evidenceClass: stringField(topActionable, 'evidence_class'),
    actionability: stringField(topActionable, 'actionability'),
    changedBehavior: stringField(topActionable, 'changed_behavior'),
    missingDiscriminator: actionableGapPacketMissingDiscriminator(topActionable),
    focusedProofIntent: actionableGapPacketFocusedProofIntent(topActionable),
    why: stringField(topActionable, 'why'),
    canonicalGapId,
    seamId: stringField(topActionable, 'seam_id'),
    findingId: stringField(topActionable, 'finding_id'),
    language: actionableGapPacketLanguage(topActionable),
    languageStatus: actionableGapPacketLanguageStatus(topActionable),
    relatedTest: actionableGapPacketRelatedTest(topActionable),
    targetTestType: stringField(topActionable, 'target_test_type'),
    assertionShape: stringField(topActionable, 'assertion_shape'),
    verifyCommand,
    receiptCommandOrPath,
    confidenceBasis: stringField(topActionable, 'confidence_basis')
  };
}

function actionableGapPacketMissingDiscriminator(packet: Record<string, unknown>): string | undefined {
  return stringField(packet, 'missing_discriminator')
    ?? firstMissingDiscriminatorValue(packet)
    ?? stringField(packet, 'candidate_value_or_observer')
    ?? stringField(packet, 'assertion_shape');
}

function firstMissingDiscriminatorValue(packet: Record<string, unknown>): string | undefined {
  const discriminators = packet.missing_discriminators;
  if (!Array.isArray(discriminators)) {
    return undefined;
  }
  const first = discriminators[0];
  if (!first || typeof first !== 'object' || Array.isArray(first)) {
    return undefined;
  }
  return stringField(first as Record<string, unknown>, 'value');
}

function actionableGapPacketFocusedProofIntent(packet: Record<string, unknown>): string | undefined {
  return stringField(packet, 'focused_proof_intent')
    ?? stringField(packet, 'recommended_repair')
    ?? assertionShapeFocusedProofIntent(packet);
}

function assertionShapeFocusedProofIntent(packet: Record<string, unknown>): string | undefined {
  const assertionShape = stringField(packet, 'assertion_shape');
  return assertionShape ? `Add or strengthen \`${assertionShape}\`.` : undefined;
}

function actionableGapQueuePacketPaths(packet: Record<string, unknown>): string[] {
  const observer = objectField(packet, 'related_test_or_observer');
  const anchor = objectField(packet, 'primary_anchor');
  const receiptPath = actionableGapQueueReceiptPath(packet);
  return [
    stringField(packet, 'source_file'),
    stringField(packet, 'target_test'),
    stringField(packet, 'target_file'),
    anchor ? stringField(anchor, 'file') : undefined,
    observer ? stringField(observer, 'file') : undefined,
    observer ? stringField(observer, 'path') : undefined,
    observer ? stringField(observer, 'related_test') : undefined,
    observer ? stringField(observer, 'test') : undefined,
    observer ? stringField(observer, 'target_file') : undefined,
    receiptPath
  ].filter((value): value is string => value !== undefined);
}

function actionableGapQueuePacketCommands(packet: Record<string, unknown>): Array<{
  command: string; role: 'verify' | 'receipt';
}> {
  // Preserve raw bytes for the safety check; trimming first could hide a
  // leading/trailing line break in a copied shell command.
  const rawString = (field: string): string | undefined => {
    const value = packet[field];
    return typeof value === 'string' && value.trim() !== '' ? value : undefined;
  };
  const commands: Array<{ command: string; role: 'verify' | 'receipt' }> = [];
  const verify = rawString('verify_command');
  if (verify) {
    commands.push({ command: verify, role: 'verify' });
  }
  const receipt = rawString('receipt_command_or_path');
  if (receipt && looksLikeActionableQueueCommand(receipt)) {
    commands.push({ command: receipt, role: 'receipt' });
  }
  return commands;
}

function actionableGapQueueReceiptPath(packet: Record<string, unknown>): string | undefined {
  const receipt = stringField(packet, 'receipt_command_or_path');
  return receipt && !looksLikeActionableQueueCommand(receipt) ? receipt : undefined;
}

function looksLikeActionableQueueCommand(value: string): boolean {
  const normalized = value.trim();
  return normalized.startsWith('cargo ') || normalized.startsWith('ripr ');
}

function packetIsStaticLimitOnly(packet: Record<string, unknown>): boolean {
  return stringField(packet, 'gap_state') === 'static_limit_only'
    || stringField(packet, 'actionability') === 'static_limit_only';
}

function packetIsReportOnly(packet: Record<string, unknown>): boolean {
  return stringField(packet, 'gap_state') === 'report_only'
    || stringField(packet, 'actionability') === 'report_only';
}

function packetIsNoAction(packet: Record<string, unknown>): boolean {
  const state = stringField(packet, 'gap_state');
  const actionability = stringField(packet, 'actionability');
  return actionability === 'no_action'
    || state === 'already_improved'
    || state === 'already_observed'
    || state === 'baseline_only'
    || state === 'internal'
    || state === 'internal_only'
    || state === 'no_actionable_seam'
    || state === 'not_policy_targeted'
    || state === 'resolved'
    || state === 'suppressed'
    || state === 'acknowledged'
    || state === 'waived';
}

function actionableGapPacketLanguage(packet: Record<string, unknown>): string | undefined {
  const direct = stringField(packet, 'language');
  if (direct) {
    return direct;
  }
  return firstRawFindingString(packet, 'language');
}

function actionableGapPacketLanguageStatus(packet: Record<string, unknown>): string | undefined {
  const direct = stringField(packet, 'language_status');
  if (direct) {
    return direct;
  }
  return firstRawFindingString(packet, 'language_status');
}

function actionableGapPacketRelatedTest(packet: Record<string, unknown>): string | undefined {
  const observer = objectField(packet, 'related_test_or_observer');
  return stringField(packet, 'target_test')
    ?? (observer ? stringField(observer, 'related_test') : undefined)
    ?? (observer ? stringField(observer, 'test') : undefined)
    ?? (observer ? stringField(observer, 'file') : undefined);
}

function firstRawFindingString(packet: Record<string, unknown>, field: string): string | undefined {
  const findings = packet['raw_findings'];
  if (!Array.isArray(findings)) {
    return undefined;
  }
  for (const finding of findings) {
    if (finding && typeof finding === 'object' && !Array.isArray(finding)) {
      const value = stringField(finding as Record<string, unknown>, field);
      if (value) {
        return value;
      }
    }
  }
  return undefined;
}

export function actionableGapQueueCommandIsSafe(command: string, redirectRoots: readonly string[]): boolean {
  const windowsQuoting = isWindowsHost();
  if (hasUnsafeShellMetacharacter(command, windowsQuoting)) {
    return false;
  }
  const normalized = command.trim().replace(/\s+/g, ' ');
  // Decode the quoted words permitted by the existing passive safety grammar
  // (single quotes, and the server's console double quotes on Windows),
  // including quoted fragments of flags. This is display admission, not a
  // shell evaluator or command-execution authority.
  const words = (command.match(/(?:'[^']*'|"(?:[^"]|"")*"|[^\s'"])+/g) ?? [])
    .map(word => word.replace(/'/g, '').replace(/""/g, '\0').replace(/"/g, '').replace(/\0/g, '"'));
  const decoded = words.join(' ').replace(/\\/g, '/');
  const broadSnapshot = decoded.includes('ripr agent verify')
    && decoded.includes('--before') && decoded.includes('--after')
    && decoded.includes('repo-exposure.json');
  return normalized !== ''
    && !broadSnapshot
    && !testRunnerCommandLeavesScope(normalized)
    && redirectStaysInWorkspace(normalized, redirectRoots, windowsQuoting)
    && ACTIONABLE_QUEUE_SAFE_COMMAND_PREFIXES.some((prefix) =>
      normalized === prefix || normalized.startsWith(`${prefix} `)
    );
}

function actionableGapQueueRelatedVerifyIsBounded(packet: Record<string, unknown>): boolean {
  if (stringField(packet, 'verify_command_source') !== 'related_test_or_observer.name') {
    return false;
  }
  const related = objectField(packet, 'related_test_or_observer');
  const file = related ? stringField(related, 'file') : undefined;
  const name = related ? stringField(related, 'name') : undefined;
  const command = packet.verify_command;
  if (!file || !name || typeof command !== 'string' || hasUnsafeShellMetacharacter(command, isWindowsHost())) {
    return false;
  }
  // RIPR-SPEC-0057's existing typed-target fallback: the projector derives
  // exactly this package/filter pair from its related target. Do not broaden
  // the command-prefix list to all Cargo tests or infer another proof route.
  const target = file.replace(/\\/g, '/');
  const packageName = target.startsWith('crates/') ? target.split('/')[1]
    : target.startsWith('xtask/') ? 'xtask' : undefined;
  return Boolean(packageName && /^[A-Za-z0-9_][A-Za-z0-9_.-]*$/.test(packageName)
    && /^[A-Za-z0-9_][A-Za-z0-9_:-]*$/.test(name)
    && command.trim() === `cargo test -p ${packageName} ${name}`);
}

const ACTIONABLE_QUEUE_SAFE_COMMAND_PREFIXES = [
  'cargo xtask evidence-quality-audit',
  'cargo xtask evidence-quality-scorecard',
  'cargo xtask fixtures',
  'cargo xtask goldens check',
  'ripr agent verify',
  'ripr agent receipt',
  'ripr outcome',
  'ripr first-pr',
  'ripr start-here',
  ...TEST_RUNNER_VERIFY_COMMAND_PREFIXES
];