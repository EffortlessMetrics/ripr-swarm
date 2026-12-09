jest.mock("../runner", () => ({ run: jest.fn() }));

test("does not watch with --updateSnapshot", () => {
  process.argv = ["node", "script", "--updateSnapshot"];
  require("../scripts/cli");
  expect(require("../runner").run).toHaveBeenCalledWith(["--updateSnapshot"]);
});
