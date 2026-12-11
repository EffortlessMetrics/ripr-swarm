import { describe, expect, it } from 'vitest';
import { buildProfile } from '../src/profile';

describe('profile', () => {
  it('records adulthood', () => {
    expect(buildProfile('bo', 30)).toEqual({ name: 'bo', adult: true, tags: [] });
  });
});
