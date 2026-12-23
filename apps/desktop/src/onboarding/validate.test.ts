import { expect, test } from "vitest";
import { deviceProblem, isId, pathProblem, remoteProblem } from "./validate";

test.each(["~/continuo", "/Users/paper/continuo", "~/资料/库", "~/a b"])(
  "%s is a place",
  (value) => expect(pathProblem(value)).toBeNull(),
);
test.each([
  ["", "请填位置"],
  ["continuo", "以 / 或 ~/ 开头"],
  ["~", "以 / 或 ~/ 开头"],
  ["~/", "新文件夹"],
  ["/", "新文件夹"],
  ["~/a/../b", ".."],
  ["~/a\u200bb", "看不见"],
  ["~/.continuo", "旧版"],
  ["~/.continuo/v2", "旧版"],
])("%j is not a place", (value, why) =>
  expect(pathProblem(value)).toContain(why),
);

test("Names follow the rule of the service", () => {
  for (const id of ["mac", "studio-mac-2", "a".repeat(64)])
    expect(isId(id)).toBe(true);
  for (const id of ["", "Mac", "2mac", "mac-", "a--b", "a_b", "a".repeat(65)])
    expect(isId(id)).toBe(false);
  expect(deviceProblem("My Mac")).toContain("studio-mac");
});

test.each([
  "git@github.com:me/home.git",
  "https://github.com/me/home",
  "ssh://git@github.com/me/home.git",
  "/tmp/origin.git",
])("%s is a repository", (value) => expect(remoteProblem(value)).toBeNull());
test.each([
  ["", "请填"],
  ["https://me:token@github.com/me/home", "不要带"],
  ["https://token@github.com/me/home", "不要带"],
  ["https://gitlab.com/me/home", "GitHub"],
  ["git@github.com:me", "GitHub"],
  ["git@github.com:me/a b", "空格"],
])("%j is not a repository", (value, why) =>
  expect(remoteProblem(value)).toContain(why),
);
