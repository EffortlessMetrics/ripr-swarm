export class Box {
  items: number[] = [];
  size = 0;
  max = 5;
  add(n: number) {
    this.items.push(n);
    if (this.items.length >= this.max) {
      this.flush();
      return;
    }
    this.size = this.items.length;
  }
  flush() {
    this.items = [];
  }
}
