import { test } from "vitest";
import * as assert from "node:assert/strict";
import { guard } from "../src/m";

test("t", () => {
  assert.throws(() => guard("x"), { message: "no" });
});
