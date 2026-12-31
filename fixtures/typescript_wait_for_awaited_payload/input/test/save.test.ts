import { waitFor } from '@testing-library/react';
import { expect, test, vi } from 'vitest';
import { save } from '../src/save';

test('reports a saved draft', async () => {
  const onSaved = vi.fn();
  save('note', onSaved);
  await waitFor(() => {
    expect(onSaved).toHaveBeenCalledWith('saved');
  });
});
