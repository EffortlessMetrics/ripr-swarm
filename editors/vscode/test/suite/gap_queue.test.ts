import * as assert from 'assert';
import * as path from 'path';
import {
  actionableGapQueueCanBecomeStale,
  actionableGapQueueCommandIsSafe,
  actionableGapQueueStatusLines,
  readActionableGapQueueStatus,
  validateActionableGapQueue,
} from '../../src/gapQueue';

const workspaceRoot = path.resolve('gap-queue-unit-workspace');
const relativePath = 'target/ripr/reports/actionable-gaps.json';
const filePath = path.join(workspaceRoot, relativePath);

function actionablePacket(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    canonical_gap_id: 'gap:unit:bounded-verify',
    evidence_class: 'predicate_boundary',
    gap_state: 'actionable',
    actionability: 'extend_related_test',
    source_file: 'crates/ordinary_shop/src/lib.rs',
    repair_kind: 'add_boundary_assertion',
    verify_command: 'cargo test -p ordinary_shop threshold_case',
    verify_command_source: 'related_test_or_observer.name',
    repair_route_source: 'canonical_item.repair_route',
    receipt_command_or_path: 'ripr agent receipt --root . --json',
    public_projection_eligible: true,
    projection_exclusion_reasons: [],
    related_test_or_observer: {
      file: 'crates/ordinary_shop/tests/pricing.rs',
      name: 'threshold_case',
    },
    ...overrides,
  };
}

function actionableReport(overrides: Record<string, unknown> = {}): string {
  const report: Record<string, unknown> = {
    schema_version: '0.1',
    tool: 'ripr',
    report: 'actionable-gaps',
    summary: {
      actionable_gaps: 1,
      packets_emitted: 1,
    },
    packets: [actionablePacket()],
    ...overrides,
  };
  return JSON.stringify(report);
}

suite('gapQueue module', () => {
  test('actionableGapQueueCanBecomeStale matches editor stale gating states', () => {
    assert.strictEqual(actionableGapQueueCanBecomeStale('topActionableGap'), true);
    assert.strictEqual(actionableGapQueueCanBecomeStale('missing'), false);
    assert.strictEqual(actionableGapQueueCanBecomeStale('malformed'), false);
  });

  test('validateActionableGapQueue admits bounded related-test verify commands', () => {
    const status = validateActionableGapQueue(actionableReport(), workspaceRoot, filePath, [workspaceRoot]);
    assert.strictEqual(status.state, 'topActionableGap');
    assert.strictEqual(status.verifyCommand, 'cargo test -p ordinary_shop threshold_case');
    assert.strictEqual(status.relatedTest, 'crates/ordinary_shop/tests/pricing.rs');
  });

  test('validateActionableGapQueue rejects bounded verify when name does not match command', () => {
    const raw = actionableReport();
    const parsed = JSON.parse(raw) as { packets: Array<Record<string, unknown>> };
    parsed.packets[0].verify_command = 'cargo test -p ordinary_shop other_case';
    const status = validateActionableGapQueue(JSON.stringify(parsed), workspaceRoot, filePath, [workspaceRoot]);
    assert.strictEqual(status.state, 'unsafeCommand');
  });

  test('readActionableGapQueueStatus maps missing file to missing state', async () => {
    const status = await readActionableGapQueueStatus(workspaceRoot, async () => undefined);
    assert.strictEqual(status.state, 'missing');
  });

  test('actionableGapQueueStatusLines omits noWorkspace queue rows', () => {
    const lines = actionableGapQueueStatusLines('ready', {
      relativePath,
      state: 'noWorkspace',
    }, workspaceRoot);
    assert.deepStrictEqual(lines, []);
  });

  test('actionableGapQueueStatusLines projects stale editor evidence', () => {
    const lines = actionableGapQueueStatusLines('stale', {
      relativePath,
      state: 'topActionableGap',
    }, workspaceRoot);
    assert.ok(lines[0]?.includes('stale'));
  });

  test('actionableGapQueueCommandIsSafe rejects broad agent verify snapshots', () => {
    const command =
      "ripr agent verify --root . --json --before before.json --after after.json --repo-exposure.json";
    assert.strictEqual(actionableGapQueueCommandIsSafe(command, [workspaceRoot]), false);
  });
});