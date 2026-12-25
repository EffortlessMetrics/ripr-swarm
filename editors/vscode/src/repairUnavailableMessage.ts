/**
 * What Start Current Repair and Copy Repair Packet at Cursor say when the
 * selection has no repair gap (#19689 finding 2). On real edits the line
 * usually carries a ripr finding with no repair start (a static limit, an
 * unknown, a preview finding) or the actionable profile's withheld hint, and
 * a bare "no repair gap here" read as if ripr had nothing on that line. The
 * repair route itself stays fail-closed: this only names what is there and
 * where to look next.
 */

/** The structural slice of a `vscode.Diagnostic` this message reads. */
export interface DiagnosticLike {
  source?: string;
  code?: string | number | { value: string | number };
  range: { start: { line: number }; end: { line: number } };
}

export type RepairUnavailableAction = 'start' | 'copy';

/**
 * Copy Repair Packet at Cursor on a line whose Quick Fix has a repair start
 * but no packet (#20417): "ripr cannot turn this into a repair" was untrue.
 */
export const REPAIR_START_INSTEAD_OF_PACKET =
  'This line has no repair packet to copy, but ripr can start a repair here: '
  + 'open its Quick Fix (Ctrl+. or Cmd+.) and pick "Start repair: copy repair command".';

const WITHHELD_HINT_CODE = 'ripr-diagnostic-preview-withheld';
const PAUSED_CODE = 'ripr-diagnostic-quarantine-withdrawn';
/**
 * Service markers (paused, pending, budget-omitted, withheld and so on) share
 * this prefix; findings use their class or `ripr-seam-*` codes. A marker on
 * the line is not a finding to hover.
 */
const SERVICE_MARKER_PREFIX = 'ripr-diagnostic-';

function codeText(diagnostic: DiagnosticLike): string {
  const code = diagnostic.code;
  if (typeof code === 'string' || typeof code === 'number') {
    return String(code);
  }
  if (code && typeof code === 'object' && 'value' in code) {
    return String(code.value);
  }
  return '';
}

function onLine(diagnostic: DiagnosticLike, line: number): boolean {
  return diagnostic.range.start.line <= line && line <= diagnostic.range.end.line;
}

/**
 * The message for a selection on `line` that has no repair gap. `fallback`
 * is the command's existing message, kept when nothing on the line explains
 * the absence. `documentDirty` is the editor document's unsaved state.
 */
export function repairUnavailableMessage(
  diagnostics: readonly DiagnosticLike[],
  line: number,
  action: RepairUnavailableAction,
  fallback: string,
  documentDirty: boolean
): string {
  const ripr = diagnostics.filter((diagnostic) => diagnostic.source === 'ripr');
  const none = action === 'start' ? 'there is no repair to start' : 'there is no repair packet to copy';
  // The server's paused marker can outlive the edit by a moment; only an
  // actually unsaved document gets the save step.
  if (documentDirty && ripr.some((diagnostic) => codeText(diagnostic) === PAUSED_CODE)) {
    return `ripr findings for this file are paused because the file has unsaved changes, so ${none} yet. Save the file and try again.`;
  }
  const here = ripr.filter((diagnostic) => onLine(diagnostic, line));
  if (here.some((diagnostic) => {
    const code = codeText(diagnostic);
    return code !== '' && !code.startsWith(SERVICE_MARKER_PREFIX) && !code.startsWith('ripr-gap-');
  })) {
    return `The ripr finding on this line is not a test gap ripr can turn into a repair, so ${none}. `
      + 'Hover the finding to see what ripr found and what to check next, or open its Quick Fix (Ctrl+. or Cmd+.) for the actions ripr offers there.';
  }
  if (here.some((diagnostic) => codeText(diagnostic) === WITHHELD_HINT_CODE)) {
    return `The default actionable profile hides the ripr findings on this line, and none of them is a test gap ripr can turn into a repair, so ${none}. `
      + 'Hover the hint to see what was hidden, or set ripr.diagnosticProfile to "full" to show the findings.';
  }
  return fallback;
}
