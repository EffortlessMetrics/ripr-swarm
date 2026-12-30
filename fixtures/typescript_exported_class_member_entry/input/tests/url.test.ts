import { describe, expect, it } from 'vitest';
import { Url } from '../src/url';

describe('Url', () => {
    it('reads the user name', () => {
        expect(new Url('alice:secret').username).toBe('alice');
    });
});
