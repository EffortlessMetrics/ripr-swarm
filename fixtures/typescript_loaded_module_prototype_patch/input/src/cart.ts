export class Cart {
  list: string[];
  constructor(list: string[]) {
    this.list = list;
  }
  first() {
    return this.list[1];
  }
}
