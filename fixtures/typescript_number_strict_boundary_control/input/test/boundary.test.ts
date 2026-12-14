import { pickStrictNumber } from "../src/boundary";

test("number argument at a strict numeric boundary discriminates", () => {
  expect(pickStrictNumber(4)).toBe("a");
});
