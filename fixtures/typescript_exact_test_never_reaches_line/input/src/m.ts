export type Item = { group?: string };

export class Menu {
  group = "main";
  items: Item[] = [];
  open = true;

  label(item: Item) {
    item.group = this.group;
  }

  add(item: Item | boolean) {
    if (typeof item !== "object") {
      this.open = item;
      return this;
    }
    this.items.push(item);
    this.label(item);
    return this;
  }
}

export function find(menu: Menu, name: string) {
  return menu.open ? name : null;
}
