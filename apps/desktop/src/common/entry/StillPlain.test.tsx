import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { StillPlain } from "./StillPlain";

afterEach(cleanup);
const STILL =
  "历史里的明文仍然看得到，这台电脑和私有仓库的 Git 历史里都有。Continuo 的备份里也还有，满 30 天清掉，交接时留的备份不会自动删；本机清单里记着正在用的和能撤回的版本。这两处只有这个账户能读。agent 的文件里照旧是明文，它们要读。";
const said = (text: string, done?: boolean) => {
  cleanup();
  return render(<StillPlain text={text} done={done} />).container.textContent!;
};

test("Where the plain text still is comes as a list, and what goes at once apart from it", () => {
  const cleared = `${STILL}库工作目录里的原文和等你决定的那份，加密成功后马上清掉`;
  expect(said(cleared)).toContain("加密成功后马上清掉");
  expect(screen.getAllByRole("listitem")).toHaveLength(4);
  expect(said(cleared, true)).toContain("已经清掉了");
});

test("What could not be cleared is never said to be gone", () => {
  const text = said(
    `${STILL}库工作目录里的原文或者等你决定的那份，这次没清掉：还有别的改动在等你决定，决定以后才没有`,
    true,
  );
  expect(text).toContain(
    "这次没清掉：还有别的改动在等你决定，决定以后才没有。",
  );
  expect(text).not.toContain("已经清掉");
});

test("Other words of the service are shown whole, sentence by sentence", () => {
  const other = `${STILL}还有别的地方。`;
  expect(said(other)).toBe(other);
  expect(screen.getAllByRole("listitem")).toHaveLength(5);
});
