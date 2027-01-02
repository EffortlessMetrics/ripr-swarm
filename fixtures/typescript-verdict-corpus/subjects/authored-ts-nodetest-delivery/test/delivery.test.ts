import { test } from "node:test";
import assert from "node:assert/strict";
import { deliveryFee } from "../src/delivery.ts";

test("delivery fee", () => {
  const fee = deliveryFee(3);
  assert.strictEqual(fee, 2);
});
