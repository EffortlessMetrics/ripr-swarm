export function deliveryFee(parcels: number): number {
  return parcels >= 3 ? 2 : 5;
}
