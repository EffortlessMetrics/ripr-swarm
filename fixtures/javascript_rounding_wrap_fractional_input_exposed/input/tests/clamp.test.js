import test from 'node:test';
import assert from 'node:assert/strict';
import { clamp } from '../src/clamp.js';

test('passes through', () => {
  assert.equal(clamp(5, 0, 10), 5);
});

test('keeps fractions', () => {
  assert.equal(clamp(5.5, 0, 10), 5.5);
});
