export interface Cart {
  items: string[];
  dirty: boolean;
}

export function addItem(cart: Cart, item: string): number {
  cart.items.push(item);
  cart.dirty = false;
  return cart.items.length;
}
