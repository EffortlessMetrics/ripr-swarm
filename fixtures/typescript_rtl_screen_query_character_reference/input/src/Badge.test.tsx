import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("names the save button", () => {
  render(<Badge n={10} />);
  expect(screen.getByRole("button", { name: "Save now" })).toBeInTheDocument();
});
