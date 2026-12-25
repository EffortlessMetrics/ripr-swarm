export interface Page {
  size: number;
  wide: boolean;
}

export function layout(size: number, log: string[]): Page {
  const page: Page = { size: size + 1, wide: false };
  if (size > 50) {}
  return page;
}
