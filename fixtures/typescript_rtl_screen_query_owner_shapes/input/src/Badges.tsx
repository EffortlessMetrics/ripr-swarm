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

const label = (n: number) => (n > 5 ? "9" + "+" : String(n));
export function Helper({ n }: { n: number }) {
  return <span>{n > 9 ? "10+" : label(n)}</span>;
}

export function Entity({ n }: { n: number }) {
  return <button aria-label="Save&#32;now">Continue</button>;
}

const MAX = "9" + "+";
export const Nested = ({ n }: { n: number }) => n > 9 ? <b>{MAX}</b> : [n].map(() => {
  return <span>10+</span>;
});
