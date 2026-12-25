export function tier(p: number, vip: boolean): string {
  if (vip) {
    return "VIP";
  }
  return "base" + p;
}
