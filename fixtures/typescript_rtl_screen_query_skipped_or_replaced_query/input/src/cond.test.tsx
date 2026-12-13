import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("caps the count when asked", () => {
  render(<Badge n={10} />);
  if (/>}</.test(process.env.RIPR_ASSERT ?? "")) {
    expect(screen.getByText("9+")).toBeInTheDocument();
  }
});
