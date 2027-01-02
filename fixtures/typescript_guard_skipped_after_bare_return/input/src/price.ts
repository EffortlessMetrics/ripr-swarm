export function price(qty: number, coupon?: string) {
  if (!coupon) return
  if (qty === 1) {
    return 'uno'
  }
  return 'other'
}
