import * as assert from 'assert';
import * as vscode from 'vscode';
import { RiprClientController, RiprClientRuntime, statusForRunStatus } from '../../src/client';
import { RiprConfig } from '../../src/config';
import {
  canProjectFirstUsefulAction,
  shouldShowMainStatusBar,
  statusBarColors,
  statusText,
  workspaceStatusDeliveryBudgetLines,
  type FirstUsefulActionStatus,
  type RiprStatusKind
} from '../../src/statusRender';
import { compatibleLspEvidence } from './testCompatibility';

suite('Status bar render kinds (#8587)', () => {
  test('resolution failure keeps the server-missing label', () => {
    const text = statusText('serverUnavailable');
    assert.strictEqual(text, '$(warning) ripr: server missing');
    assert.ok(
      !text.includes('server failed'),
      'resolution failure must not reuse the start-failure label'
    );
  });

  test('a resolved server that failed to start is not labeled missing', () => {
    const startFailureKind: RiprStatusKind = 'serverFailed';
    const text = statusText(startFailureKind);
    assert.strictEqual(text, '$(warning) ripr: server failed');
    assert.ok(
      !text.includes('server missing'),
      'start failure must not point the user at a missing-binary fix'
    );
    const missing = statusText('serverUnavailable');
    assert.notStrictEqual(
      text,
      missing,
      'start-failure and resolution-failure labels must stay distinct'
    );
    assert.ok(
      statusBarColors(startFailureKind),
      'start failure must keep an error status-bar color rather than idle default'
    );
    assert.ok(
      statusBarColors('serverUnavailable'),
      'resolution failure remains an error color'
    );
    assert.strictEqual(
      statusBarColors('ready'),
      undefined,
      'ready stays the idle default so error coloring is not universal'
    );
  });
});

