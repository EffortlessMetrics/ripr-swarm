export function Price({ cents }: { cents: number }) {
  return <span data-testid="price">{(cents / 1000).toFixed(2)}</span>;
}
