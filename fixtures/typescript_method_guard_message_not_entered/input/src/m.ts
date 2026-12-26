export class Gate {
  run(id: string): string {
    if (id === "constructor") {
      throw new Error("nope");
    }
    return id;
  }
}
