export function tier(p: number, vip: boolean): string {
  out: if (vip) {
    return "VIP";
  }
  return "base" + p;
}
