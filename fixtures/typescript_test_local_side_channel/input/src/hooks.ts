export class Hooks {
  hs: Array<() => void> = []
  names: string[] = []
  hook(name: string, fn: () => void) {
    this.names.push(name + ':')
    this.hs.push(fn)
    return () => {}
  }
  run() {
    this.hs.forEach((h) => h())
  }
}
