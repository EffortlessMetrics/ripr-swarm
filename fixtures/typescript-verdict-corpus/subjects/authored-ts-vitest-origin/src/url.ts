export class Url {
  constructor(private host: string) {}

  get origin(): string {
    return "https://" + this.host.toLowerCase();
  }
}
