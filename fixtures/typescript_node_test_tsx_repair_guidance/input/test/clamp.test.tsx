import test from 'node:test';
import assert from 'node:assert/strict';
import { clamp } from '../src/clamp.tsx';

test('clamp', () => {
  assert.equal(clamp(20), 10);
  assert.equal(clamp(5), 5);
});
