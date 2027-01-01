export function price(qty: number, coupon?: string): number {
  const total = qty * 10;
  if (coupon === 'HALF') {
    return total / 2;
  }
  return total;
}
