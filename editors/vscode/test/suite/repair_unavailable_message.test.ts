import * as assert from 'assert';
import { repairUnavailableMessage, type DiagnosticLike } from '../../src/repairUnavailableMessage';

const START_FALLBACK = 'No current ripr repair gap is available near the active selection.';
const COPY_FALLBACK = 'No ripr repair gap diagnostic contains the active selection.';

function diagnostic(code: DiagnosticLike['code'], line: number, endLine = line, source = 'ripr'): DiagnosticLike {
  return { source, code, range: { start: { line }, end: { line: endLine } } };
}

suite('Repair commands explain a line with no repair (#19689)', () => {
  test('a finding on the selected line is named, with the hover as the next step', () => {
    for (const code of ['no_static_path', 'weakly_exposed', 'infection_unknown', 'static_unknown', { value: 'exposed' }]) {
      const start = repairUnavailableMessage([diagnostic(code, 63)], 63, 'start', START_FALLBACK, false);
      assert.ok(start.startsWith('The ripr finding on this line is not a test gap ripr can turn into a repair, so there is no repair to start.'), start);
      assert.ok(start.includes('Hover the finding'), start);
      const copy = repairUnavailableMessage([diagnostic(code, 63)], 63, 'copy', COPY_FALLBACK, false);
      assert.ok(copy.includes('so there is no repair packet to copy.'), copy);
    }
  });

  test('the withheld-findings hint on the line names the hidden findings and the setting', () => {
    const message = repairUnavailableMessage(
      [diagnostic('ripr-diagnostic-preview-withheld', 194)],
      194,
      'start',
      START_FALLBACK,
      false
    );
    assert.ok(message.startsWith('The default actionable profile hides the ripr findings on this line'), message);
    assert.ok(message.includes('set ripr.diagnosticProfile to "full"'), message);
  });

  test('a visible finding outranks the withheld hint on the same line', () => {
    const message = repairUnavailableMessage(
      [diagnostic('ripr-diagnostic-preview-withheld', 5), diagnostic('no_static_path', 5)],
      5,
      'copy',
      COPY_FALLBACK,
      false
    );
    assert.ok(message.startsWith('The ripr finding on this line'), message);
  });

  test('paused diagnostics on an unsaved file ask for a save first', () => {
    const paused = [diagnostic('ripr-diagnostic-quarantine-withdrawn', 0)];
    const message = repairUnavailableMessage(paused, 40, 'start', START_FALLBACK, true);
    assert.ok(message.includes('unsaved changes'), message);
    assert.ok(message.includes('Save the file and try again.'), message);
    // A paused marker left over on a saved file does not ask for a save.
    assert.strictEqual(repairUnavailableMessage(paused, 40, 'start', START_FALLBACK, false), START_FALLBACK);
  });

  test('a service marker on the line is not called a finding (#19697 review)', () => {
    for (const code of [
      'ripr-diagnostic-quarantine-withdrawn',
      'ripr-diagnostic-budget-omitted',
      'ripr-diagnostic-analysis-pending',
      'ripr-diagnostic-language-not-analyzed'
    ]) {
      const message = repairUnavailableMessage([diagnostic(code, 0)], 0, 'start', START_FALLBACK, false);
      assert.strictEqual(message, START_FALLBACK, code);
    }
  });

  test('a multi-line finding covers the lines inside its range', () => {
    const message = repairUnavailableMessage([diagnostic('weakly_exposed', 10, 14)], 12, 'start', START_FALLBACK, false);
    assert.ok(message.startsWith('The ripr finding on this line'), message);
  });

  test('nothing on the line keeps the command fallback', () => {
    assert.strictEqual(repairUnavailableMessage([], 3, 'start', START_FALLBACK, false), START_FALLBACK);
    assert.strictEqual(repairUnavailableMessage([diagnostic('no_static_path', 9)], 3, 'start', START_FALLBACK, false), START_FALLBACK);
    assert.strictEqual(repairUnavailableMessage([diagnostic('ripr-diagnostic-preview-withheld', 9)], 3, 'copy', COPY_FALLBACK, false), COPY_FALLBACK);
    assert.strictEqual(
      repairUnavailableMessage([diagnostic('no_static_path', 3, 3, 'rust-analyzer')], 3, 'start', START_FALLBACK, false),
      START_FALLBACK,
      'a diagnostic from another tool is not a ripr finding'
    );
    assert.strictEqual(
      repairUnavailableMessage([diagnostic('ripr-gap-missing-check', 3)], 3, 'copy', COPY_FALLBACK, false),
      COPY_FALLBACK,
      'a gap diagnostic is the repair route itself, not an explanation for its absence'
    );
    assert.strictEqual(repairUnavailableMessage([diagnostic(undefined, 3)], 3, 'start', START_FALLBACK, false), START_FALLBACK);
  });
});
