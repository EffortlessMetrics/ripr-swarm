export class Box {
  items: number[] = [];
  max = 5;

  add(n: number): void {
    this.items.push(n);
    if (this.items.length >= this.max) {
      this.flush();
      return;
    }
  }

  flush(): void {
    this.items = [];
  }
}
