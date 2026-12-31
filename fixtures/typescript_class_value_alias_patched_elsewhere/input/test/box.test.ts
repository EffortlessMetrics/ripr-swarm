import { expect, test } from 'vitest';
import '../src/patch';
import { Box } from '../src/box';

test('double', () => {
  expect(new Box(2).double()).toBe(6);
});
