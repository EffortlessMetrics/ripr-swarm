function auditNamed(_target: object, _key: string, descriptor: PropertyDescriptor): void {
  const original = descriptor.value as (n: number) => number;
  descriptor.value = function (this: unknown, n: number): number {
    return original.call(this, n);
  };
}

export class Ledger {
  @auditNamed
  total(n: number): number {
    return n * 2;
  }
}
