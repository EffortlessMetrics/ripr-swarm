import { expect, test } from 'vitest';
import { make } from '../src/m';

test('labels', () => {
  expect(make().label.length).toBe(3);
});
