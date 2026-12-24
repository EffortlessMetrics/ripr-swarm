import { expect, test } from 'vitest';
import { pick } from '../src/pick';

test('an empty list picks nothing', () => {
  expect(pick('', '')).toEqual([]);
});
