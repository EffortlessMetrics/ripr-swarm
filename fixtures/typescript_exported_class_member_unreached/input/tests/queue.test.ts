import { describe, expect, it } from 'vitest';
import { Queue } from '../src/queue';

describe('Queue', () => {
    it('keeps its size', () => {
        expect(new Queue(3).size).toBe(3);
    });
});
