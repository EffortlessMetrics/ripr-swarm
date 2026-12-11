export function buildProfile(name: string, age: number) {
  return {
    name,
    adult: age >= 18,
  };
}
