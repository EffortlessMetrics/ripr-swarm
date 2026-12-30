/**
 * Plain-language lead lines for `ripr: Show Status` and
 * `ripr: Show Main Analysis Limit` (#17414 finding 6).
 *
 * These helpers only choose wording and order. They never invent a state:
 * every sentence is keyed off a typed state the caller already has, unknown
 * server tokens fall back to a generic sentence, and the raw machine fields
 * stay available in a labelled details part. No `vscode` import, so the
 * helpers are testable without an extension host.
 */

/**
 * Actionable-gap queue states as read by `readActionableGapQueueStatus`.
 * Kept as a plain string so this module does not depend on client.ts.
 */
export type RepairQueueState = string;

/**
 * Whether the editor repair cockpit should open Show Status, before the
 * workspace/setup context. It leads whenever it carries something the user
 * must see: a saved queue (repairable, no-action, or any fail-closed reason
 * such as malformed, stale, wrong root or unsafe content) or a setup blocker.
 * Only an absent queue with no setup blocker - the normal first run - moves
 * the cockpit to a labelled details section after the user-facing summary.
 */
export function repairCockpitLeadsStatus(queueState: RepairQueueState, setupBlocked: boolean): boolean {
  if (setupBlocked) {
    return true;
  }
  return queueState !== 'missing' && queueState !== 'noWorkspace';
}

/** Header that labels the demoted cockpit block. */
export const REPAIR_COCKPIT_DETAILS_HEADER = 'Details - editor repair cockpit (no saved gap report yet):';

/**
 * The single plain line that replaces the cockpit at the top of Show Status
 * when no saved gap report exists. It says the report is optional, which is
 * the same contract the queue section states; it does not name a producer
 * command because no single user-facing command writes that report.
 */
export function missingRepairQueueLeadLine(relativePath: string): string {
  return `Repair queue: no saved gap report yet (${relativePath}). This is optional; ripr diagnostics, hover and code actions work without it.`;
}

/**
 * The Show Status line for a server that has no analysis snapshot yet
 * (#18817 finding 4). While the first analysis is queued or running, it says
 * so instead of asking for a save; otherwise it names the two ways to start
 * one, with the same file wording as the status bar next step, because the
 * workspace may be Python, TypeScript or JavaScript. `analysisInProgress` is the editor's own typed
 * status (queued, running or still starting), not a guess from this line.
 */
export function noSnapshotWorkspaceStatusLine(analysisInProgress: boolean, refreshCommandTitle: string): string {
  if (analysisInProgress) {
    return 'ripr workspace status: No results yet. The first analysis is still running; results appear when it finishes.';
  }
  return `ripr workspace status: No analysis yet. Open or save a Rust or enabled preview-language file, or run ${refreshCommandTitle}, to start one.`;
}

export interface TopLimitationFields {
  status?: string;
  category?: string;
  repairRoute?: string;
  whyNotActionable?: string;
  unlockCondition?: string;
}

/**
 * A plain sentence for a known limitation status/category from
 * `ripr.collectTopLimitation`. Unknown tokens return undefined so callers keep
 * the existing humanized-token fallback instead of guessing a meaning.
 */
