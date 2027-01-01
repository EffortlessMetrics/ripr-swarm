import { expect, test } from 'vitest';
import './shared';
import { Box } from '../src/box';

test('twice', () => {
  expect(Box.twice(2)).toBe(4);
});
