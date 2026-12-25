import { describe, expect, test } from 'vitest';
import { isScript } from '../src';

describe('isScript', () => {
  const tests = [
    { input: 'blob:', out: true },
    { input: 'data:', out: true },
    { input: 'javascript:', out: true },
    { input: "https:", out: false },
  ];
  for (const t of tests) {
    test(t.input.toString(), () => {
      expect(isScript(t.input)).toBe(t.out);
    });
  }
});
