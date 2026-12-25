import { test } from "vitest";
import * as assert from "node:assert/strict";
import { Gate } from "../src/m";

test("t", () => {
  assert.throws(() => new Gate().run("x"), { message: "no" });
});
