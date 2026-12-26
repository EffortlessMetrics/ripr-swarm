/**
 * Status-bar controller extracted from client.ts (#2951).
 *
 * Owns VS Code `StatusBarItem` presentation for the main ripr status and the
 * shared repair-attempt item. Pure text/colour helpers stay in `statusRender.ts`;
 * multi-line tooltip composition stays on the client host.
 */
import * as vscode from 'vscode';
import type { AttemptStatusPresentation } from './attemptStatus';
import {
  shouldShowMainStatusBar,
  statusBarColors,
  statusText,
  type FirstUsefulActionStatus,
  type RiprStatusKind,
  type StatusBarColors,
} from './statusRender';

export const MAIN_STATUS_BAR_COMMAND = 'ripr.showStatus';
export const NO_PROJECT_STATUS_BAR_COMMAND = 'ripr.restartServer';
export const ATTEMPT_STATUS_BAR_COMMAND = 'ripr.showAttemptStatus';

/**
 * Status-bar colour pair for one attempt-status tone, or `undefined` for the
 * theme default (pass/info). Mirrors the main status bar's convention:
 * `statusBarItem.*Background`, error for refused/failed, warning for degraded
 * or historical states.
 */
export function attemptStatusBarColors(
  tone: AttemptStatusPresentation['tone']
): StatusBarColors | undefined {
  switch (tone) {
    case 'error':
      return {
        background: new vscode.ThemeColor('statusBarItem.errorBackground'),
        foreground: new vscode.ThemeColor('statusBarItem.errorForeground'),
      };
    case 'warning':
      return {
        background: new vscode.ThemeColor('statusBarItem.warningBackground'),
        foreground: new vscode.ThemeColor('statusBarItem.warningForeground'),
      };
    default:
      return undefined;
  }
}

export interface MainStatusBarRenderInput {
  readonly kind: RiprStatusKind;
  readonly firstUsefulAction?: FirstUsefulActionStatus;
  readonly tooltip: string;
}

export function applyMainStatusBarItem(
  item: vscode.StatusBarItem,
  input: MainStatusBarRenderInput
): void {
  item.text = statusText(input.kind, input.firstUsefulAction);
  item.tooltip = input.tooltip;
  // With no project the server was never started, so the click starts it;
  // Show Status stays available from the Command Palette.
  item.command = input.kind === 'noProject' ? NO_PROJECT_STATUS_BAR_COMMAND : MAIN_STATUS_BAR_COMMAND;
  const colors = statusBarColors(input.kind);
  item.backgroundColor = colors?.background;
  item.color = colors?.foreground;
  if (shouldShowMainStatusBar(input.kind)) {
    item.show();
  } else {
    item.hide();
  }
}

export function applyAttemptStatusBarItem(
  item: vscode.StatusBarItem,
  presentation: AttemptStatusPresentation
): void {
  item.text = presentation.statusBarText;
  item.tooltip = presentation.summaryLines.join('\n');
  item.command = ATTEMPT_STATUS_BAR_COMMAND;
  const colors = attemptStatusBarColors(presentation.tone);
  item.backgroundColor = colors?.background;
  item.color = colors?.foreground;
  item.show();
}

export function applyAttemptStatusUnavailableItem(
  item: vscode.StatusBarItem,
  message: string
): void {
  item.text = '$(warning) ripr: attempt status unavailable';
  item.tooltip = message;
  item.command = ATTEMPT_STATUS_BAR_COMMAND;
  item.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
  item.color = new vscode.ThemeColor('statusBarItem.warningForeground');
  item.show();
}

export class RiprStatusBarController {
  constructor(
    private readonly main?: vscode.StatusBarItem,
    private readonly attempt?: vscode.StatusBarItem
  ) {}

  hasMainItem(): boolean {
    return this.main !== undefined;
  }

  renderMain(input: MainStatusBarRenderInput): void {
    if (!this.main) {
      return;
    }
    applyMainStatusBarItem(this.main, input);
  }

  renderAttempt(presentation: AttemptStatusPresentation): void {
    if (!this.attempt) {
      return;
    }
    applyAttemptStatusBarItem(this.attempt, presentation);
  }

  showAttemptUnavailable(message: string): void {
    if (!this.attempt) {
      return;
    }
    applyAttemptStatusUnavailableItem(this.attempt, message);
  }

  clearAttempt(): void {
    this.attempt?.hide();
  }

  /** Hides both items; extension activation still owns item disposal. */
  dispose(): void {
    this.main?.hide();
    this.attempt?.hide();
  }
}
