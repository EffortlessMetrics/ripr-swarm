import { it, expect } from "@effect/vitest";
import { Effect, Layer } from "effect";
import { value } from "../src/value";
it.layer(Layer.fail('setup'))("suite", (it) => {
  it.effect("value", () => Effect.gen(function* () {
    expect(yield* value()).toBe(41);
  }));
});
