export const pick = (a: string, s: string) => s.split(',').filter(Boolean).map(() => {
  return a;
});
