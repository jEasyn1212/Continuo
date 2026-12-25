import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { DiffView } from "./DiffView";

afterEach(cleanup);
const shown = (...lines: string[]) => {
  render(<DiffView diff={lines.join("\n") + "\n"} />);
  return [...screen.getByLabelText("文件差异").children].map(
    (line) => line.textContent,
  );
};

test("What a change takes away stands above what it adds, one run at a time", () => {
  expect(
    shown(
      ...["--- a", "+++ b", "@@ -1,5 +1,5 @@", " same", "+one", "-two"],
      ...["+three", "-four", " same", "+five", "@@ -9 +9 @@", "+six", "-seven"],
    ),
  ).toEqual(
    ["⋯", " same", "-two", "-four", "+one", "+three", " same"].concat([
      ...["+five", "⋯", "-seven", "+six"],
    ]),
  );
});

test("The note about a missing last line break stays with its line", () => {
  const note = "\\ No newline at end of file";
  expect(shown("@@ -1 +1 @@", "+new", note, "-old", note)).toEqual([
    ...["⋯", "-old", note, "+new", note],
  ]);
});
