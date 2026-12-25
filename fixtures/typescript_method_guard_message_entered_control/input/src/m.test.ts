import { expect, test } from "vitest";
import { Gate } from "./m";

test("t", () => {
  expect(() => new Gate().run("constructor")).toThrow(/^no$/);
});
