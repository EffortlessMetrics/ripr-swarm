//
// Status-bar controller suite (#2951).
//

import * as assert from 'assert';
import * as vscode from 'vscode';
import { presentAttemptStatus, parseAgentAttemptStatus } from '../../src/attemptStatus';
import {
  ATTEMPT_STATUS_BAR_COMMAND,
  MAIN_STATUS_BAR_COMMAND,
  RiprStatusBarController,
  applyAttemptStatusBarItem,
  applyAttemptStatusUnavailableItem,
  applyMainStatusBarItem,
  attemptStatusBarColors,
} from '../../src/statusBar';
import { statusText, type RiprStatusKind } from '../../src/statusRender';
import { promises as fs } from 'fs';
import * as path from 'path';

interface StatusBarHarness {
  text: string;
  tooltip: string;
  command: string | undefined;
  backgroundColor: vscode.ThemeColor | undefined;
  color: vscode.ThemeColor | undefined;
  shown: number;
  hidden: number;
}

function statusBarItem(harness: StatusBarHarness): vscode.StatusBarItem {
  return {
    get text() {
      return harness.text;
    },
    set text(value: string) {
      harness.text = value;
    },
    get tooltip() {
      return harness.tooltip;
    },
    set tooltip(value: string | vscode.MarkdownString) {
      harness.tooltip = typeof value === 'string' ? value : value.value;
    },
    get command() {
      return harness.command;
    },
    set command(value: string | undefined) {
      harness.command = value;
    },
    get backgroundColor() {
      return harness.backgroundColor;
    },
    set backgroundColor(value: vscode.ThemeColor | undefined) {
      harness.backgroundColor = value;
    },
    get color() {
      return harness.color;
    },
    set color(value: vscode.ThemeColor | string | undefined) {
      harness.color = value as vscode.ThemeColor | undefined;
    },
    show: () => {
      harness.shown += 1;
    },
    hide: () => {
      harness.hidden += 1;
    },
  } as unknown as vscode.StatusBarItem;
}

function freshHarness(): StatusBarHarness {
  return {
    text: '',
    tooltip: '',
    command: undefined,
    backgroundColor: undefined,
    color: undefined,
    shown: 0,
    hidden: 0,
  };
}

const REFRESH_KINDS: RiprStatusKind[] = [
  'resolvingServer',
  'starting',
  'analysisRunning',
];

suite('Status bar controller (#2951)', () => {
  test('refresh-indicator kinds keep spin or queue labels on the main item', () => {
    for (const kind of REFRESH_KINDS) {
      assert.ok(statusText(kind).includes('sync~spin'), kind);
    }
    assert.strictEqual(statusText('analysisQueued'), '$(clock) ripr: queued');

    const harness = freshHarness();
    const item = statusBarItem(harness);
    applyMainStatusBarItem(item, { kind: 'analysisRunning', tooltip: 'analyzing' });
    assert.strictEqual(harness.text, '$(sync~spin) ripr: analyzing');
    assert.strictEqual(harness.tooltip, 'analyzing');
    assert.strictEqual(harness.command, MAIN_STATUS_BAR_COMMAND);
    assert.strictEqual(harness.shown, 1);
  });

  test('ready, error, and stopped kinds set text, colours, and visibility', () => {
    const harness = freshHarness();
    const item = statusBarItem(harness);
    applyMainStatusBarItem(item, {
      kind: 'ready',
      tooltip: 'ready tooltip',
    });
    assert.strictEqual(harness.text, '$(pass) ripr: ready');
    assert.strictEqual(harness.backgroundColor, undefined);
    assert.strictEqual(harness.shown, 1);

    applyMainStatusBarItem(item, {
      kind: 'analysisFailed',
      tooltip: 'failed',
    });
    assert.ok(harness.backgroundColor);
    assert.ok(harness.text.includes('failed'));

    applyMainStatusBarItem(item, {
      kind: 'stopped',
      tooltip: 'stopped',
    });
    assert.strictEqual(harness.text, 'ripr: stopped');

    applyMainStatusBarItem(item, {
      kind: 'disabled',
      tooltip: 'disabled',
    });
    assert.strictEqual(harness.hidden, 1);
  });

  test('attempt presentation and unavailable states use the attempt command', async () => {
    const fixtureDir = path.resolve(__dirname, '../../../test-fixtures/attempt-status');
    const raw = await fs.readFile(path.join(fixtureDir, 'status-failed.json'), 'utf8');
    const parsed = parseAgentAttemptStatus(JSON.parse(raw) as unknown);
    assert.ok(parsed);
    const presentation = presentAttemptStatus(parsed);
    const harness = freshHarness();
    const attempt = statusBarItem(harness);
    applyAttemptStatusBarItem(attempt, presentation);
    assert.strictEqual(harness.command, ATTEMPT_STATUS_BAR_COMMAND);
    assert.strictEqual(harness.text, presentation.statusBarText);
    assert.ok(harness.tooltip.includes('failed'));
    assert.ok(attemptStatusBarColors('error'));

    applyAttemptStatusUnavailableItem(attempt, 'sentinel refusal');
    assert.strictEqual(harness.text, '$(warning) ripr: attempt status unavailable');
    assert.strictEqual(harness.tooltip, 'sentinel refusal');
    assert.ok(attemptStatusBarColors('warning'));
  });

  test('controller without a main item skips main render', () => {
    const controller = new RiprStatusBarController(undefined, statusBarItem(freshHarness()));
    assert.strictEqual(controller.hasMainItem(), false);
    assert.doesNotThrow(() =>
      controller.renderMain({ kind: 'ready', tooltip: 'must not require status context' })
    );
  });

  test('controller clearAttempt and dispose hide items without throwing', () => {
    const mainHarness = freshHarness();
    const attemptHarness = freshHarness();
    const controller = new RiprStatusBarController(
      statusBarItem(mainHarness),
      statusBarItem(attemptHarness)
    );
    controller.renderMain({ kind: 'ready', tooltip: 'x' });
    controller.renderAttempt({
      statusBarText: '$(edit) ripr: attempt test',
      summaryLines: ['line'],
      label: 'test',
      tone: 'info',
    });
    controller.clearAttempt();
    assert.strictEqual(attemptHarness.hidden, 1);
    controller.dispose();
    assert.strictEqual(mainHarness.hidden, 1);
    assert.strictEqual(attemptHarness.hidden, 2);
  });
});