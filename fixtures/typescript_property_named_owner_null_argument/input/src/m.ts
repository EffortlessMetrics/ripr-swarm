export function price(item: { price: number } | null): number {
  if (item === null) {
    return -1;
  }
  return item.price;
}
