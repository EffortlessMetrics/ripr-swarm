export class App {
  max = 10;
  handle(n: number): number {
    if (n >= this.max) {
      return 413;
    }
    return 200;
  }
}
