import { test } from 'node:test';
import assert from 'node:assert/strict';
import { size } from '../src/size.ts';
test('size', () => {
  assert.strictEqual(size({ kind: 7 }), 2);
});
