export function joinWords(words: string[], joiner?: string): string {
  return words.join(joiner ?? "_");
}
