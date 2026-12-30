//! Tests that make an object of a changed class on a line of its own, or share
//! one between tests (#21435). In Vitest each kept row passes on both
//! versions. In each credited row the plain check does too, and something else
//! in the file notices the edit.

use super::Row;

const SOURCE: &str = r#"export class A {
  n: number;
  log: number[] = [];
  constructor(n: number) {
    this.n = n;
  }
  bump(): void {
    this.n += 1;
  }
  m(k: number): number {
    return this.n + k * @@;
  }
  add(k: number): this {
    this.log.push(this.m(k));
    return this;
  }
  check(k: number): void {
    if (this.m(k) > 20) throw new Error("big " + this.m(k));
  }
}
"#;

const STATIC: &str = r#"export class A {
  n: number;
  log: number[] = [];
  constructor(n: number) {
    this.n = n;
  }
  bump(): void {
    this.n += 1;
  }
  m(k: number): number {
    return this.n + k * @@;
  }
  static make(n: number): A {
    return new A(n);
  }
  add(k: number): this {
    this.log.push(this.m(k));
    return this;
  }
  check(k: number): void {
    if (this.m(k) > 20) throw new Error("big " + this.m(k));
  }
}
"#;

pub(super) const CREDITED: &[Row] = &[
    Row {
        name: "aftereach",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
afterEach(() => {
  expect(a.m(1)).toBe(7);
});
"#,
    },
    Row {
        name: "afterall",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
afterAll(() => {
  if (a.m(1) !== 7) throw new Error("no");
});
"#,
    },
    Row {
        name: "helper check",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
const check = (x: number) => expect(x).toBe(7);
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  check(a.m(1));
});
"#,
    },
    Row {
        name: "helper in same",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
const check = (x: A) => expect(x.m(1)).toBe(7);
test("t", () => {
  const a = new A(2);
  expect(a.m(0)).toBe(2);
  check(a);
});
"#,
    },
    Row {
        name: "throw if",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
test("t", () => {
  const a = new A(2);
  expect(a.m(0)).toBe(2);
  if (a.m(1) !== 7) throw new Error("no");
});
"#,
    },
    Row {
        name: "other name",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
const verify = expect;
test("t", () => {
  const a = new A(2);
  expect(a.m(0)).toBe(2);
  verify(a.m(1)).toBe(7);
});
"#,
    },
    Row {
        name: "assert",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
import assert from "node:assert";
test("t", () => {
  const a = new A(2);
  expect(a.m(0)).toBe(2);
  assert.equal(a.m(1), 7);
});
"#,
    },
    Row {
        name: "via log",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  a.add(1);
  expect(a.log).toEqual([7]);
});
"#,
    },
    Row {
        name: "expected local",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  const r = a.m(1);
  expect(7).toBe(r);
});
"#,
    },
    Row {
        name: "loop of expects",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  for (const [k, w] of [[1, 7]]) {
    expect(a.m(k)).toBe(w);
  }
});
"#,
    },
    Row {
        name: "test.each",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test.each([[1, 7]])("u %i", (k, w) => {
  expect(a.m(k)).toBe(w);
});
"#,
    },
    Row {
        name: "outer let copy",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let kept = 0;
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  kept = a.m(1);
});
test("v", () => {
  expect(kept).toBe(7);
});
"#,
    },
    Row {
        name: "outer array",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
const kept: number[] = [];
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  kept.push(a.m(1));
});
test("v", () => {
  expect(kept).toEqual([7]);
});
"#,
    },
    Row {
        name: "nested suite",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
describe("d", () => {
  beforeEach(() => {
    a.bump();
  });
  test("u", () => {
    expect(a.m(1)).toBe(8);
  });
});
"#,
    },
    Row {
        name: "hook check",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
beforeEach(() => {
  if (a.m(1) !== 7) throw new Error("no");
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
"#,
    },
    Row {
        name: "done",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => new Promise<void>((ok, no) => (a.m(1) === 7 ? ok() : no(new Error("no")))));
"#,
    },
    Row {
        name: "var",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
var a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  expect(a.m(1)).toBe(7);
});
"#,
    },
    Row {
        name: "try rethrow",
        source: SOURCE,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  try {
    if (a.m(1) !== 7) throw new Error("no");
  } finally {
    a.bump();
  }
});
"#,
    },
];

pub(super) const KEPT: &[Row] = &[
    Row {
        name: "own line",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
test("t", () => {
  const a = new A(2);
  expect(a.m(0)).toBe(2);
});
"#,
    },
    Row {
        name: "other method beside",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(2);
});
test("t", () => {
  expect(a.m(0)).toBe(2);
});
test("u", () => {
  a.bump();
  expect(a.n).toBe(3);
});
"#,
    },
    Row {
        name: "static maker",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
test("t", () => {
  const a = A.make(2);
  expect(a.m(0)).toBe(2);
});
"#,
    },
    Row {
        name: "taken apart",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
test("t", () => {
  const a = new A(2);
  const { n } = a;
  expect(n).toBe(2);
  expect(a.m(0)).toBe(2);
});
"#,
    },
    Row {
        name: "input before the check",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
test("t", () => {
  const k = 0;
  const a = new A(2);
  expect(a.m(k)).toBe(2);
});
"#,
    },
    Row {
        name: "statement after",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
test("t", () => {
  const a = new A(2);
  expect(a.m(0)).toBe(2);
  a.bump();
  expect(a.n).toBe(3);
});
"#,
    },
    Row {
        name: "nested suites",
        source: STATIC,
        old: "5",
        new: "6",
        test: r#"import { afterAll, afterEach, beforeEach, describe, expect, test } from "vitest";
import { A } from "./m";
describe("d", () => {
  let a: A;
  beforeEach(() => {
    a = new A(2);
  });
  test("t", () => {
    expect(a.m(0)).toBe(2);
  });
  describe("e", () => {
    test("u", () => {
      expect(a.log).toEqual([]);
    });
  });
});
"#,
    },
];
