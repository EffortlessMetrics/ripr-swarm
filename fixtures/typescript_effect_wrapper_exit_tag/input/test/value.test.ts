import { it, expect } from 'vitest';
import { Effect } from 'effect';
import { value } from '../src/value';

it('value', () => expect(Effect.runSync(Effect.exit(value()))._tag).toBe('Success'));
