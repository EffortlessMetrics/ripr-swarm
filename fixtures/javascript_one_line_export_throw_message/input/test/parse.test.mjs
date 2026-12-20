import { test } from 'node:test';
import assert from 'node:assert';
import { parse } from '../src/parse.mjs';

test('parse throws new', () => {
  assert.throws(() => parse(), { message: 'new' });
});