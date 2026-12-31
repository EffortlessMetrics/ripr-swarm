export class Order {
  constructor(private readonly quantity: number) {}

  fee(): number {
    return this.quantity * 3;
  }
}
