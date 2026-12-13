import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("caps the count", () => {
  render(<Badge n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});
