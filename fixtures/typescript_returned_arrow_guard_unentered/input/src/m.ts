export function setOf() {
  return {
    match: (value: Set<number>) => {
      if (value.size === 0) {
        return { matched: false };
      }
      return { matched: false };
    },
  };
}
