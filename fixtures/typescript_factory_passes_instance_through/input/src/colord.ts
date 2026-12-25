export class Colord {
  readonly value: number;

  constructor(input: number) {
    this.value = input;
  }

  public isBig(): boolean {
    return this.value >= 10;
  }
}

export function colord(input: number | Colord): Colord {
  if (input instanceof Colord) return input;
  return new Colord(input);
}