export function topLimitationHeadline(fields: TopLimitationFields): string | undefined {
  const key = fields.status || fields.category || '';
  switch (key) {
    case 'canonical_static_limitation':
      return 'Some findings hit a static analysis limit: ripr could not see enough of the code path to tell whether a test would notice the change.';
    case 'analysis_outcome_incomplete':
      return 'The last analysis did not finish its full input, so missing findings are not a clean result.';
    case 'run_limited':
      return 'The current analysis run is limited and does not cover the full scope.';
    case 'limited_partial_scope':
      return 'Only part of the diff was analyzed because an analysis budget was reached.';
    case 'seams_deferred':
      return 'Interactive analysis deferred the full gap list to keep the editor responsive; the list shown is not complete yet.';
    case 'snapshot_stale':
      return 'The saved analysis is out of date for this workspace.';
    case 'analysis_failed_retained_snapshot':
      return 'The latest analysis failed; the results shown come from an earlier run.';
    case 'analysis_failed':
      return 'Analysis failed before any results were available.';
    case 'analysis_queued':
    case 'analysis_running':
      return 'Analysis is still in progress, so there are no current results to judge yet.';
    case 'no_snapshot':
      return 'ripr has not finished an analysis of this workspace yet.';
    case 'artifact_rejected':
      return 'A saved ripr report was rejected, so its findings are not used.';
    case 'workspace_ambiguous':
      return 'More than one workspace folder could be analyzed, so ripr has not picked one.';
    case 'input_invalid':
      return 'The selected workspace folder is not available for analysis.';
    case 'no_actionable_item':
      return 'ripr found findings, but none has a bounded next step under the default diagnostic profile.';
    default:
      return undefined;
  }
}

/** A plain "what to do" sentence for a known recovery route, or undefined. */
export function topLimitationNextStep(repairRoute: string | undefined, refreshCommandTitle: string): string | undefined {
  switch (repairRoute) {
    case 'refresh':
      return `Run ${refreshCommandTitle}, then check again.`;
    case 'wait_for_analysis':
      return 'Wait for the analysis to finish, then check again.';
    case 'inspect_full_evidence':
      return 'Hover the affected finding to read its named limit, or set ripr.diagnosticProfile to "full" to list findings the default profile hides.';
    case 'use_single_workspace_root_and_restart':
      return 'Run ripr: Select Workspace Root (or open a single folder), then run ripr: Restart Server.';
    case 'inspect_failure':
      return 'Open the ripr output to read the failure, then fix the cause and refresh.';
    default:
      return undefined;
  }
}

/**
 * The Show Main Analysis Limit report body: a plain-English lead (what the
 * limit means, what to do) followed by a labelled Details part that keeps the
 * raw server fields unchanged.
 */
export function topLimitationReportLines(fields: TopLimitationFields, refreshCommandTitle: string): string[] {
  const lines = ['ripr top limitation:'];
  const headline = topLimitationHeadline(fields);
  if (headline) {
    lines.push(`  ${headline}`);
  } else if (fields.whyNotActionable) {
    lines.push(`  ${capitalize(fields.whyNotActionable)}.`);
  } else {
    lines.push('  ripr reported an analysis limit; see the details below.');
  }
  const nextStep = topLimitationNextStep(fields.repairRoute, refreshCommandTitle);
  if (nextStep) {
    lines.push(`  What to do: ${nextStep}`);
  }
  // States where nothing was analyzed (a failed, pending or unselected run)
  // are not a static analysis limit, so they do not get that disclaimer.
  if (!NOT_ANALYZED_LIMITATION_KEYS.has(fields.status || fields.category || '')) {
    lines.push('  This is a static analysis limit, not a test result.');
  }
  const details: string[] = [];
  if (fields.category) {
    details.push(`    limitation_category: ${fields.category}`);
  }
  if (fields.repairRoute) {
    details.push(`    repair_route: ${fields.repairRoute}`);
  }
  if (fields.whyNotActionable) {
    details.push(`    why_not_actionable: ${fields.whyNotActionable}`);
  }
  if (fields.unlockCondition) {
    details.push(`    unlock_condition: ${fields.unlockCondition}`);
  }
  if (details.length > 0) {
    lines.push('  Details:', ...details);
  }
  return lines;
}

const NOT_ANALYZED_LIMITATION_KEYS: ReadonlySet<string> = new Set([
  'analysis_failed',
  'analysis_queued',
  'analysis_running',
  'no_snapshot',
  'workspace_ambiguous',
  'input_invalid'
]);

function capitalize(text: string): string {
  return text.length > 0 ? text[0].toUpperCase() + text.slice(1) : text;
}
