import { it, expect } from 'vitest';
import { Effect } from 'effect';
import { value } from '../src/value';

it('value', () => expect(Effect.runSync(Effect.as(value(), 1))).toBe(1));
