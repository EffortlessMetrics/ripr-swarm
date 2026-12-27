import {test, expect} from 'vitest';
import is from '../src/index.ts';

test('inRange', () => {
	expect(is.isInRange(3, 5)).toBe(true);
});
