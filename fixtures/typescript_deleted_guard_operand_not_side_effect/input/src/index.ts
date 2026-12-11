export function record(...args: unknown[]) {
  return {
    match: (value: unknown) => {
      if (
        value === null ||
        typeof value !== 'object'
      ) {
        return { matched: false };
      }
      if (args.length === 0) {
        throw new Error('not enough arguments');
      }
      return { matched: Object.keys(value).length > 0 };
    },
  };
}
