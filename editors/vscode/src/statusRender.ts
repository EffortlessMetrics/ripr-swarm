/**
 * Pure status-bar render helpers extracted from client.ts (#2554).
 *
 * These functions map a `RiprStatusKind` / `RiprStatusState` to the
 * status-bar text, summary, theme-color pair, and main-item visibility.
 * They have no dependence on `RiprClientController` instance state and no
 * dependency on the line-renderer cluster (`statusTooltip`,
 * `repairFirstStatusLines`, …) that stays in `client.ts`.
 */
import * as vscode from 'vscode';

export type RiprStatusKind =
  | 'disabled'
  | 'noWorkspace'
  | 'noProject'
  | 'workspaceUntrusted'
  | 'workspaceAmbiguous'
  | 'resolvingServer'
  | 'serverUnavailable'
  | 'serverFailed'
  | 'circuitOpen'
  | 'starting'
  | 'analysisQueued'
  | 'ready'
  | 'analysisRunning'
  | 'analysisReady'
  | 'analysisNothingToCheck'
  | 'analysisFiltered'
  | 'analysisLimited'
  | 'analysisDeferred'
  | 'analysisStaticLimit'
  | 'languageNotEnabled'
  | 'gapActionable'
  | 'gapNoAction'
  | 'gapArtifactWarning'
  | 'noActionableSeams'
  | 'noEnabledLanguages'
  | 'stale'
  | 'analysisFailed'
  | 'stopped';

export interface RiprStatusState {
  kind: RiprStatusKind;
  summary: string;
  detail?: string;
  enabledLanguages?: string[];
  /** Typed unavailable-language rows from the latest `ripr/analysisStatus` (#2962). */
  unavailableLanguages?: RiprUnavailableLanguageStatus[];
  nextStep?: string;
}

export interface RiprUnavailableLanguageStatus {
  language: string;
  file_count?: number;
  recovery?: string | null;
  availability_state?: string | null;
  remediation?: string[];
}

export interface FirstUsefulActionStatus {
  status: string;
  actionKind: string;
  title: string;
  generatedAt?: string;
  seamId?: string;
  selectedLocation?: string;
  missingDiscriminator?: string;
  target?: string;
  relatedTest?: string;
  verifyCommand?: string;
  receiptCommand?: string;
  fallback?: string;
  reportPath: string;
  warningCount: number;
}

/**
 * Background + foreground `ThemeColor` pair for the status bar item, or
 * `undefined` for the default idle/OK colour. The mapping follows VS Code's
 * documented convention (`statusBarItem.errorBackground`,
 * `statusBarItem.warningBackground` — note: `statusBar.*Background` does not
 * exist; the correct key is `statusBarItem.*`):
 *
 * - error (red): the analysis run failed, the server binary is missing, or
 *   a resolved server failed to start. These need user attention.
 * - warning (yellow): limited runs (`analysisLimited` — the server completed
 *   the run but withheld evidence, #4326), the workspace is untrusted or
 *   ambiguous, or the gap-artifact validation flagged something. These are
 *   degraded-but-not-failed states. Unsaved-buffer `stale` uses the default
 *   colour (#5319). `analysisDeferred` (interactive save deferred the spot
 *   inventory, `seams_deferred`) also uses the default colour: it is the
 *   normal state after every save, so a warning there would be the steady
 *   state (#17414 finding 7). The text names what the save did check; the
 *   icon, tooltip and Show Status disclose the deferred part.
 *   `analysisFiltered` uses the default colour for the same reason: a full
 *   refresh of a project whose only findings are hidden preview findings ends
 *   there every time, and its text already says findings are hidden.
 *   `analysisStaticLimit` (a `limited` run whose components all completed,
 *   so the limit comes from findings that name a static analysis limit) also
 *   uses the default colour: a refresh re-derives the same limit, so on such a
 *   workspace a warning would be the steady state (#19689 finding 1). Its
 *   `$(info)` icon and text still disclose it.
 * - default: transient (analysisRunning/starting/analysisQueued), idle
 *   (ready/analysisReady/gapActionable/...), and the initial `stopped`
 *   state. Setting a colour here would cry wolf; the codicon + text already
 *   convey the state. `stopped` is the extension's initial state and must
 *   not turn the bar red on startup.
 */
export interface StatusBarColors {
  background: vscode.ThemeColor;
  foreground: vscode.ThemeColor;
}

