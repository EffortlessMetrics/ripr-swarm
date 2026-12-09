jest.mock("../scripts/cli", () => ({}));
jest.mock("../runner", () => ({ run: jest.fn() }));

test("loading the mocked script runs nothing", () => {
  require("../scripts/cli");
  expect(require("../runner").run).not.toHaveBeenCalled();
});
