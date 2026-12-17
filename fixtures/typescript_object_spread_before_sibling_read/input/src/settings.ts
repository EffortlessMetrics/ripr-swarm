const defaults = { mode: "slow" };

export function settings(n: number) {
  return { ...defaults, retries: n };
}
