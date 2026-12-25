const clamp = (n: number): number => {
  const wide = n * 2;
  return wide >= 8 ? 10 : wide;
};

export const total = (n: number): number => clamp(n) > 0 ? 1 : 0;
