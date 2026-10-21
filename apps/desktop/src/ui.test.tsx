import React from "react";
import { afterEach, expect, test } from "vitest";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { HelpTip } from "./ui";
afterEach(cleanup);
test("Auxiliary help is absent until requested, described to keyboard users and dismissed with Escape", () => {
  render(
    <HelpTip label="安装状态">
      已安装包括 agent 原有内容，Continuo 管理表示已纳入管理。
    </HelpTip>,
  );
  expect(screen.queryByRole("tooltip")).toBeNull();
  const trigger = screen.getByRole("button", { name: "安装状态说明" });
  fireEvent.focus(trigger);
  const tip = screen.getByRole("tooltip");
  expect(trigger.getAttribute("aria-describedby")).toBe(tip.id);
  expect(tip.textContent).toContain("agent 原有内容");
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("tooltip")).toBeNull();
});
test("Help can be read on hover and touch, and hovering the popup retains it", async () => {
  render(<HelpTip label="项目引用">源码留在原位置。</HelpTip>);
  const trigger = screen.getByRole("button", { name: "项目引用说明" });
  fireEvent.mouseEnter(trigger);
  const tip = screen.getByRole("tooltip");
  fireEvent.mouseLeave(trigger);
  fireEvent.mouseEnter(tip);
  await new Promise((resolve) => setTimeout(resolve, 180));
  expect(screen.getByRole("tooltip")).toBe(tip);
  fireEvent.mouseLeave(tip);
  await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  fireEvent.click(trigger);
  expect(screen.getByRole("tooltip").textContent).toBe("源码留在原位置。");
  fireEvent.pointerDown(document.body);
  expect(screen.queryByRole("tooltip")).toBeNull();
});
