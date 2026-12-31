import { expect, test } from 'vitest';
import { tags } from './tags';

test('tags', () => {
  expect(tags('a')).toEqual(new Set(['a', 'all']));
});
