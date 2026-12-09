import {test, expect} from 'vitest';
import is from '../src/index.ts';

test('inRange', () => {
	expect(is.isInRange(0, 5)).toBe(true);
	expect(is.isInRange(6, 5)).toBe(false);
});
