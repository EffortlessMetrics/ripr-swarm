/**
 * The palette spelling of a diagnostic-scoped command. Run from the Command
 * Palette (or a keybinding) these commands get no target, so they take the one
 * the server's Quick Fix on the cursor line carries, and say what is there
 * when it carries none.
 */
import * as vscode from 'vscode';
import { repairUnavailableMessage } from './repairUnavailableMessage';

const WITHHELD_HINT_CODE = 'ripr-diagnostic-preview-withheld';
const SERVICE_MARKER_PREFIX = 'ripr-diagnostic-';

export interface CursorActionRuntime {
  showInformationMessage(message: string): Thenable<string | undefined>;
  showQuickPick<T extends vscode.QuickPickItem>(
    items: T[],
    options?: vscode.QuickPickOptions
  ): Thenable<T | undefined>;
}

export interface CursorActionRequest {
  /** The client command the Quick Fix or CodeLens must run. */
  command: string;
  /** What the command gives, for "ripr offers no ... for this line". */
  noun: string;
  /** Said when there is no ripr diagnostic at the cursor at all. */
  fallback: string;
  /** Also accept a CodeLens on the cursor line that runs `command`. */
  lens?: boolean;
  /** Narrows the offered commands, e.g. to the seam context action. */
  accept?: (command: vscode.Command) => boolean;
  /** Why the server withholds this action here, when it says so. */
  blockedReason?: (range: vscode.Range) => Promise<string | undefined>;
}

function codeText(diagnostic: vscode.Diagnostic): string {
  const code = diagnostic.code;
  if (typeof code === 'string' || typeof code === 'number') {
    return String(code);
  }
  return code && typeof code === 'object' && 'value' in code ? String(code.value) : '';
}

/** A finding or test gap, not a service marker such as paused or pending. */
export function isRiprFinding(diagnostic: vscode.Diagnostic): boolean {
  const code = codeText(diagnostic);
  return code !== '' && !code.startsWith(SERVICE_MARKER_PREFIX);
}

/** The ripr diagnostics covering the cursor line. */
export function riprDiagnosticsAtCursor(editor: vscode.TextEditor): vscode.Diagnostic[] {
  const line = editor.selection.active.line;
  return vscode.languages
    .getDiagnostics(editor.document.uri)
    .filter((diagnostic) =>
      diagnostic.source === 'ripr'
      && diagnostic.range.start.line <= line
      && diagnostic.range.end.line >= line
    );
}

function commandOf(action: vscode.CodeAction | vscode.Command | undefined): vscode.Command | undefined {
  if (!action) {
    return undefined;
  }
  if (typeof action.command === 'string') {
    return action as vscode.Command;
  }
  return action.command;
}

/**
 * The commands the Quick Fix (and, when asked, the CodeLens) on the cursor
 * line offers for `request`, one per distinct payload.
 */
async function offeredCommands(
  editor: vscode.TextEditor,
  request: CursorActionRequest
): Promise<Array<{ title: string; command: vscode.Command }>> {
  const range = editor.document.lineAt(editor.selection.active.line).range;
  const uri = editor.document.uri;
  const offers = new Map<string, { title: string; command: vscode.Command }>();
  const offer = (title: string | undefined, command: vscode.Command | undefined): void => {
    if (command?.command !== request.command || (request.accept && !request.accept(command))) {
      return;
    }
    const key = JSON.stringify(command.arguments ?? []);
    if (!offers.has(key)) {
      offers.set(key, { title: title || command.title, command });
    }
  };
  const actions = await vscode.commands.executeCommand<Array<vscode.CodeAction | vscode.Command>>(
    'vscode.executeCodeActionProvider',
    uri,
    range
  );
  for (const action of actions ?? []) {
    offer(action.title, commandOf(action));
  }
  if (offers.size === 0 && request.lens) {
    const lenses = await vscode.commands.executeCommand<vscode.CodeLens[]>(
      'vscode.executeCodeLensProvider',
      uri,
      100
    );
    for (const lens of lenses ?? []) {
      if (lens.range.start.line === editor.selection.active.line) {
        offer(lens.command?.title, lens.command);
      }
    }
  }
  return [...offers.values()];
}

function absentMessage(
  editor: vscode.TextEditor,
  here: readonly vscode.Diagnostic[],
  request: CursorActionRequest
): string {
  if (here.some(isRiprFinding)) {
    const profile = vscode.workspace
      .getConfiguration('ripr', editor.document.uri)
      .get<string>('diagnosticProfile');
    return `ripr offers no ${request.noun} for the finding on this line. `
      + 'Its Quick Fix (Ctrl+. or Cmd+.) lists what ripr does offer there.'
      + (profile === 'full'
        ? ''
        : ' The full profile can report more: set ripr.diagnosticProfile to "full", then run ripr: Refresh Full Analysis.');
  }
  if (here.map(codeText).includes(WITHHELD_HINT_CODE)) {
    return `The default actionable profile hides the ripr findings on this line, so there is no ${request.noun} to use here. `
      + 'Hover the hint to see what was hidden, or set ripr.diagnosticProfile to "full" to show the findings.';
  }
  // Names the save step when the file's findings are paused.
  return repairUnavailableMessage(
    vscode.languages.getDiagnostics(editor.document.uri),
    editor.selection.active.line,
    'copy',
    `ripr has no finding on this line, so there is no ${request.noun} here.`,
    editor.document.isDirty
  );
}

/**
 * The command to run for a palette invocation at the cursor, or `undefined`
 * after saying why there is none (or after the user dismisses the choice).
 */
export async function commandAtCursor(
  editor: vscode.TextEditor | undefined,
  runtime: CursorActionRuntime,
  request: CursorActionRequest
): Promise<vscode.Command | undefined> {
  if (!editor) {
    runtime.showInformationMessage(request.fallback);
    return undefined;
  }
  const here = riprDiagnosticsAtCursor(editor);
  if (here.length === 0) {
    // A paused (unsaved) file keeps one marker elsewhere in the file.
    runtime.showInformationMessage(repairUnavailableMessage(
      vscode.languages.getDiagnostics(editor.document.uri),
      editor.selection.active.line,
      'copy',
      request.fallback,
      editor.document.isDirty
    ));
    return undefined;
  }
  const offers = await offeredCommands(editor, request);
  if (offers.length === 1) {
    return offers[0].command;
  }
  if (offers.length > 1) {
    const picked = await runtime.showQuickPick(
      offers.map((entry) => ({
        label: entry.title,
        description: describe(entry.command),
        command: entry.command,
      })),
      { placeHolder: `This line has several of these: pick the ${request.noun} to use` }
    );
    return picked?.command;
  }
  const blocked = await request.blockedReason?.(editor.document.lineAt(editor.selection.active.line).range);
  runtime.showInformationMessage(blocked ?? absentMessage(editor, here, request));
  return undefined;
}

/** What tells two offers with one title apart. */
function describe(command: vscode.Command): string | undefined {
  const first = command.arguments?.[0] as
    { test_name?: unknown; owner?: unknown; seam_id?: unknown; shell?: unknown } | undefined;
  for (const value of [first?.test_name, first?.shell, first?.owner, first?.seam_id]) {
    if (typeof value === 'string' && value !== '') {
      return value;
    }
  }
  return undefined;
}
