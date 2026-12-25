import { expect, it } from 'vitest';
import { remaining } from '../src/options';

it('counts down', () => {
    expect(remaining({ key: 'a', wait: 10, maxWait: 0 }, 4)).toBe(6);
});
