export function enqueue(queue: string[], id: number): string[] {
  queue.push("sent " + id);
  return queue;
}