suite('Passive stale status presentation (#5319)', () => {
  test('stale uses a neutral icon and label without warning styling', () => {
    const text = statusText('stale');
    assert.strictEqual(text, '$(circle-outline) ripr: unsaved changes');
    assert.ok(!text.includes('$(warning)'), text);
    assert.strictEqual(statusBarColors('stale'), undefined);
  });

  test('after-save deferred spot inventory is disclosed without warning styling (#17414)', () => {
    const text = statusText('analysisDeferred');
    assert.strictEqual(text, '$(history) ripr: changes checked');
    assert.ok(!text.includes('$(warning)'), text);
    assert.ok(!text.includes('$(check)'), 'deferred must not read as the healthy completed state');
    assert.strictEqual(statusBarColors('analysisDeferred'), undefined);
    assert.strictEqual(canProjectFirstUsefulAction('analysisDeferred'), false);
  });

  test('an empty diff does not claim that changes were checked', () => {
    for (const outcomeKind of ['no_scope', 'no_changed_lines', 'no_behavioral_candidates']) {
      for (const runStatus of ['seams_deferred', 'full']) {
        const status = statusForRunStatus(runStatus, { outcomeKind });
        assert.strictEqual(status.kind, 'analysisNothingToCheck', `${runStatus} ${outcomeKind}`);
        assert.ok((status.detail ?? '').includes('not an all-clear'), status.detail);
      }
    }
    // The payload is only shallowly validated.
    for (const components of [{}, [null]]) {
      const status = statusForRunStatus('full', { outcomeKind: 'no_scope', components: components as never });
      assert.strictEqual(status.kind, 'analysisNothingToCheck', JSON.stringify(components));
    }
    assert.strictEqual(statusText('analysisNothingToCheck'), '$(dash) ripr: nothing to check');
    assert.strictEqual(statusBarColors('analysisNothingToCheck'), undefined);
    assert.strictEqual(canProjectFirstUsefulAction('analysisNothingToCheck'), false);
    // A real answer, a degraded run, unsaved edits and an unread language keep
    // their own states.
    assert.strictEqual(
      statusForRunStatus('seams_deferred', { outcomeKind: 'complete_no_findings' }).kind,
      'analysisDeferred'
    );
    assert.strictEqual(statusForRunStatus('limited', { outcomeKind: 'no_scope' }).kind, 'analysisLimited');
    assert.strictEqual(
      statusForRunStatus('full', { outcomeKind: 'no_scope', dirtyRoutedDocuments: ['src/lib.rs'] }).kind,
      'stale'
    );
    assert.strictEqual(
      statusForRunStatus('full', { outcomeKind: 'no_scope', unavailableLanguages: [{ language: 'python' }] }).kind,
      'languageNotEnabled'
    );
    // A finished spot inventory can list gaps in a clean checkout, so "nothing
    // to check" would contradict the Problems panel. A deferred one did not run.
    const inventory = (state: string) => [{ component: 'seam_inventory', state }];
    assert.notStrictEqual(
      statusForRunStatus('full', { outcomeKind: 'no_scope', components: inventory('complete') }).kind,
      'analysisNothingToCheck'
    );
    assert.strictEqual(
      statusForRunStatus('full', { outcomeKind: 'no_scope', components: inventory('unavailable') }).kind,
      'analysisNothingToCheck'
    );
  });

  test('a finding-level static limit is disclosed without warning styling (#19689)', () => {
    const text = statusText('analysisStaticLimit');
    assert.strictEqual(text, '$(info) ripr: static limit');
    assert.ok(!text.includes('$(warning)'), text);
    assert.ok(!text.includes('$(check)'), 'a static limit must not read as the healthy completed state');
    assert.notStrictEqual(text, statusText('analysisLimited'));
    assert.strictEqual(statusBarColors('analysisStaticLimit'), undefined);
    assert.ok(statusBarColors('analysisLimited'), 'a degraded limited run keeps its warning colours');
    assert.strictEqual(canProjectFirstUsefulAction('analysisStaticLimit'), false);
  });

  test('filtered findings keep a persistent distinct status', () => {
    assert.strictEqual(statusText('analysisFiltered'), '$(filter) ripr: findings hidden');
    assert.strictEqual(statusBarColors('analysisFiltered'), undefined, 'hidden findings can be the steady state');
    const filtered = statusForRunStatus('full', { withheldCount: 3 });
    assert.strictEqual(filtered.kind, 'analysisFiltered');
    assert.ok(filtered.summary.includes('3 finding(s) are hidden'));
    assert.ok((filtered.nextStep ?? '').includes('diagnosticProfile'));
    // Zero withheld on a complete run stays the ordinary ready status, and
    // an incomplete run never claims the filtered state.
    assert.strictEqual(statusForRunStatus('full', { withheldCount: 0 }).kind, 'analysisReady');
    assert.notStrictEqual(statusForRunStatus('limited', { withheldCount: 3 }).kind, 'analysisFiltered');
  });

  test('a trusted status names the finding to look at first (#21212)', () => {
    const startHere = { file: 'src/prefix.rs', line: 203, class: 'weakly_exposed' };
    const place = 'Look at src/prefix.rs:203 first. ';
    for (const [runStatus, input, kind] of [
      ['full', { withheldCount: 3 }, 'analysisFiltered'],
      ['full', {}, 'analysisReady'],
      ['seams_deferred', { withheldCount: 3 }, 'analysisDeferred']
    ] as const) {
      const plain = statusForRunStatus(runStatus, input);
      const led = statusForRunStatus(runStatus, { ...input, startHere });
      assert.strictEqual(led.kind, kind);
      assert.strictEqual(led.nextStep, `${place}${plain.nextStep}`);
      assert.strictEqual(led.summary, plain.summary);
    }
    // A degraded or stale run keeps its recovery as the only step, and a
    // malformed place is ignored.
    for (const [runStatus, input] of [
      ['stale', {}],
      ['limited_incomplete_input', {}],
      ['full', { dirtyRoutedDocuments: ['src/prefix.rs'] }]
    ] as const) {
      assert.deepStrictEqual(
        statusForRunStatus(runStatus, { ...input, startHere }),
        statusForRunStatus(runStatus, input)
      );
    }
    // A run that covered part of a large change names the first finding of
    // that part, and keeps the step that covers more.
    const retryRecovery = 'raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 1028';
    assert.strictEqual(
      statusForRunStatus('limited_partial_scope', { retryRecovery, startHere }).nextStep,
      `Look at src/prefix.rs:203 first, of the part ripr analyzed. ${retryRecovery}`
    );
    assert.strictEqual(
      statusForRunStatus('limited_partial_scope', { retryRecovery, dirtyRoutedDocuments: ['src/prefix.rs'], startHere }).kind,
      'stale'
    );
    assert.deepStrictEqual(
      statusForRunStatus('full', { startHere: { file: ' ', line: 3 } }),
      statusForRunStatus('full', {})
    );
  });

  test('degraded and failure kinds keep warning or error styling', () => {
    assert.ok(statusBarColors('analysisLimited'));
    assert.ok(statusText('analysisLimited').includes('$(warning)'));

    assert.ok(statusBarColors('gapArtifactWarning'));
    assert.ok(statusText('gapArtifactWarning').includes('$(warning)'));

    assert.ok(statusBarColors('analysisFailed'));
    assert.ok(statusText('analysisFailed').includes('$(error)'));
  });

  test('first useful action stale branch keeps warning presentation', () => {
    const text = statusText('analysisReady', {
      status: 'stale',
      actionKind: 'write_focused_test',
      title: 'Add test',
      reportPath: '/tmp/report.json',
      warningCount: 0
    });
    assert.strictEqual(text, '$(warning) ripr: first action needs attention');
  });

  test('no two status states share their words (#17835)', () => {
    // The icon and background repeat the state; they must not be the only
    // thing that tells two states apart.
    const words = (text: string): string => text.replace(/\$\([^)]*\)\s*/g, '');
    const firstAction = (status: string): FirstUsefulActionStatus => ({
      status,
      actionKind: 'write_focused_test',
      title: 'Add test',
      reportPath: '/tmp/report.json',
      warningCount: 0
    });
    const seen = new Map<string, string>();
    const record = (label: string, text: string): void => {
      const spoken = words(text);
      assert.ok(spoken.startsWith('ripr: '), `${label} must carry words: ${text}`);
      const earlier = seen.get(spoken);
      assert.strictEqual(earlier, undefined, `${label} and ${earlier} both read "${spoken}"`);
      seen.set(spoken, label);
    };
    for (const kind of Object.keys(MAIN_STATUS_BAR_VISIBILITY) as RiprStatusKind[]) {
      if (kind === 'stopped') {
        assert.strictEqual(statusText(kind), 'ripr: stopped');
        continue;
      }
      record(kind, statusText(kind));
    }
    record('first action: stale', statusText('analysisReady', firstAction('stale')));
    record('first action: already_improved', statusText('analysisReady', firstAction('already_improved')));
    record('first action: actionable', statusText('analysisReady', firstAction('actionable')));
    assert.strictEqual(
      words(statusText('analysisReady', firstAction('missing_required_artifact'))),
      'ripr: first action needs attention'
    );
    assert.strictEqual(words(statusText('analysisReady', firstAction('waived'))), 'ripr: no repair needed');
    assert.strictEqual(words(statusText('analysisReady', firstAction('actionable'))), 'ripr: first action ready');
    assert.strictEqual(words(statusText('circuitOpen')), 'ripr: server stopped');
  });
});

