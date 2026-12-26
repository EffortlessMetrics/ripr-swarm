export function run(p: Promise<number>, onErr: (e: unknown) => string) {
  return p
    .then(() => undefined)
    .catch((e) => onErr(e));
}
