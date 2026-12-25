//! A change inside a class, settled by a test that makes an object of it
//! (#21435, #21436). Each credited row passes on one version only and each kept
//! row on both, in Vitest.

use super::Row;

pub(super) const CREDITED: &[Row] = &[
    Row {
        name: "new in place",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(100).can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "const first",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "new value",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "beforeEach",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(100);
});
test("case", () => {
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "in a suite",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
describe("A", () => {
  let a: A;
  beforeEach(() => {
    a = new A(100);
  });
  it("takes", () => {
    expect(a.can(100)).toBe(true);
  });
  it("other", () => {
    expect(a.can(1)).toBe(true);
  });
});
"#,
    },
    Row {
        name: "state read back",
        source: r#"export class A {
  count = 0;

  add(k: number): void {
    this.count += k > @@ ? k : 0;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const c = new A();
  c.add(1);
  expect(c.count).toBe(1);
});
"#,
    },
    Row {
        name: "after a check",
        source: r#"export class A {
  count = 0;

  add(k: number): void {
    this.count += k > @@ ? k : 0;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const c = new A();
  expect(c.count).toBe(0);
  c.add(1);
  c.add(2);
  expect(c.count).toBe(3);
});
"#,
    },
    Row {
        name: "private field",
        source: r#"export class A {
  #n = 0;
  add(k: number): this {
    if (k > @@) this.#n += k;
    return this;
  }
  get total(): number {
    return this.#n;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const c = new A();
  c.add(1);
  expect(c.total).toBe(1);
});
"#,
    },
    Row {
        name: "stack",
        source: r#"export class A {
  private items: number[] = [];
  constructor(private readonly max = 2) {}
  push(n: number): boolean {
    if (this.items.length @@ this.max) return false;
    this.items.push(n);
    return true;
  }
  size(): number {
    return this.items.length;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const s = new A(1);
  s.push(1);
  s.push(2);
  expect(s.size()).toBe(1);
});
"#,
    },
    Row {
        name: "throws",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    if (amount @@ this.balance) throw new Error("too much");
    return true;
  }
}
"#,
        old: r#">"#,
        new: r#">="#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(5);
  expect(a.can(5)).toBe(true);
});
"#,
    },
    Row {
        name: "throws asserted",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    if (amount @@ this.balance) throw new Error("too much");
    return true;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(5);
  expect(() => a.can(5)).toThrow("too much");
});
"#,
    },
    Row {
        name: "helper method",
        source: r#"export class A {
  constructor(private n: number) {}
  private big(): boolean {
    return this.n > @@;
  }
  label(): string {
    return this.big() ? "big" : "small";
  }
}
"#,
        old: r#"5"#,
        new: r#"6"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(6).label()).toBe("big");
});
"#,
    },
    Row {
        name: "constructor",
        source: r#"export class A {
  readonly n: number;
  constructor(n: number) {
    this.n = Math.max(n, @@);
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(-3).n).toBe(0);
});
"#,
    },
    Row {
        name: "namespace",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import * as m from "./m";
test("case", () => {
  expect(new m.A(100).can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "record field",
        source: r#"export class A {
  private seen: Record<string, number> = {};
  hit(k: string): number {
    this.seen[k] = (this.seen[k] ?? 0) + @@;
    return this.seen[k];
  }
}
"#,
        old: r#"1"#,
        new: r#"2"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A();
  a.hit("x");
  expect(a.hit("x")).toBe(2);
});
"#,
    },
    Row {
        name: "undo",
        source: r#"export class A {
  private log: string[] = [];
  do(s: string): void {
    this.log.push(s);
  }
  undo(): string | undefined {
    return this.log.length > @@ ? this.log.pop() : undefined;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A();
  a.do("x");
  expect(a.undo()).toBe("x");
});
"#,
    },
];
pub(super) const KEPT: &[Row] = &[
    Row {
        name: "away",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(100).can(50)).toBe(true);
});
"#,
    },
    Row {
        name: "state away",
        source: r#"export class A {
  count = 0;

  add(k: number): void {
    this.count += k > @@ ? k : 0;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const c = new A();
  c.add(5);
  expect(c.count).toBe(5);
});
"#,
    },
    Row {
        name: "zero times",
        source: r#"export class A {
  constructor(private q: number) {}
  fee(): number {
    return this.q * @@;
  }
}
"#,
        old: r#"2"#,
        new: r#"3"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(0).fee()).toBe(0);
});
"#,
    },
    Row {
        name: "changed in between",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  a.balance = 200;
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "changed by a method",
        source: r#"export class A {
  constructor(public balance: number) {}

  top(): void {
    this.balance += 50;
  }

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  a.top();
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "hook then change",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(100);
});
beforeEach(() => {
  a.balance = 300;
});
test("case", () => {
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "inner hook",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(100);
});
describe("rich", () => {
  beforeEach(() => {
    a = new A(500);
  });
  test("case", () => {
    expect(a.can(100)).toBe(true);
  });
});
"#,
    },
    Row {
        name: "hook below the test",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(100);
});
test("case", () => {
  expect(a.can(100)).toBe(true);
});
beforeEach(() => {
  a = new A(900);
});
"#,
    },
    Row {
        name: "hook in a helper",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
const rich = () => beforeEach(() => {
  a = new A(900);
});
beforeEach(() => {
  a = new A(100);
});
rich();
test("case", () => {
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "hook in an if",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(100);
});
if (typeof a! === "undefined") {
  beforeEach(() => {
    a = new A(900);
  });
}
test("case", () => {
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "const made by a call",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeEach(() => {
  a = new A(100);
});
const done = (() => {
  beforeEach(() => {
    a = new A(900);
  });
  return 1;
})();
test("case", () => {
  expect(done).toBe(1);
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "shared by tests",
        source: r#"export class A {
  count = 0;

  add(k: number): void {
    this.count += k > @@ ? k : 0;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
const c = new A();
test("first", () => {
  c.add(5);
  expect(c.count).toBe(5);
});
test("case", () => {
  c.count = 1;
  c.add(3);
  expect(c.count).toBe(4);
});
"#,
    },
    Row {
        name: "beforeAll only",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let a: A;
beforeAll(() => {
  a = new A(100);
});
test("rich", () => {
  a.balance = 300;
  expect(a.balance).toBe(300);
});
test("case", () => {
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "spied method",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  vi.spyOn(a, "can").mockReturnValue(true);
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "method replaced",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  a.can = () => true;
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "prototype replaced",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  A.prototype.can = () => true;
  expect(new A(100).can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "object assign",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = Object.assign(new A(100), { balance: 300 });
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "handed to a helper",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
const enrich = (a: A) => {
  a.balance = 400;
  return a;
};
test("case", () => {
  const a = new A(100);
  enrich(a);
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "subclass",
        source: r#"class Base {
  extra(): number {
    return 1;
  }
}
export class A extends Base {
  constructor(private n: number) {
    super();
  }
  can(k: number): boolean {
    return this.n + this.extra() @@ k;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(100).can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "subclass in the test",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
class Rich extends A {
  can(): boolean {
    return true;
  }
}
test("case", () => {
  expect(new Rich(100).can()).toBe(true);
});
"#,
    },
    Row {
        name: "same name elsewhere",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./other";
test("case", () => {
  expect(new A(100).can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "setter",
        source: r#"export class A {
  private v = 0;
  set n(k: number) {
    this.v = k > @@ ? 1 : 1;
  }
  get n(): number {
    return this.v;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A();
  a.n = 1;
  expect(a.n).toBe(1);
});
"#,
    },
    Row {
        name: "own answer in constructor",
        source: r#"export class A {
  constructor(n: number) {
    if (n > @@) return { n: 5 } as any;
    return { n: 5 } as any;
  }
  n = 0;
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(1).n).toBe(5);
});
"#,
    },
    Row {
        name: "two instances",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  const b = new A(300);
  expect(b.can(100)).toBe(true);
  expect(typeof a).toBe("object");
});
"#,
    },
    Row {
        name: "alias changed",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  const b = a;
  b.balance = 300;
  expect(a.can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "static state",
        source: r#"let extra = 0;
export class A {
  constructor(public balance: number) {
    extra += 1;
  }
  can(k: number): boolean {
    return this.balance + extra @@ k;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  expect(new A(100).can(100)).toBe(true);
});
"#,
    },
    Row {
        name: "late callback",
        source: r#"export class A {
  count = 0;

  add(k: number): void {
    this.count += k > @@ ? k : 0;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const c = new A();
  setTimeout(() => c.add(1), 0);
  expect(c.count).toBe(0);
});
"#,
    },
    Row {
        name: "skipped",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test.skip("case", () => {
  expect(new A(100).can(100)).toBe(true);
});
test("o", () => {
  expect(new A(100).can(1)).toBe(true);
});
"#,
    },
    Row {
        name: "try around",
        source: r#"export class A {
  constructor(public balance: number) {}

  can(amount: number): boolean {
    return this.balance @@ amount;
  }
}
"#,
        old: r#">="#,
        new: r#">"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
test("case", () => {
  const a = new A(100);
  try {
    expect(a.can(100)).toBe(true);
  } catch {
    // may differ
  }
  expect(a.balance).toBe(100);
});
"#,
    },
    Row {
        name: "hook clears",
        source: r#"export class A {
  count = 0;

  add(k: number): void {
    this.count += k > @@ ? k : 0;
  }
}
"#,
        old: r#"0"#,
        new: r#"1"#,
        test: r#"import { beforeEach, beforeAll, afterEach, describe, expect, it, test, vi } from "vitest";
import { A } from "./m";
let c = new A();
beforeEach(() => {
  c = new A();
  c.add(9);
});
test("case", () => {
  c.count = 0;
  expect(c.count).toBe(0);
});
"#,
    },
];
