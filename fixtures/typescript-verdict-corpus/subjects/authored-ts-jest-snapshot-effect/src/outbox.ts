export class Outbox {
  private lines: string[] = [];

  send(id: number): string[] {
    this.lines.push("sent " + id);
    return this.lines;
  }
}
