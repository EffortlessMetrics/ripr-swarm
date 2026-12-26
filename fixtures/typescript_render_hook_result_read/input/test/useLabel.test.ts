import { expect, test } from 'vitest';
import { renderHook } from '@testing-library/react';
import { useLabel } from '../src/useLabel';

test('labels a saved document', () => {
  const { result } = renderHook(() => useLabel(true));
  expect(result.current.label).toBe('saved');
});
