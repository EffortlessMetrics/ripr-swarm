import { fee } from "./fee";

export function price(amount: number): number {
  if (amount > 100) {
    return fee(amount - 20);
  }
  return fee(amount);
}
