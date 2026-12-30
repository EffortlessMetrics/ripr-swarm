export class MatchExpression {
  constructor(private input: unknown, private handlers: string[] = []) {}

  with(...args: string[]): MatchExpression {
    const patterns: string[] = [args[0]];
    patterns.push(...args.slice(1, args.length + 1));
    return new MatchExpression(this.input, [...this.handlers, args[args.length - 1]]);
  }

  exhaustive(): string {
    return this.handlers[0] ?? 'none';
  }
}

export function match(input: unknown): MatchExpression {
  return new MatchExpression(input);
}
