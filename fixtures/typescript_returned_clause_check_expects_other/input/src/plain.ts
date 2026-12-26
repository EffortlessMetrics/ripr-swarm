export function isPlain(payload: any): boolean {
  return Object.prototype.toString.call(payload) === "[object Object]";
}
