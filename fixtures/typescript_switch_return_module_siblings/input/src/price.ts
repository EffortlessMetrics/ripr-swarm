import type { Tier } from './tier';

// Price per tier, in whole units.
export function price(kind: string): number {
  switch (kind) {
    case 'gold':
      return 10;
    case 'silver':
      return 7;
    default:
      return 0;
  }
}

export function describe(tier: Tier): string {
  return `tier ${tier}`;
}
