import * as assert from 'assert';
import {
  blockedRepairStart,
  blockedRepairStartReason,
  buildAgentRepairBeforeArgs,
  extractAgentRepairLoopTarget,
  findLiveRepairAttemptForSeam,
  fixSiteTestName,
  parseBeforePhaseRepairStart,
  REPAIR_START_NEEDS_SETTINGS_REASON,
  settingsFallbackStartMessage,
  seamIdFromAgentRepairTarget,
} from '../../src/repairStart';
import type { AttemptInventoryRow } from '../../src/attemptStatus';

suite('repairStart (#4645)', () => {
  test('buildAgentRepairBeforeArgs pins the shared before phase', () => {
    assert.deepStrictEqual(
      buildAgentRepairBeforeArgs('/workspace', '67fc764ba37d77bd'),
      ['agent', 'repair', '--root', '/workspace', '--seam-id', '67fc764ba37d77bd', '--phase', 'before', '--json']
    );
  });

  test('fixSiteTestName reads only the fix-site row (#21633)', () => {
    assert.strictEqual(
      fixSiteTestName('Fix site: related test `big_order_gets_discount` has a strong exact value oracle: assert_eq!(a, b);'),
      'big_order_gets_discount'
    );
    assert.strictEqual(fixSiteTestName('Fix site: related test `discount leaves small totals` has no oracle'), 'discount leaves small totals');
    assert.strictEqual(fixSiteTestName('Related test `other` asserts, but no assertion observes the change'), undefined);
    assert.strictEqual(fixSiteTestName('Fix site: related test `` has no oracle'), undefined);
    assert.strictEqual(fixSiteTestName('Fix site: related test `unterminated'), undefined);
    assert.strictEqual(fixSiteTestName(''), undefined);
  });

  test('settingsFallbackStartMessage says what was opened (#21633)', () => {
    assert.strictEqual(REPAIR_START_NEEDS_SETTINGS_REASON, 'seam_inventory_not_enabled');
    const tail = ' Check what the test asserts, then add the missing check the finding names. '
      + 'A guided repair start needs ripr.diagnosticProfile "full" and ripr.seamDiagnostics on.';
    assert.strictEqual(
      settingsFallbackStartMessage('big_order'),
      `ripr opened the related test, big_order, for this finding.${tail}`
    );
    // No dangling comma without a name.
    assert.strictEqual(settingsFallbackStartMessage(undefined), `ripr opened the related test for this finding.${tail}`);
  });

  test('blockedRepairStartReason reads the inert start reason from raw LSP actions (#13636)', () => {
    const commit = 'git -C /repo --literal-pathspecs commit -m "<message>" -- src/lib.rs';
    const startReason = `Commit your uncommitted source files first, then run the repair start again; it refuses to begin while they are uncommitted. Commit command: ${commit}`;
    const inert = (actionName: string, reason: string) => ({
      title: actionName,
      kind: 'quickfix.ripr.inspect',
      disabled: { reason },
      data: { action_name: actionName, disabled_reason: 'uncommitted_production_change' },
    });
    const enabledPacket = {
      title: 'Agent handoff: copy packet command',
      command: { command: 'ripr.copyAgentPacketCommand', title: 'packet' },
      data: { action_name: 'copy_agent_packet_command' },
    };
    // The start's own reason wins over a less specific inert action, whatever
    // order the server lists them in.
    assert.strictEqual(
      blockedRepairStartReason([
        inert('copy_targeted_test_brief', 'route not ready'),
        enabledPacket,
        inert('copy_agent_repair_command', startReason),
      ]),
      startReason
    );
    assert.strictEqual(
      blockedRepairStartReason([enabledPacket, inert('copy_gap_repair_packet', 'gap reason')]),
      'gap reason'
    );
    // The caller tells the start's own refusal from a weaker one by name.
    assert.deepStrictEqual(
      blockedRepairStart([inert('copy_targeted_test_brief', 'route not ready'), inert('copy_agent_repair_command', startReason)]),
      { actionName: 'copy_agent_repair_command', reason: startReason, reasonCode: 'uncommitted_production_change' }
    );
    // The machine reason is optional: an older server sends none.
    assert.deepStrictEqual(
      blockedRepairStart([{
        title: 'start',
        disabled: { reason: startReason },
        data: { action_name: 'copy_agent_repair_command' },
      }]),
      { actionName: 'copy_agent_repair_command', reason: startReason }
    );
    assert.strictEqual(
      blockedRepairStart([inert('copy_targeted_test_brief', 'route not ready')])?.actionName,
      'copy_targeted_test_brief'
    );
    // Negatives: no inert action, an inert action outside the start set, a
    // blank reason, a missing machine name, or a non-array result.
    assert.strictEqual(blockedRepairStartReason([enabledPacket]), undefined);
    assert.strictEqual(blockedRepairStartReason([inert('copy_agent_verify_command', 'verify')]), undefined);
    assert.strictEqual(blockedRepairStartReason([inert('copy_agent_repair_command', '  ')]), undefined);
    assert.strictEqual(
      blockedRepairStartReason([{ title: 'Start repair: copy repair command', disabled: { reason: startReason } }]),
      undefined
    );
    assert.strictEqual(blockedRepairStartReason(null), undefined);
  });

  test('findLiveRepairAttemptForSeam returns only resumable awaiting or prepared rows', () => {
    const rows: AttemptInventoryRow[] = [
      { attemptId: 'a1', seamId: 'seam-a', state: 'awaiting_edit', disposition: 'resumable', command: null },
      { attemptId: 'a2', seamId: 'seam-a', state: 'awaiting_edit', disposition: 'prepared_at_other_head', command: null },
      { attemptId: 'a3', seamId: 'seam-a', state: 'awaiting_edit', disposition: 'retry_budget_spent', command: null },
      { attemptId: 'a4', seamId: 'seam-a', state: 'finished_current', disposition: 'resumable', command: null },
      { attemptId: 'a5', seamId: 'seam-b', state: 'prepared', disposition: 'resumable', command: null },
    ];
    assert.strictEqual(findLiveRepairAttemptForSeam(rows, 'seam-a')?.attemptId, 'a1');
    assert.strictEqual(findLiveRepairAttemptForSeam(rows, 'seam-b')?.attemptId, 'a5');
    assert.strictEqual(findLiveRepairAttemptForSeam(rows, 'missing'), undefined);
  });

  test('Start does not reuse an ambiguous or unavailable retained baseline (#13216)', () => {
    const rows: AttemptInventoryRow[] = [
      { attemptId: 'ambiguous', seamId: 'seam-a', state: 'awaiting_edit', disposition: 'baseline_ambiguous', command: 'ripr agent repair --attempt ambiguous --phase after' },
      { attemptId: 'unavailable', seamId: 'seam-a', state: 'awaiting_edit', disposition: 'baseline_unavailable', command: 'ripr agent repair --attempt unavailable --phase after' }
    ];
    // The shared disposition decides even if a recorded after command is
    // present. Operational AwaitingEdit is not permission to continue.
    assert.strictEqual(findLiveRepairAttemptForSeam(rows, 'seam-a'), undefined);
    const clean: AttemptInventoryRow = { attemptId: 'clean', seamId: 'seam-a', state: 'awaiting_edit', disposition: 'resumable', command: 'ripr agent repair --attempt clean --phase after' };
    assert.strictEqual(findLiveRepairAttemptForSeam([...rows, clean], 'seam-a')?.attemptId, 'clean');
  });

  test('parseBeforePhaseRepairStart reads attempt, edit cage, and related test', () => {
    const parsed = parseBeforePhaseRepairStart(beforePhaseStdout());
    assert.ok(parsed);
    assert.strictEqual(parsed?.baselineAmbiguous, false);
    assert.strictEqual(parsed?.attemptId, 'repair-attempt-0123456789abcdef01234567');
    assert.strictEqual(parsed?.seamId, '67fc764ba37d77bd');
    assert.strictEqual(parsed?.relatedTestFile, 'tests/pricing.rs');
    assert.strictEqual(parsed?.relatedTestLine, 4);
    assert.ok(parsed?.summaryLines.some((line) => line.includes('not complete')));
    assert.ok(parsed?.summaryLines.some((line) => line.includes('tests/pricing.rs')));
    assert.ok(parsed?.summaryLines.some((line) => line.includes('Do not edit production code.')));
    assert.ok(parsed?.summaryLines.some((line) => line.includes('Editing outside the cage fails terminally.')));
  });

  test('an ambiguous before baseline preserves identity without suggesting the test edit (#13131)', () => {
    const parsed = parseBeforePhaseRepairStart(beforePhaseStdout(true));
    assert.ok(parsed);
    assert.strictEqual(parsed.baselineAmbiguous, true);
    assert.strictEqual(parsed.attemptId, 'repair-attempt-0123456789abcdef01234567');
    assert.strictEqual(
      parsed.manifestPath,
      'target/ripr/repair-attempts/repair-attempt-0123456789abcdef01234567/attempt.json'
    );
    // The producer retains this after command; it is metadata, not the restart route.
    assert.strictEqual(
      parsed.nextCommand,
      'ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after'
    );
    const summary = parsed.summaryLines.join('\n');
    assert.match(summary, /ambiguous/);
    assert.match(summary, /Incomparable/);
    assert.match(summary, /--phase before/);
    assert.match(summary, /clean state/);
    assert.ok(summary.includes(parsed.manifestPath!));
    assert.doesNotMatch(summary, /awaiting an external test edit|Next after the edit|Allowed edit surface|Related test:/);
    assert.ok(!summary.includes(parsed.nextCommand!));
  });

  test('an explicit comparable before baseline retains the ordinary edit guidance', () => {
    const parsed = parseBeforePhaseRepairStart(beforePhaseStdout(false));
    assert.ok(parsed);
    assert.strictEqual(parsed.baselineAmbiguous, false);
    assert.match(parsed.summaryLines.join('\n'), /awaiting an external test edit/);
    assert.match(parsed.summaryLines.join('\n'), /Next after the edit:/);
    assert.doesNotMatch(parsed.summaryLines.join('\n'), /ambiguous|Incomparable/);
  });

  test('a malformed baseline ambiguity flag is not treated as a comparable result', () => {
    for (const flag of ['true', null, 0, {}, []]) {
      assert.strictEqual(parseBeforePhaseRepairStart(beforePhaseStdout(flag)), undefined);
    }
  });

  test('extractAgentRepairLoopTarget finds the seam-bound repair handoff payload', () => {
    const target = extractAgentRepairLoopTarget([
      {
        title: 'Start repair: copy repair command',
        command: {
          command: 'ripr.copyAgentRepairCommand',
          title: 'Start repair: copy repair command',
          arguments: [
            {
              label: 'agent_repair',
              root: '.',
              seam_id: '67fc764ba37d77bd',
              target_artifact: 'target/ripr/repair-attempts',
              command: 'ripr agent repair --root . --seam-id 67fc764ba37d77bd --phase before',
            },
          ],
        },
      },
    ]);
    assert.ok(target);
    assert.strictEqual(seamIdFromAgentRepairTarget(target), '67fc764ba37d77bd');
  });
});

// Matches render_before_phase_attempt_stdout: the ambiguity field is emitted
// only when true; the actual attempt identity and after command remain present.
function beforePhaseStdout(baselineAmbiguous?: unknown): string {
  return JSON.stringify({
    schema_version: '0.5',
    packets: [
      {
        seam_id: '67fc764ba37d77bd',
        allowed_edit_surface: ['tests/pricing.rs'],
        must_not_change: ['Do not edit production code.', 'Editing outside the cage fails terminally.'],
        missing_discriminators: [{ value: 'discount_threshold (equality boundary)' }],
        nearest_strong_test_to_imitate: {
          file: 'tests/pricing.rs',
          line: 4,
          name: 'below_threshold_has_no_discount',
        },
      },
    ],
    repair_attempt: {
      attempt_id: 'repair-attempt-0123456789abcdef01234567',
      manifest_path: 'target/ripr/repair-attempts/repair-attempt-0123456789abcdef01234567/attempt.json',
      next_command: 'ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after',
      packet_path: 'target/ripr/workflow/agent-packet.json',
      ...(baselineAmbiguous === undefined ? {} : { baseline_ambiguous: baselineAmbiguous }),
    },
  });
}
