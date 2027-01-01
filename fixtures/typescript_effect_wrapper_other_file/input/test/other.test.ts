import { it, expect } from 'vitest';
import { value } from '../src/value';

it('other', () => { const n = 1; value(); expect(n).toBe(1); });
