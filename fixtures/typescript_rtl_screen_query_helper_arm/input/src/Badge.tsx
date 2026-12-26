import { label } from "./label";

export function Badge({ n }: { n: number }) {
  return <span>{n > 9 ? "10+" : label(n)}</span>;
}