const MAIN_STATUS_BAR_VISIBILITY: Record<RiprStatusKind, boolean> = {
  disabled: false,
  noWorkspace: true,
  noProject: true,
  workspaceUntrusted: true,
  workspaceAmbiguous: true,
  resolvingServer: true,
  serverUnavailable: true,
  serverFailed: true,
  circuitOpen: true,
  starting: true,
  analysisQueued: true,
  ready: true,
  analysisRunning: true,
  analysisReady: true,
  analysisNothingToCheck: true,
  analysisFiltered: true,
  analysisLimited: true,
  analysisDeferred: true,
  analysisStaticLimit: true,
  languageNotEnabled: true,
  gapActionable: true,
  gapNoAction: true,
  gapArtifactWarning: true,
  noActionableSeams: true,
  noEnabledLanguages: true,
  stale: true,
  analysisFailed: true,
  stopped: true
};

suite('Main status-bar visibility (#5319)', () => {
  test('every status kind has an explicit visibility', () => {
    for (const [kind, visible] of Object.entries(MAIN_STATUS_BAR_VISIBILITY) as Array<[RiprStatusKind, boolean]>) {
      assert.strictEqual(
        shouldShowMainStatusBar(kind),
        visible,
        `${kind} should ${visible ? 'show' : 'hide'} the main status-bar item`
      );
    }
    const hidden = Object.entries(MAIN_STATUS_BAR_VISIBILITY)
      .filter(([, visible]) => !visible)
      .map(([kind]) => kind)
      .sort();
    assert.deepStrictEqual(
      hidden,
      ['disabled'],
      'only disabled hides the main item; noWorkspace and serverUnavailable stay visible'
    );
  });

  test('a missing server keeps a persistent status item after the toast is gone (#13638)', () => {
    assert.strictEqual(
      shouldShowMainStatusBar('serverUnavailable'),
      true,
      'serverUnavailable must stay visible; the missing-server popup is transient'
    );
    assert.strictEqual(statusText('serverUnavailable'), '$(warning) ripr: server missing');
  });
});

