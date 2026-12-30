import { describe, expect, it } from 'vitest';
import Queue from '../src/queue';

describe('Queue', () => {
    it('refuses a zero interval in strict mode', () => {
        expect(() => new Queue({ interval: 0, strict: true })).toThrow(
            'strict requires a non-zero interval',
        );
    });
});
