//! `expect(() => f(-1)).toThrow()` for a change that decides whether `f(-1)`
//! throws (#21437). Each credited row passes on one version only and each kept
//! row on both, in Vitest.

use super::Row;

pub(super) const CREDITED: &[Row] = &[
    Row {
        name: "plain",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "new throws",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"-1"#,
        new: r#"0"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "class",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow(RangeError);
});
"#,
    },
    Row {
        name: "base class",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow(Error);
});
"#,
    },
    Row {
        name: "message part",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow("negative");
});
"#,
    },
    Row {
        name: "toThrowError",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrowError("age");
});
"#,
    },
    Row {
        name: "block callback",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => {
    f(-1);
  }).toThrow();
});
"#,
    },
    Row {
        name: "function callback",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(function () {
    f(-1);
  }).toThrow();
});
"#,
    },
    Row {
        name: "assert.throws",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  assert.throws(() => f(-1));
});
"#,
    },
    Row {
        name: "helper throws",
        source: r#"const fail = (m: string): never => {
  throw new Error(m);
};
export const f = (n: number): number => (n < @@ ? fail("low") : n);
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "own class",
        source: r#"export class Bad extends Error {}
export const f = (n: number): number => {
  if (n < @@) throw new Bad("x");
  return n;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { Bad, f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow(Bad);
});
"#,
    },
    Row {
        name: "through a caller",
        source: r#"const check = (n: number): void => {
  if (n < @@) throw new Error("low");
};
export const f = (n: number): number => {
  check(n);
  return n;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "exact value beside",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
  expect(f(4)).toBe(5);
});
"#,
    },
    Row {
        name: "returned or thrown",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(5)).toBe(5);
});
"#,
    },
    Row {
        name: "awaited",
        source: r#"export async function f(x: number): Promise<number> {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", async () => {
  expect(await f(5)).toBe(5);
});
"#,
    },
    Row {
        name: "resolves",
        source: r#"export async function f(x: number): Promise<number> {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", async () => {
  await expect(f(5)).resolves.toBe(5);
});
"#,
    },
    Row {
        name: "new throws no more",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(5)).toBe(5);
});
"#,
    },
];
pub(super) const KEPT: &[Row] = &[
    Row {
        name: "away",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-5)).toThrow();
});
"#,
    },
    Row {
        name: "not thrown",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(5)).not.toThrow();
});
"#,
    },
    Row {
        name: "another throw takes over",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new Error("low");
  if (n < 0) throw new Error("negative");
  return n;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "caught inside",
        source: r#"export const f = (n: number): number => {
  try {
    if (n < @@) throw new Error("low");
    return 1;
  } catch {
    return 1;
  }
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(-1)).toBe(1);
  expect(() => { f(-1); throw new Error("x"); }).toThrow();
});
"#,
    },
    Row {
        name: "test throws itself",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => {
    if (f(3) === 4) throw new Error("own");
    f(-1);
  }).toThrow();
});
"#,
    },
    Row {
        name: "null read afterwards",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new Error("low");
  const o: any = n < 0 ? null : { a: 1 };
  return o.a;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "async owner",
        source: r#"export const f = async (n: number): Promise<number> => {
  if (n < @@) throw new Error("low");
  return n;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => {
    f(-1).catch(() => 0);
    throw new Error("x");
  }).toThrow();
});
"#,
    },
    Row {
        name: "finally wins",
        source: r#"export const f = (n: number): number => {
  try {
    if (n < @@) throw new Error("low");
    return 1;
  } finally {
    // eslint-disable-next-line
    return 1;
  }
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(-1)).toBe(1);
  expect(() => { f(-1); (null as any).x; }).toThrow();
});
"#,
    },
    Row {
        name: "skipped",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test.skip("case", () => {
  expect(() => f(-1)).toThrow();
});
test("o", () => {
  expect(f(3)).toBe(4);
});
"#,
    },
    Row {
        name: "fails",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"-1"#,
        new: r#"0"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test.fails("case", () => {
  expect(() => f(5)).toThrow();
});
"#,
    },
    Row {
        name: "other error same class",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("a");
  return "x".repeat(n).length;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(-1)).toThrow(RangeError);
});
"#,
    },
    Row {
        name: "own matcher",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
const check = (_: unknown) => ({ toThrow() {} });
test("case", () => {
  check(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "own expect",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, it, test, vi } from "vitest";
import { f } from "./m";
const expect = (_: unknown) => ({ toThrow() {} });
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "own assert",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import node from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
const assert = { throws: (_: unknown) => {} };
test("case", () => {
  assert.throws(() => f(-1));
});
"#,
    },
    Row {
        name: "mocked",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
vi.mock("./m", () => ({ f: () => { throw new Error("x"); } }));
test("case", () => {
  expect(() => f(-1)).toThrow();
});
"#,
    },
    Row {
        name: "called outside",
        source: r#"export const f = (n: number): number => {
  if (n < @@) throw new RangeError("negative age");
  return n + 1;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  let hit = 0;
  expect(() => {
    hit += 1;
    throw new Error("t" + hit);
  }).toThrow();
  expect(f(1)).toBe(2);
});
"#,
    },
    Row {
        name: "caller catches",
        source: r#"const check = (n: number): void => {
  if (n < @@) throw new Error("low");
};
export const f = (n: number): number => {
  try {
    check(n);
  } catch {
    return 0;
  }
  return 0;
};
"#,
        old: r#"0"#,
        new: r#"-1"#,
        test: r#"import assert from "node:assert";
import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(-1)).toBe(0);
  expect(() => { f(-1); throw 1; }).toThrow();
});
"#,
    },
    Row {
        name: "away",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(4)).toBe(4);
});
"#,
    },
    Row {
        name: "caught outside",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  try {
    expect(f(5)).toBe(5);
  } catch {
    expect(f(1)).toBe(1);
  }
});
"#,
    },
    Row {
        name: "never awaited",
        source: r#"export async function f(x: number): Promise<number> {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  void f(5).catch(() => {});
  expect(typeof f(4)).toBe("object");
});
"#,
    },
    Row {
        name: "fallback in the test",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  const safe = (n: number) => {
    try {
      return f(n);
    } catch {
      return n;
    }
  };
  expect(safe(5)).toBe(5);
});
"#,
    },
    Row {
        name: "both throw",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(6)).toThrow();
});
"#,
    },
    Row {
        name: "text",
        source: r#"export function f(x: number): number {
  if (x @@ 5) throw new Error("big");
  return x;
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(() => f(5)).toBeDefined();
});
"#,
    },
];