const enabledConfig: RiprConfig = {
  enabled: true,
  serverPath: '/sentinel/trusted/ripr',
  serverArgs: ['lsp', '--stdio'],
  autoDownload: false,
  serverVersion: '',
  downloadBaseUrl: 'https://sentinel.invalid/ripr',
  checkMode: 'draft',
  baseRef: 'origin/main',
  includeUnchangedTests: true,
  seamDiagnostics: true,
  diagnosticProfile: 'actionable',
  traceServer: 'off'
};

suite('Show Status command (#5319)', () => {
  test('opens the output panel once and raises no notification', async () => {
    const infoMessages: string[] = [];
    const warningMessages: string[] = [];
    const errorMessages: string[] = [];
    let outputShown = 0;
    const outputLines: string[] = [];
    const runtime: RiprClientRuntime = {
      getConfig: () => enabledConfig,
      workspaceRootState: () => ({ kind: 'noWorkspace', roots: [] }),
      workspaceFolders: () => [],
      showQuickPick: async () => undefined,
      resolveServer: async () => ({
        command: '/sentinel/trusted/ripr',
        source: 'configured',
        detail: 'sentinel server',
        installationState: 'unmanaged',
        compatibilityResult: compatibleLspEvidence
      }),
      createLanguageClient: () => ({
        onNotification: () => ({ dispose: () => undefined }),
        sendRequest: async () => {
          throw new Error('Show Status must not contact the server in this test');
        },
        setTrace: () => undefined,
        start: async () => undefined,
        stop: async () => undefined
      }),
      createFileSystemWatcher: () => ({ dispose: () => undefined } as unknown as vscode.FileSystemWatcher),
      readFile: async () => undefined,
      runRipr: async () => '',
      writeClipboard: async () => undefined,
      isWorkspaceTrusted: () => true,
      showInformationMessage: async (message) => {
        infoMessages.push(message);
        return undefined;
      },
      showWarningMessage: async (message) => {
        warningMessages.push(message);
        return undefined;
      },
      showErrorMessage: async (message) => {
        errorMessages.push(message);
        return undefined;
      }
    };
    const output = {
      appendLine: (line: string) => {
        outputLines.push(line);
      },
      show: () => {
        outputShown += 1;
      }
    } as unknown as vscode.LogOutputChannel;
    const controller = new RiprClientController(
      {} as unknown as vscode.ExtensionContext,
      output,
      runtime
    );

    await controller.showStatus();

    assert.strictEqual(outputShown, 1, 'Show Status must reveal the output channel once');
    assert.deepStrictEqual(infoMessages, [], 'Show Status must not raise an information notification');
    assert.deepStrictEqual(warningMessages, [], 'Show Status must not raise a warning notification');
    assert.deepStrictEqual(errorMessages, [], 'Show Status must not raise an error notification');
    assert.ok(
      outputLines.some((line) => line.includes('ripr status:')),
      `output channel must receive the status summary: ${outputLines.join('\n')}`
    );
  });

  test('prints delivery-budget overflow lines from collectWorkspaceStatus', async () => {
    const outputLines: string[] = [];
    const runtime: RiprClientRuntime = {
      getConfig: () => enabledConfig,
      workspaceRootState: () => ({ kind: 'singleRoot', root: '/workspace', roots: ['/workspace'] }),
      workspaceFolders: () => [{ uri: vscode.Uri.file('/workspace'), name: 'workspace', index: 0 }],
      showQuickPick: async () => undefined,
      resolveServer: async () => ({
        command: '/sentinel/trusted/ripr',
        source: 'configured',
        detail: 'sentinel server',
        installationState: 'unmanaged',
        compatibilityResult: compatibleLspEvidence
      }),
      createLanguageClient: () => ({
        onNotification: () => ({ dispose: () => undefined }),
        sendRequest: async (method: string) => {
          if (method === 'workspace/executeCommand') {
            return {
              run_status: 'ready',
              diagnostic_budget: {
                overflowed: true,
                selected_count: 50,
                omitted_count: 1,
                eligible_items: 51,
                omitted: [{ reason: 'document_item_limit' }],
                continuation_or_inspect_route: 'ripr/listActionableItems',
              },
              top_limitation: {
                limitation_category: 'canonical_static_limitation',
                repair_route: 'inspect_full_evidence',
              },
            };
          }
          throw new Error(`unexpected request ${method}`);
        },
        setTrace: () => undefined,
        start: async () => undefined,
        stop: async () => undefined
      }),
      createFileSystemWatcher: () => ({ dispose: () => undefined } as unknown as vscode.FileSystemWatcher),
      readFile: async () => undefined,
      runRipr: async () => '',
      writeClipboard: async () => undefined,
      isWorkspaceTrusted: () => true,
      showInformationMessage: async () => undefined,
      showWarningMessage: async () => undefined,
      showErrorMessage: async () => undefined
    };
    const output = {
      appendLine: (line: string) => {
        outputLines.push(line);
      },
      show: () => undefined
    } as unknown as vscode.LogOutputChannel;
    const controller = new RiprClientController(
      {} as unknown as vscode.ExtensionContext,
      output,
      runtime
    );
    await controller.start();
    await controller.showStatus();
    assert.ok(
      outputLines.some((line) => line.includes('50 selected, 1 omitted')),
      outputLines.join('\n')
    );
    // #17414: the limit line names its next step inline, because Show Main
    // Analysis Limit is hidden from the Command Palette (#17161).
    assert.ok(
      outputLines.some((line) => line.startsWith('ripr top limitation: Some findings hit a static analysis limit')),
      outputLines.join('\n')
    );
    assert.ok(
      outputLines.some((line) => line.includes('What to do: Hover the affected finding')),
      outputLines.join('\n')
    );
    assert.ok(
      !outputLines.some((line) => line.includes('Show Main Analysis Limit for what to do')),
      outputLines.join('\n')
    );
    await controller.stop();
  });
});

