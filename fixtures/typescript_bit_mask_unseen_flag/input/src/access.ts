const WRITE = 2;
const ADMIN = 4;

export function canWrite(mask: number): boolean {
  return (mask & ADMIN) !== 0;
}
