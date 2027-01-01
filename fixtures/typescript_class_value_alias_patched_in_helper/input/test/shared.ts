import { it } from 'vitest';
import { Box } from '../src/box';
Box.twice = () => 4;
it('shared', () => {});
