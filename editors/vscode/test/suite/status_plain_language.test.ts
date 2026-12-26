import * as assert from 'assert';
import {
  REPAIR_COCKPIT_DETAILS_HEADER,
  missingRepairQueueLeadLine,
  noSnapshotWorkspaceStatusLine,
  repairCockpitLeadsStatus,
  topLimitationHeadline,
  topLimitationNextStep,
  topLimitationReportLines
} from '../../src/statusPlainLanguage';

const REFRESH = 'ripr: Refresh Full Analysis';

suite('Show Status plain-language lead (#17414)', () => {
  test('a missing gap report without a setup blocker moves the cockpit to details', () => {
    assert.strictEqual(repairCockpitLeadsStatus('missing', false), false);
    assert.strictEqual(repairCockpitLeadsStatus('noWorkspace', false), false);
  });

  test('a saved queue, a fail-closed queue or a setup blocker keeps the cockpit first', () => {
    for (const state of [
      'topActionableGap',
      'noAction',
      'reportOnly',
      'staticLimitOnly',
      'blocked',
      'malformed',
      'unsupportedSchema',
      'wrongRoot',
      'stale',
      'unsafePath',
      'unsafeCommand'
    ]) {
      assert.strictEqual(repairCockpitLeadsStatus(state, false), true, state);
    }
    // A real setup problem is never demoted, even on a first run.
    assert.strictEqual(repairCockpitLeadsStatus('missing', true), true);
  });

  test('no snapshot while an analysis runs says so and does not ask for a save (#18817)', () => {
    const line = noSnapshotWorkspaceStatusLine(true, REFRESH);
    assert.ok(line.startsWith('ripr workspace status: No results yet.'), line);
    assert.ok(line.includes('still running'), line);
    assert.ok(!/\bsave\b/i.test(line), line);
    assert.ok(!line.includes(REFRESH), line);
  });

  test('no snapshot with nothing running names both ways to start (#18817)', () => {
    const line = noSnapshotWorkspaceStatusLine(false, REFRESH);
    assert.ok(line.startsWith('ripr workspace status: No analysis yet.'), line);
    assert.ok(line.includes('Open or save a Rust or enabled preview-language file'), line);
    assert.ok(line.includes(REFRESH), line);
    assert.ok(!line.includes('still running'), line);
  });

  test('the missing-queue lead line is plain and names the report as optional', () => {
    const line = missingRepairQueueLeadLine('target/ripr/reports/actionable-gaps.json');
    assert.strictEqual(
      line,
      'Repair queue: no saved gap report yet (target/ripr/reports/actionable-gaps.json). This is optional; ripr diagnostics, hover and code actions work without it.'
    );
    assert.ok(!line.includes('fail_closed'));
    assert.ok(!line.includes('not_available'));
    assert.ok(REPAIR_COCKPIT_DETAILS_HEADER.startsWith('Details'));
  });
});

suite('Show Main Analysis Limit plain-language lead (#17414)', () => {
  test('canonical static limitation leads with a sentence and keeps raw fields under Details', () => {
    const lines = topLimitationReportLines({
      status: 'canonical_static_limitation',
      category: 'canonical_static_limitation',
      repairRoute: 'inspect_full_evidence',
      whyNotActionable: 'producer-owned static evidence is limited; inspect the named limitation'
    }, REFRESH);
    assert.strictEqual(lines[0], 'ripr top limitation:');
    assert.ok(lines[1].includes('static analysis limit'), lines.join('\n'));
    assert.ok(!lines[1].includes('_'), 'the lead sentence carries no machine tokens');
    assert.ok(lines[2].startsWith('  What to do: '), lines.join('\n'));
    assert.ok(lines[2].includes('ripr.diagnosticProfile'), lines.join('\n'));
    const detailsIndex = lines.indexOf('  Details:');
    assert.ok(detailsIndex > 2, lines.join('\n'));
    assert.deepStrictEqual(lines.slice(detailsIndex + 1), [
      '    limitation_category: canonical_static_limitation',
      '    repair_route: inspect_full_evidence',
      '    why_not_actionable: producer-owned static evidence is limited; inspect the named limitation'
    ]);
    const lead = lines.slice(0, detailsIndex).join('\n');
    assert.ok(!lead.includes('limitation_category'));
    assert.ok(!lead.includes('repair_route'));
  });

  test('the lead never reads as a runtime or test result', () => {
    const lead = topLimitationReportLines({ category: 'canonical_static_limitation' }, REFRESH).join('\n');
    for (const word of ['killed', 'survived', 'untested', 'proven', 'adequate']) { // ripr-allow: static-language: negative oracle listing banned words
      assert.ok(!new RegExp(`\\b${word}\\b`, 'i').test(lead), word);
    }
    assert.ok(lead.includes('This is a static analysis limit, not a test result.'));
  });

  test('a run where nothing was analyzed does not claim a static analysis limit', () => {
    for (const status of ['analysis_failed', 'no_snapshot', 'analysis_running', 'workspace_ambiguous']) {
      const lines = topLimitationReportLines({ status, category: status }, REFRESH);
      assert.ok(!lines.includes('  This is a static analysis limit, not a test result.'), `${status}: ${lines.join('\n')}`);
    }
    const limited = topLimitationReportLines({ status: 'run_limited', category: 'run_limited' }, REFRESH);
    assert.ok(limited.includes('  This is a static analysis limit, not a test result.'), limited.join('\n'));
  });

  test('an unknown category falls back to the server sentence, not an invented meaning', () => {
    assert.strictEqual(topLimitationHeadline({ status: 'static_unknown_limit' }), undefined);
    const lines = topLimitationReportLines({
      status: 'brand_new_limit',
      category: 'brand_new_limit',
      repairRoute: 'brand_new_route',
      whyNotActionable: 'the producer reported something new'
    }, REFRESH);
    assert.strictEqual(lines[1], '  The producer reported something new.');
    assert.ok(!lines.some((line) => line.startsWith('  What to do:')), lines.join('\n'));
    assert.ok(lines.includes('    limitation_category: brand_new_limit'));
    assert.ok(lines.includes('    repair_route: brand_new_route'));
  });

  test('with no fields at all the lead points at the details instead of guessing', () => {
    const lines = topLimitationReportLines({}, REFRESH);
    assert.strictEqual(lines[1], '  ripr reported an analysis limit; see the details below.');
    assert.ok(!lines.includes('  Details:'));
  });

  test('known recovery routes map to concrete editor steps', () => {
    assert.strictEqual(topLimitationNextStep('refresh', REFRESH), `Run ${REFRESH}, then check again.`);
    assert.match(topLimitationNextStep('use_single_workspace_root_and_restart', REFRESH) ?? '', /Select Workspace Root.*Restart Server/);
    assert.strictEqual(topLimitationNextStep('not_a_route', REFRESH), undefined);
    assert.strictEqual(topLimitationNextStep(undefined, REFRESH), undefined);
  });
});