/**
 * Whether the main status-bar item should occupy shared status-bar space.
 *
 * Hide `disabled`: `ripr.enabled` already documents that it controls status,
 * and the user has explicitly opted out of editor analysis.
 * Keep `serverUnavailable` visible (`ripr: server missing`). #5319 hid it on
 * the premise that the missing-server popup replaces it, but that popup is a
 * transient toast: once it is dismissed or times out, nothing says ripr is not
 * running (#13638). A missing server is not keystroke noise (that was the
 * per-edit `stale` colour #5319 removed); it is a persistent, actionable
 * failure, and clicking the item runs Show Status with the recovery.
 * Keep `noWorkspace` visible. Opening a loose file is not an opt-out; the item
 * remains the persistent next-step cue (`ripr: open workspace`) because the
 * walkthrough is one-shot and this change adds no visibility setting.
 * Other error and warning states stay visible so they can still demand attention.
 */
export function shouldShowMainStatusBar(kind: RiprStatusKind): boolean {
  return kind !== 'disabled';
}

/**
 * `analysisLimited` is intentionally not projectable (#4326): the run withheld
 * evidence, `analysisDeferred` likewise lacks spot and gap evidence, and
 * `analysisStaticLimit` has findings ripr could not trace, so the
 * first-useful-action report must not be projected over the
 * degraded warning, and the `stale`-kind "editor evidence is stale" branch does
 * not apply to it either.
 */
export function canProjectFirstUsefulAction(kind: RiprStatusKind): boolean {
  return kind === 'starting'
    || kind === 'analysisQueued'
    || kind === 'analysisRunning'
    || kind === 'analysisReady'
    || kind === 'gapActionable'
    || kind === 'gapNoAction'
    || kind === 'noActionableSeams'
    || kind === 'noEnabledLanguages'
    || kind === 'ready';
}

export function shouldInlineFirstUsefulAction(kind: RiprStatusKind): boolean {
  return canProjectFirstUsefulAction(kind)
    && kind !== 'gapActionable'
    && kind !== 'gapNoAction';
}

/**
 * Status-bar text. Every state has its own words: the icon and the theme
 * background repeat the meaning, they never carry it alone (#17835), so the
 * state reads the same for a screen reader, a color-blind user and a theme
 * that draws the icons differently.
 */
export function statusText(kind: RiprStatusKind, firstAction?: FirstUsefulActionStatus): string {
  if (firstAction && shouldInlineFirstUsefulAction(kind)) {
    if (
      firstAction.status === 'stale' ||
      firstAction.status === 'missing_required_artifact' ||
      firstAction.status === 'unchanged_after_attempt'
    ) {
      return '$(warning) ripr: first action needs attention';
    }
    if (
      firstAction.status === 'already_improved' ||
      firstAction.status === 'baseline_only' ||
      firstAction.status === 'no_actionable_seam' ||
      firstAction.status === 'suppressed' ||
      firstAction.status === 'acknowledged' ||
      firstAction.status === 'waived'
    ) {
      return '$(pass) ripr: no repair needed';
    }
    return '$(lightbulb) ripr: first action ready';
  }
  switch (kind) {
    case 'disabled':
      return '$(circle-slash) ripr: disabled';
    case 'noWorkspace':
      return '$(folder) ripr: open workspace';
    case 'noProject':
      return '$(debug-start) ripr: no project found';
    case 'workspaceUntrusted':
      return '$(shield) ripr: untrusted workspace';
    case 'workspaceAmbiguous':
      return '$(warning) ripr: select root';
    case 'resolvingServer':
      return '$(sync~spin) ripr: resolving';
    case 'serverUnavailable':
      return '$(warning) ripr: server missing';
    case 'serverFailed':
      return '$(warning) ripr: server failed';
    case 'circuitOpen':
      return '$(error) ripr: server stopped';
    case 'starting':
      return '$(sync~spin) ripr: starting';
    case 'ready':
      return '$(pass) ripr: ready';
    case 'analysisQueued':
      return '$(clock) ripr: queued';
    case 'analysisRunning':
      return '$(sync~spin) ripr: analyzing';
    case 'analysisReady':
      return '$(check) ripr: diagnostics';
    case 'analysisNothingToCheck':
      return '$(dash) ripr: nothing to check';
    case 'analysisFiltered':
      return '$(filter) ripr: findings hidden';
    case 'analysisLimited':
      return '$(warning) ripr: limited';
    case 'analysisDeferred':
      return '$(history) ripr: changes checked';
    case 'analysisStaticLimit':
      return '$(info) ripr: static limit';
    case 'languageNotEnabled':
      return '$(warning) ripr: language off';
    case 'gapActionable':
      return '$(lightbulb) ripr: gap ready';
    case 'gapNoAction':
      return '$(pass) ripr: gap clear';
    case 'gapArtifactWarning':
      return '$(warning) ripr: gap blocked';
    case 'noActionableSeams':
      return '$(circle-slash) ripr: no spots';
    case 'noEnabledLanguages':
      return '$(circle-slash) ripr: languages off';
    case 'stale':
      return '$(circle-outline) ripr: unsaved changes';
    case 'analysisFailed':
      return '$(error) ripr: failed';
    case 'stopped':
    default:
      return 'ripr: stopped';
  }
}

