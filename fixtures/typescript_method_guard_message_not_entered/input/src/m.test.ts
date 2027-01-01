import { expect, test } from "vitest";
import { Gate } from "./m";

test("t", () => {
  expect(() => new Gate().run("x")).toThrow(/^no$/);
});
