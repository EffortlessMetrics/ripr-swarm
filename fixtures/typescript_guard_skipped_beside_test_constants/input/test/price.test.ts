import { test } from 'node:test';
import assert from 'node:assert/strict';
import { price } from '../src/price.ts';
const fixtures: any = {};
const EXPECTED = 30;
test('price', () => {
  assert.strictEqual(price(3, 'FULL'), EXPECTED);
});