export function statusSummary(status: RiprStatusState, firstAction?: FirstUsefulActionStatus): string {
  if (!firstAction || !shouldInlineFirstUsefulAction(status.kind)) {
    return status.summary;
  }
  return `${status.summary} First useful action: ${firstAction.title}`;
}

/**
 * The server's `continuation_or_inspect_route` names a protocol request, which
 * a VS Code user cannot send, so the status names the terminal command (#21107).
 */
const READ_EVERY_FINDING_STEP =
  'run `ripr check --format human-full` in a terminal to read every finding. A smaller diff leaves fewer out.';

/**
 * Lines derived from `ripr.collectWorkspaceStatus` when the stored delivery
 * budget overflowed. This surfaces the same omission record the server JSON
 * carries (#2596 machine-status parity); it does not restate Problems entries.
 */
export function workspaceStatusDeliveryBudgetLines(
  wsStatus: Record<string, unknown>
): string[] {
  const budget = wsStatus['diagnostic_budget'];
  if (!budget || typeof budget !== 'object') {
    return [];
  }
  const record = budget as Record<string, unknown>;
  if (record['overflowed'] !== true) {
    return [];
  }
  const deliveryOmitted = deliveryOmittedCount(record);
  const reasons = overflowReasonNames(record);
  const byteOverflow = reasons.includes('serialized_byte_limit');

  if (deliveryOmitted > 0) {
    const selected = record['selected_count'];
    const eligible = record['eligible_items'];
    const selectedText = typeof selected === 'number' ? String(selected) : '?';
    const eligibleText = typeof eligible === 'number' ? String(eligible) : '?';
    return [
      `ripr diagnostic delivery budget: ${selectedText} selected, ${deliveryOmitted} omitted (${eligibleText} eligible items); displayed diagnostics are a bounded subset and the result is incomplete.`,
      `Next safe action: ${READ_EVERY_FINDING_STEP}`,
    ];
  }

  if (byteOverflow) {
    return [
      'ripr diagnostic delivery budget: serialized diagnostic payload exceeds the byte cap; delivery is incomplete.',
      `Next safe action: ${READ_EVERY_FINDING_STEP}`,
    ];
  }

  return [];
}

function deliveryOmittedCount(record: Record<string, unknown>): number {
  const omittedItems = record['omitted'];
  if (Array.isArray(omittedItems)) {
    return omittedItems.filter((item) => {
      if (!item || typeof item !== 'object') {
        return false;
      }
      return (item as Record<string, unknown>)['reason'] !== 'profile_filtered';
    }).length;
  }
  const raw = record['omitted_count'];
  return typeof raw === 'number' ? raw : 0;
}

function overflowReasonNames(record: Record<string, unknown>): string[] {
  const reasons = record['overflow_reasons'];
  if (!Array.isArray(reasons)) {
    return [];
  }
  return reasons.filter((reason): reason is string => typeof reason === 'string');
}

export function statusBarColors(kind: RiprStatusKind): StatusBarColors | undefined {
  switch (kind) {
    case 'analysisFailed':
    case 'serverUnavailable':
    case 'serverFailed':
    case 'circuitOpen':
      return {
        background: new vscode.ThemeColor('statusBarItem.errorBackground'),
        foreground: new vscode.ThemeColor('statusBarItem.errorForeground'),
      };
    case 'analysisLimited':
    case 'languageNotEnabled':
    case 'workspaceAmbiguous':
    case 'workspaceUntrusted':
    case 'gapArtifactWarning':
      return {
        background: new vscode.ThemeColor('statusBarItem.warningBackground'),
        foreground: new vscode.ThemeColor('statusBarItem.warningForeground'),
      };
    default:
      return undefined;
  }
}
