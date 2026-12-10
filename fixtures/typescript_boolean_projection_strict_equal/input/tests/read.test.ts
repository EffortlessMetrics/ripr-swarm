import assert from "node:assert";
import test from "node:test";
import { read } from "../src/read.ts";

test("read returns a positive value", () => {
  assert.strictEqual(read({ a: 1 }, "a") > 0, true);
});
