export const log: string[] = [];
export function process(n: number): number {
  log.push("start");
  ;
  return n * 2;
}
function audit(msg: string): void {
  void msg;
}
