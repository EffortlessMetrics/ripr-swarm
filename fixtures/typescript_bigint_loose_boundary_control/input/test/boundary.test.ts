import { pickLoose } from "../src/boundary";

test("bigint argument at a loose equality boundary discriminates", () => {
  expect(pickLoose(4n)).toBe("a");
});
