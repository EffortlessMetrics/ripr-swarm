export function total(prices: number[], shipping: number) {
  return prices.reduce((sum, price) => sum + price, 0) - shipping
}
