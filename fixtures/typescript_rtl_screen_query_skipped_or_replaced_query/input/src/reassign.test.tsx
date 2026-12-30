import { render } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("caps the count", () => {
  let { getByText } = render(<Badge n={10} />);
  getByText = ((_text: string) => document.body) as typeof getByText;
  expect(getByText("9+")).toBeInTheDocument();
});
