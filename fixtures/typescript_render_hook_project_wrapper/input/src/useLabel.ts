export function useLabel(done: boolean) {
  return { label: done ? 'saved' : 'draft', count: 1 };
}
