export class Counter {
  n = 0;
  inc(by: number = 2) { this.n += by; return this.n; }
}
