import { expect, test } from "vitest";
import { compare } from "./compare";

const lines = (...text: string[]) => text.join("\n");

test("What is the same around a difference stays out of it", () => {
  expect(compare(lines("a", "b", "c", "d"), lines("a", "x", "c", "d"))).toEqual(
    [{ same: ["a"] }, { local: ["b"], remote: ["x"] }, { same: ["c", "d"] }],
  );
  expect(compare("a", "a")).toEqual([{ same: ["a"] }]);
});

test("Lines only one side has do not move the ones after them", () => {
  expect(
    compare(lines("a", "b", "c", "e"), lines("a", "new", "b", "c", "d", "e")),
  ).toEqual([
    { same: ["a"] },
    { local: [], remote: ["new"] },
    { same: ["b", "c"] },
    { local: [], remote: ["d"] },
    { same: ["e"] },
  ]);
  // A repeated line is not counted twice.
  expect(compare(lines("a", "a"), "a")).toEqual([
    { same: ["a"] },
    { local: ["a"], remote: [] },
  ]);
});

test("Every line of both sides is there, also where the texts are too long to search", () => {
  const long = (mark: string) => [
    "top",
    ...Array.from({ length: 2100 }, (_, n) => `${mark}${n}`),
    "end",
  ];
  const blocks = compare(long("x").join("\n"), long("y").join("\n"));
  expect(blocks.map((b) => ("same" in b ? b.same.length : -1))).toEqual([
    1, -1, 1,
  ]);
  for (const side of ["local", "remote"] as const)
    expect(blocks.flatMap((b) => ("same" in b ? b.same : b[side]))).toEqual(
      long(side === "local" ? "x" : "y"),
    );
});
