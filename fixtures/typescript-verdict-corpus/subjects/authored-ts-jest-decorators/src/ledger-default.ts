function auditDefault(_target: object, _key: string, descriptor: PropertyDescriptor): void {
  const original = descriptor.value as (n: number) => number;
  descriptor.value = function (this: unknown, n: number): number {
    return original.call(this, n);
  };
}

export default class Ledger {
  @auditDefault
  total(n: number): number {
    return n * 2;
  }
}
