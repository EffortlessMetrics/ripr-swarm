import assert from "node:assert";
import { test } from "node:test";
import { score } from "../src/m";

test("score is positive", () => {
  assert.strictEqual(score(1) > 0, true);
});
