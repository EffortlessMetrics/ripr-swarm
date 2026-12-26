export function build(name: string, age: number) {
  return {
    name: name,
    adult: age >= 18,
    level: age * 3,
  };
}
