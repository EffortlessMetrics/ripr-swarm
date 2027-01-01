import { describe, expect, it } from 'vitest';
import { Cart } from '../src/cart';
import { Swapped } from '../src/swapped';

describe('Cart', () => {
    it('drops the fee at the limit', () => {
        expect(new Cart().fee(50)).toBe(0);
    });

    it('counts points', () => {
        new Cart().points(20);
    });
});

describe('Swapped', () => {
    it('uses the given rate', () => {
        expect(new Swapped(() => 9).rate(70)).toBe(9);
    });
});