suite('Workspace status delivery budget disclosure (#2596)', () => {
  test('overflowed budget status names omitted counts and a command the user can run (#21107)', () => {
    const lines = workspaceStatusDeliveryBudgetLines({
      diagnostic_budget: {
        overflowed: true,
        selected_count: 50,
        omitted_count: 1,
        eligible_items: 51,
        continuation_or_inspect_route: 'ripr/listActionableItems'
      }
    });
    assert.strictEqual(lines.length, 2);
    assert.ok(lines[0].includes('50 selected, 1 omitted'));
    assert.ok(lines[0].includes('bounded subset'));
    assert.ok(lines[1].includes('ripr check --format human-full'), lines[1]);
    assert.ok(!lines[1].includes('ripr/listActionableItems'), lines[1]);
  });

  test('profile-only omitted entries do not inflate delivery omission counts', () => {
    const lines = workspaceStatusDeliveryBudgetLines({
      diagnostic_budget: {
        overflowed: true,
        selected_count: 50,
        omitted_count: 3,
        eligible_items: 51,
        omitted: [
          { reason: 'profile_filtered' },
          { reason: 'profile_filtered' },
          { reason: 'document_item_limit' },
        ],
        continuation_or_inspect_route: 'ripr/listActionableItems',
      },
    });
    assert.ok(lines[0].includes('50 selected, 1 omitted'));
  });

  test('byte-cap overflow with zero omissions still warns', () => {
    const lines = workspaceStatusDeliveryBudgetLines({
      diagnostic_budget: {
        overflowed: true,
        selected_count: 1,
        omitted_count: 0,
        overflow_reasons: ['serialized_byte_limit'],
        continuation_or_inspect_route: 'ripr/listActionableItems',
      },
    });
    assert.strictEqual(lines.length, 2);
    assert.ok(lines[0].includes('byte cap'));
  });

  test('profile-only or complete budgets stay silent', () => {
    assert.deepStrictEqual(
      workspaceStatusDeliveryBudgetLines({
        diagnostic_budget: {
          overflowed: false,
          omitted_count: 3,
          selected_count: 0
        }
      }),
      []
    );
    assert.deepStrictEqual(workspaceStatusDeliveryBudgetLines({}), []);
  });
});
