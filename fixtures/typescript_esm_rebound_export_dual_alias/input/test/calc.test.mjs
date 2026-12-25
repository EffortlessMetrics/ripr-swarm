import test from "node:test";
import assert from "node:assert";
import { price } from "../lib/calc.mjs";
test("price", () => {
  assert.strictEqual(price(2), 6);
});