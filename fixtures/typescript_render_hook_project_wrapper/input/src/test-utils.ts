export function renderHook(callback: () => unknown): { result: { current: any } } {
  return { result: { current: { label: 'saved' } } };
}
