import * as assert from 'assert';
import {
  REPAIR_COCKPIT_DETAILS_HEADER,
  missingRepairQueueLeadLine,
  noSnapshotWorkspaceStatusLine,
  receiptStatusReportLines,
  receiptStatusSummary,
  routeQualityLine,
  workspaceRunStatusLine,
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

  test('every server run state gets a sentence and keeps its token (#20306)', () => {
    // The tokens `AnalysisHealth::run_status` and `derive_run_status_with_outcome`
    // can return, apart from `no_snapshot`, which has its own line.
    const states = [
      'full',
      'seams_deferred',
      'limited',
      'limited_partial_scope',
      'limited_incomplete_input',
      'cache_limited',
      'stale'
    ];
    const sentences = new Set<string>();
    for (const state of states) {
      const line = workspaceRunStatusLine(state);
      assert.ok(line.startsWith('ripr workspace status: '), line);
      assert.ok(line.endsWith(` (state: ${state})`), line);
      const sentence = line.slice('ripr workspace status: '.length, -` (state: ${state})`.length);
      assert.ok(/^[A-Z].*\.$/.test(sentence), line);
      assert.ok(!sentence.includes('_'), line);
      sentences.add(sentence);
    }
    assert.strictEqual(sentences.size, states.length, 'each state has its own sentence');
    // Only `full` may read as a run without limits.
    assert.strictEqual(
      workspaceRunStatusLine('full'),
      'ripr workspace status: The last analysis finished and recorded no limit. (state: full)'
    );
    for (const state of states.filter((state) => state !== 'full')) {
      assert.ok(!workspaceRunStatusLine(state).includes('no limit'), state);
    }
  });

  test('an unknown run state is printed as it arrived, with no invented meaning (#20306)', () => {
    assert.strictEqual(workspaceRunStatusLine('some_new_state'), 'ripr workspace status: some_new_state');
  });

  test('receipt status replaces only the not_available placeholder (#20306)', () => {
    const none = { receiptStatus: 'not_available', latestOutcome: 'not_available', missingReason: 'not_available' };
    assert.deepStrictEqual(receiptStatusReportLines(none), [
      'ripr receipt status:',
      '  Receipt for the top gap: ripr has no receipt to show.',
      '  Latest repair attempt: ripr has no repair attempt to show.'
    ]);
    assert.strictEqual(receiptStatusSummary(none), 'ripr receipt status: ripr has no receipt to show for the top gap.');

    const reported = { receiptStatus: 'improved', latestOutcome: 'pass', missingReason: 'not_available' };
    assert.deepStrictEqual(receiptStatusReportLines(reported), [
      'ripr receipt status:',
      '  Receipt for the top gap: improved',
      '  Latest repair attempt: pass'
    ]);
    assert.strictEqual(receiptStatusSummary(reported), 'ripr receipt status: improved');

    assert.strictEqual(
      receiptStatusSummary({ ...none, latestOutcome: 'fail' }),
      'ripr receipt status: ripr has no receipt to show for the top gap; latest repair attempt: fail'
    );
  });

  test('a missing receipt never reads as a checked absence (#20306)', () => {
    // `not_available` is also what the server sends when it did not look or
    // could not read the ledger, so no wording may say that nothing exists.
    const none = { receiptStatus: 'not_available', latestOutcome: 'not_available', missingReason: 'not_available' };
    const cases = [
      none,
      { ...none, status: 'no_snapshot' },
      { ...none, status: 'workspace_root_blocked', missingReason: 'workspace_root_ambiguous' },
      { ...none, missingReason: 'no_attempt_recorded' },
      { ...none, missingReason: 'a_new_reason' }
    ];
    for (const fields of cases) {
      for (const line of [...receiptStatusReportLines(fields), receiptStatusSummary(fields), routeQualityLine(undefined)]) {
        assert.ok(!/none recorded|not found|no receipt recorded|does not exist|no .* exists/i.test(line), line);
        assert.ok(!line.includes('not_available'), line);
      }
    }
  });

  test('a response the server did not look for says so (#20306)', () => {
    const none = { receiptStatus: 'not_available', latestOutcome: 'not_available', missingReason: 'not_available' };
    const noSnapshot = { ...none, status: 'no_snapshot' };
    assert.strictEqual(
      receiptStatusReportLines(noSnapshot)[1],
      '  Nothing has been analyzed yet, so no gap is known and ripr did not look for a receipt. (state: no_snapshot)'
    );
    assert.strictEqual(
      receiptStatusSummary(noSnapshot),
      'ripr receipt status: Nothing has been analyzed yet, so no gap is known and ripr did not look for a receipt.'
    );

    const blocked = { ...none, status: 'workspace_root_blocked', missingReason: 'workspace_root_ambiguous' };
    assert.deepStrictEqual(receiptStatusReportLines(blocked), [
      'ripr receipt status:',
      '  ripr did not look for a receipt because it has no single workspace root to read from. (state: workspace_root_blocked)',
      '  Receipt for the top gap: ripr has no receipt to show.',
      '  Latest repair attempt: ripr has no repair attempt to show.',
      '  Why: More than one workspace folder could be analyzed, so ripr has not picked one. (reason: workspace_root_ambiguous)'
    ]);
    assert.strictEqual(
      receiptStatusSummary(blocked),
      'ripr receipt status: ripr did not look for a receipt because it has no single workspace root to read from.'
    );
    // Any other status adds no line.
    assert.strictEqual(receiptStatusReportLines({ ...none, status: 'ok' }).length, 3);
  });

  test('every reason the server sends gets a sentence and keeps its token (#20306)', () => {
    // `root_authority_block_reason` and `receipt_status_from_ledger` on the server.
    const reasons = [
      'no_attempt_recorded',
      'workspace_root_ambiguous',
      'workspace_root_unavailable',
      'workspace_root_removed',
      'workspace_root_changed',
      'analysis_snapshot_stale'
    ];
    const none = { receiptStatus: 'not_available', latestOutcome: 'not_available', missingReason: 'not_available' };
    const seen = new Set<string>();
    for (const reason of reasons) {
      const line = receiptStatusReportLines({ ...none, missingReason: reason }).at(-1) ?? '';
      assert.ok(line.startsWith('  Why: '), line);
      assert.ok(line.endsWith(` (reason: ${reason})`), line);
      const sentence = line.slice('  Why: '.length, -` (reason: ${reason})`.length);
      assert.ok(/^[A-Z].*\.$/.test(sentence) && !sentence.includes('_'), line);
      seen.add(sentence);
      assert.ok(receiptStatusSummary({ ...none, missingReason: reason }).endsWith(`${sentence} (reason: ${reason})`));
    }
    assert.strictEqual(seen.size, reasons.length);
    // An unknown reason is printed as it arrived.
    assert.strictEqual(receiptStatusReportLines({ ...none, missingReason: 'a_new_reason' }).at(-1), '  Why: a_new_reason');
  });

  test('route quality with nothing to show says so without claiming no report exists (#20306)', () => {
    const empty = 'ripr route quality: ripr has no route quality report to show.';
    assert.strictEqual(routeQualityLine(undefined), empty);
    assert.strictEqual(routeQualityLine(null), empty);
    assert.strictEqual(routeQualityLine(''), empty);
    assert.strictEqual(routeQualityLine('passing; 2 rows'), 'ripr route quality: passing; 2 rows');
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
