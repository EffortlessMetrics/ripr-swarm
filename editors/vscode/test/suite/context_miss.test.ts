import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
import { contextMissMessage, nearestFindingLine, parseContextMiss } from '../../src/contextMiss';

interface MissCase {
  name: string;
  selector: string;
  clause: string;
  expectedLines: number[];
  nearestOnly: boolean;
}

function refusal(selector: string, clause: string): string {
  return `ripr: no finding matched ${JSON.stringify(selector)}; run \`ripr check --json\` to list available finding ids. ${clause}`;
}

suite('Copy Context says a line has no finding instead of failing', () => {
  test('reads the finding lines from every clause the CLI writes', () => {
    const fixture = JSON.parse(fs.readFileSync(
      path.resolve(__dirname, '../../../test-fixtures/context-miss/messages.json'),
      'utf8'
    )) as { cases: MissCase[] };
    assert.ok(fixture.cases.length >= 3, 'the shared fixture must hold the clause shapes');
    for (const entry of fixture.cases) {
      const miss = parseContextMiss(refusal(entry.selector, entry.clause), entry.selector);
      assert.ok(miss, entry.name);
      assert.deepStrictEqual(miss.findingLines, entry.expectedLines, entry.name);
      assert.strictEqual(miss.nearestOnly, entry.nearestOnly, entry.name);
      assert.strictEqual(miss.limited, false, entry.name);
    }
  });

  test('names the line with a finding and the button target', () => {
    const miss = parseContextMiss(
      refusal('src/utils.ts:1', 'No finding is at line 1, but this run has a finding at another line of that file: it is at src/utils.ts:112. Retry with one of those locations'),
      'src/utils.ts:1'
    );
    assert.ok(miss);
    assert.strictEqual(
      contextMissMessage(miss, 'src/utils.ts', 1),
      'No ripr finding on line 1 of src/utils.ts. This file has a finding on line 112.'
    );
    assert.strictEqual(nearestFindingLine(miss, 1), 112);
  });

  test('does not borrow the lines of a longer path that ends with the asked file', () => {
    const miss = parseContextMiss(
      refusal('src/lib.rs:1', 'No finding is at line 1, but this run has findings at other lines of that file: they are at crates/a/src/lib.rs:4, src/lib.rs:9. Retry with one of those locations'),
      'src/lib.rs:1'
    );
    assert.deepStrictEqual(miss?.findingLines, [9]);
  });

  test('an incomplete run is not read as an all-clear', () => {
    const miss = parseContextMiss(
      refusal('src/lib.rs:1', '"src/lib.rs" exists, but this run has no finding anywhere in it. The analysis was incomplete, so that file may not have been analyzed'),
      'src/lib.rs:1'
    );
    assert.ok(miss?.limited);
    assert.ok(contextMissMessage(miss, 'src/lib.rs', 1).includes('a finding may be missing'));
  });

  test('other failures and other selectors are not a miss', () => {
    assert.strictEqual(parseContextMiss('ripr: could not run git', 'src/lib.rs:1'), undefined);
    assert.strictEqual(parseContextMiss(refusal('src/lib.rs:12', ''), 'src/lib.rs:1'), undefined);
  });
});
