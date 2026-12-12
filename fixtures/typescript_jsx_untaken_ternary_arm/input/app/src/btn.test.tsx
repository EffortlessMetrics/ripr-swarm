import { render } from '@testing-library/react';
import { expect, test } from 'vitest';
import { Btn } from './ui/btn';

test('renders the idle label', () => {
  expect(render(<Btn />).container.textContent).toBe('go');
});
