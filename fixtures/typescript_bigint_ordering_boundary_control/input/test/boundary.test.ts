import { pickOrdering } from "../src/boundary";

test("bigint argument at an ordering boundary discriminates", () => {
  expect(pickOrdering(4n)).toBe("a");
});
