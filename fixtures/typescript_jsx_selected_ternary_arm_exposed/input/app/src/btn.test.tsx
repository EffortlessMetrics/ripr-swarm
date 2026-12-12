import { render } from '@testing-library/react';
import { expect, test } from 'vitest';
import { Btn } from './ui/btn';

test('renders the loading label', () => {
  expect(render(<Btn loading />).container.textContent).toBe('wait');
});
