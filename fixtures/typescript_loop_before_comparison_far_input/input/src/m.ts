export function bulk(units: number, on = true): boolean {
  let boxes = 0;
  for (let i = 0; i < units; i += 12) boxes++;
  if (boxes > 1000) return false;
  return units >= 1000 && on;
}
