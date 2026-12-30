export class History {
  log: number[] = []
  readonly limit = this.log.length >= 0 ? 10 : 20

  push(entry: number): void {
    this.log.push(entry)
  }
}
