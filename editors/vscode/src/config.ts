import * as vscode from 'vscode';

export type TraceSetting = 'off' | 'messages' | 'verbose';
export type DiagnosticProfile = 'actionable' | 'full';
export type CheckMode = 'instant' | 'draft' | 'fast' | 'deep' | 'ready';

export interface RiprConfig {
  enabled: boolean;
  serverPath: string;
  serverArgs: string[];
  autoDownload: boolean;
  serverVersion: string;
  downloadBaseUrl: string;
  baseRef: string;
  // Undefined unless the user set the VS Code setting, so `ripr.toml`
  // `[analysis]` and `[lsp]` values still apply. Forwarding the manifest
  // default made the server treat it as an explicit override (#4717, #15897).
  checkMode: CheckMode | undefined;
  includeUnchangedTests: boolean | undefined;
  seamDiagnostics: boolean | undefined;
  diagnosticProfile: DiagnosticProfile | undefined;
  traceServer: TraceSetting;
}

export function getConfig(resource?: vscode.Uri): RiprConfig {
  // Resource-scoped settings must be read against the same workspace root
  // that the language server receives through workspace/configuration. A
  // resource-less lookup can fall back to the user layer when a restart is
  // initiated without an active editor, which makes profile transitions
  // disagree between the extension and server.
  const config = vscode.workspace.getConfiguration('ripr', resource);
  return {
    enabled: config.get<boolean>('enabled', true),
    serverPath: config.get<string>('server.path', ''),
    serverArgs: config.get<string[]>('server.args', ['lsp', '--stdio']),
    autoDownload: config.get<boolean>('server.autoDownload', true),
    // settings.json accepts an unquoted 0.11 and VS Code hands it over as a number.
    serverVersion: String(config.get<unknown>('server.version', '') ?? ''),
    downloadBaseUrl: config.get<string>('server.downloadBaseUrl', ''),
    baseRef: config.get<string>('baseRef', ''),
    checkMode: explicitSetting<CheckMode>(config, 'check.mode'),
    includeUnchangedTests: explicitSetting<boolean>(config, 'includeUnchangedTests'),
    seamDiagnostics: explicitSetting<boolean>(config, 'seamDiagnostics'),
    diagnosticProfile: explicitSetting<DiagnosticProfile>(config, 'diagnosticProfile'),
    traceServer: config.get<TraceSetting>('trace.server', 'off')
  };
}

/**
 * The manifest default of the settings that `ripr.toml` can decide. It is
 * distinct from every concrete value, so the Settings editor can save any
 * concrete choice, including the one `ripr` uses when nothing is configured.
 * A concrete default made the Settings editor drop that choice as a reset,
 * leaving an opposing `ripr.toml` value in force (#15930).
 */
export const INHERIT_SETTING_VALUE = 'inherit';

/**
 * Returns a setting only when some settings layer sets it to a concrete value.
 * `WorkspaceConfiguration.get` falls back to the package.json default, which
 * the server cannot tell apart from a user choice. The most specific layer
 * that sets the key wins; when that layer says `inherit`, `ripr.toml` decides,
 * even if a broader layer sets a concrete value.
 */
export function explicitSetting<T>(
  config: vscode.WorkspaceConfiguration,
  section: string
): T | undefined {
  const inspected = config.inspect<T | typeof INHERIT_SETTING_VALUE>(section);
  if (!inspected) {
    return undefined;
  }
  const value =
    inspected.workspaceFolderLanguageValue ??
    inspected.workspaceLanguageValue ??
    inspected.globalLanguageValue ??
    inspected.workspaceFolderValue ??
    inspected.workspaceValue ??
    inspected.globalValue;
  return value === INHERIT_SETTING_VALUE ? undefined : (value as T | undefined);
}
