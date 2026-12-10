import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("shows the capped label", () => {
  render(<Badge n={7} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});
