export function Undef({ n }: { n: number }) {
  const undefined = n;
  return <span>{undefined ? 9 + "+" : "10+"}</span>;
}

const FLAG = true;
export function Early({ n }: { n: number }) {
  if (FLAG) return <b>{"9" + "+"}</b>;
  return <span>{n > 9 ? "10+" : String(n)}</span>;
}

export function Code({ n }: { n: string }) {
  return <span>{n === "10" ? 9 + "+" : "10+"}</span>;
}

export function Join({ n }: { n: number }) {
  return <><span>10+{" items"}</span><span>9{"+"}</span></>;
}

export function Named({ n }: { n: number }) {
  return <><span id="verb">Save</span><span id="when">now</span><button aria-labelledby="verb when">Continue</button></>;
}

export function Hidden({ n }: { n: number }) {
  return <button><span aria-hidden="true">Go on</span><span>Save</span> <span>now</span></button>;
}
