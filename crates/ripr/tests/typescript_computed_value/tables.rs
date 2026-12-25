//! A changed constant that a tested function reads (#21439). Each credited row
//! passes on one version only and each kept row on both, in Vitest.
use super::Row;

pub(super) const CREDITED: &[Row] = &[
    Row {
        name: "entry",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(2);
});
"#,
    },
    Row {
        name: "new value",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(3);
});
"#,
    },
    Row {
        name: "own line",
        source: r#"const PRICES: Record<string, number> = {
  a: 1,
  b: @@,
};
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(2);
});
"#,
    },
    Row {
        name: "limit",
        source: r#"const LIMIT = @@;
export const f = (n: number): boolean => n >= LIMIT;
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(2)).toBe(true);
});
"#,
    },
    Row {
        name: "list",
        source: r#"const KINDS = ["a", @@];
export const f = (s: string): boolean => KINDS.includes(s);
"#,
        old: r#""b""#,
        new: r#""c""#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(true);
});
"#,
    },
    Row {
        name: "two steps",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
const g = (k: string) => PRICES[k] ?? 0;
export const f = (k: string): number => g(k) * 2;
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(4);
});
"#,
    },
    Row {
        name: "throws at the limit",
        source: r#"const LIMIT = @@;
export const f = (n: number): number => {
  if (n > LIMIT) throw new Error("too many");
  return n;
};
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(3)).toThrow("too many");
});
"#,
    },
    Row {
        name: "as const",
        source: r#"const PRICES = { a: 1, b: @@ } as const;
export const f = (k: "a" | "b"): number => PRICES[k];
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(2);
});
"#,
    },
];
pub(super) const KEPT: &[Row] = &[
    Row {
        name: "other entry",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("a")).toBe(1);
});
"#,
    },
    Row {
        name: "no entry",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("z")).toBe(0);
});
"#,
    },
    Row {
        name: "written before use",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
PRICES.b = 9;
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "written in the reader",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  PRICES[k] = 7;
  return PRICES[k];
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(7);
});
"#,
    },
    Row {
        name: "assigned over",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
Object.assign(PRICES, { b: 9 });
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "let set later",
        source: r#"let PRICES: Record<string, number> = { a: 1, b: @@ };
export const set = (): void => {
  PRICES = { b: 9 };
};
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f, set } from "./m";
test("case", () => {
  set();
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "exported and written",
        source: r#"export const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f, PRICES } from "./m";
test("case", () => {
  PRICES.b = 9;
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "handed out",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export const all = () => PRICES;
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { all, f } from "./m";
test("case", () => {
  all().b = 9;
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "later key wins",
        source: r#"const PRICES: Record<string, number> = { b: @@, ["b" as string]: 9 };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "spread over",
        source: r#"const over = { b: 9 };
const PRICES: Record<string, number> = { b: @@, ...over };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "list same length",
        source: r#"const KINDS = ["a", @@];
export const f = (): number => KINDS.length;
"#,
        old: r#""b""#,
        new: r#""c""#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f()).toBe(2);
});
"#,
    },
    Row {
        name: "list pushed",
        source: r#"const KINDS = ["a", @@];
KINDS.pop();
export const f = (): string => KINDS.join();
"#,
        old: r#""b""#,
        new: r#""c""#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f()).toBe("a");
});
"#,
    },
    Row {
        name: "shadowed",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  const PRICES: Record<string, number> = { b: 5 };
  return PRICES[k] ?? 0;
}
export const g = () => PRICES;
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(5);
});
"#,
    },
    Row {
        name: "env",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
const pick = () => (typeof process === "undefined" ? 1 : 0);
export const f = (k: string): number => (pick() ? PRICES[k] : 4);
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(4);
});
"#,
    },
    Row {
        name: "limit away",
        source: r#"const LIMIT = @@;
export const f = (n: number): boolean => n >= LIMIT;
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(9)).toBe(true);
});
"#,
    },
    Row {
        name: "mocked",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
vi.mock("./m", () => ({ f: () => 2 }));
test("case", () => {
  expect(f("b")).toBe(2);
});
"#,
    },
    Row {
        name: "alias written",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
const q = PRICES;
q.b = 9;
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(9);
});
"#,
    },
    Row {
        name: "changed by a loop",
        source: r#"const PRICES: Record<string, number> = { a: 1, b: @@ };
for (const k of Object.keys(PRICES)) PRICES[k] = 9;
export function f(k: string): number {
  return PRICES[k] ?? 0;
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("b")).toBe(9);
});
"#,
    },
];
