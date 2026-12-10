import * as vscode from 'vscode';

/**
 * Governed code of the passive server hint on a file whose findings the
 * actionable diagnostic profile withheld (RIPR-SPEC-0069, #11296, #11798).
 */
export const WITHHELD_FINDINGS_DIAGNOSTIC_CODE = 'ripr-diagnostic-preview-withheld';

export const SHOW_WITHHELD_FINDINGS_ACTION_TITLE =
  'Show the findings ripr hid here: open the ripr.diagnosticProfile setting (choose "full")';

function diagnosticCode(diagnostic: vscode.Diagnostic): string | undefined {
  const code = diagnostic.code;
  if (typeof code === 'string') {
    return code;
  }
  if (code !== undefined && typeof code === 'object' && typeof code.value === 'string') {
    return code.value;
  }
  return undefined;
}

/**
 * One quick fix per request when the range carries the withheld-findings hint
 * (#17414). The server hint names the editor-neutral `diagnosticProfile: full`
 * route; in VS Code that is the `ripr.diagnosticProfile` setting, which this
 * action opens directly. It writes nothing itself: the user picks the value,
 * and the existing configuration path applies it (a live pull, or a restart
 * when the session started without the setting).
 */
export function withheldFindingsCodeActions(
  diagnostics: readonly vscode.Diagnostic[]
): vscode.CodeAction[] {
  const hint = diagnostics.find(
    (diagnostic) =>
      diagnostic.source === 'ripr' && diagnosticCode(diagnostic) === WITHHELD_FINDINGS_DIAGNOSTIC_CODE
  );
  if (!hint) {
    return [];
  }
  const action = new vscode.CodeAction(SHOW_WITHHELD_FINDINGS_ACTION_TITLE, vscode.CodeActionKind.QuickFix);
  action.diagnostics = [hint];
  action.command = {
    title: SHOW_WITHHELD_FINDINGS_ACTION_TITLE,
    command: 'workbench.action.openSettings',
    arguments: ['ripr.diagnosticProfile']
  };
  return [action];
}

export class WithheldFindingsCodeActionProvider implements vscode.CodeActionProvider {
  static readonly providedCodeActionKinds = [vscode.CodeActionKind.QuickFix];

  provideCodeActions(
    _document: vscode.TextDocument,
    _range: vscode.Range | vscode.Selection,
    context: vscode.CodeActionContext
  ): vscode.CodeAction[] {
    return withheldFindingsCodeActions(context.diagnostics);
  }
}
