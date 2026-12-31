// 外壳：换页、前进后退、没保存就离开、快捷键、待处理的数字。
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DraftGuard, useDraft } from "../common";
import { App } from "./App";
import { Fake, no } from "./fake.testing";
import { MAIN } from "./pages";
import { parse, Router, to, useGoAfter, useRoute } from "./route";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

let fake: Fake;
beforeEach(() => {
  fake = new Fake();
  invoke.mockImplementation(fake.invoke);
  localStorage.clear();
  history.replaceState(null, "", "/");
});
afterEach(cleanup);

const nav = () => screen.findByRole("navigation", { name: "主导航" });
const press = (key: string, more: object = {}) =>
  act(async () => void fireEvent.keyDown(window, { key, ...more }));
const click = (element: HTMLElement) =>
  act(async () => void fireEvent.click(element));
const back = () =>
  act(async () => {
    history.back();
    await new Promise((r) => setTimeout(r, 30));
  });

it("地址和页面互相对得上，认不出的回到待处理", () => {
  expect(to("skills", "a/b", "文 件")).toBe(
    "#/skills/a%2Fb/%E6%96%87%20%E4%BB%B6",
  );
  expect(parse(to("skills", "a/b", "文 件"))).toEqual({
    page: "skills",
    path: ["a/b", "文 件"],
  });
  expect(parse("")).toEqual({ page: "todo", path: [] });
  expect(parse("#/nowhere/x")).toEqual({ page: "todo", path: [] });
  expect(parse("#/todo/%zz")).toEqual({ page: "todo", path: ["%zz"] });
});

it("侧栏 7 个入口，数字都是读来的", async () => {
  fake.sync.conflicts = ["notes/rules"];
  render(<App />);
  const side = within(await nav());
  await side.findByLabelText("1 件");
  expect(MAIN.map((page) => side.getByTitle(page.title).textContent)).toEqual([
    "待处理1",
    "提示词4",
    "技能0",
    "MCP 连接0",
    "Agent4",
    "同步等你选",
    "设置",
  ]);
});

it("读不到的时候不写数字，也不写成 0", async () => {
  fake.answers["library.list"] = () => no("internal_error");
  fake.answers["sync.held"] = () => no("internal_error");
  render(<App />);
  const side = within(await nav());
  await side.findByText("没读全");
  expect(side.getByTitle("提示词").textContent).toBe("提示词");
  await press("k", { metaKey: true });
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "周" } });
  screen.getByText("内容没读出来，现在只找得到页面。");
  expect(screen.queryByText(/没有找到/)).toBeNull();
});

it("点侧栏、按 ⌘ 加数字都能换页，后退回得去，窗口标题跟着变", async () => {
  render(<App />);
  const side = within(await nav());
  await click(side.getByTitle("技能"));
  expect(location.hash).toBe("#/skills");
  expect(document.title).toBe("技能 · Continuo");
  await press("7", { metaKey: true });
  expect(location.hash).toBe("#/settings");
  await back();
  expect(location.hash).toBe("#/skills");
  expect(side.getByTitle("技能").getAttribute("aria-current")).toBe("page");
});

it("⌘K 找得到条目、配置和设置，回车打开", async () => {
  render(<App />);
  const side = within(await nav());
  await waitFor(() =>
    expect(side.getByTitle("提示词").textContent).toBe("提示词4"),
  );
  await press("k", { metaKey: true });
  const box = await screen.findByRole("combobox", { name: "找任何东西" });
  // 没输入时先列配置和待处理的。
  expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual([
    "Claude Code · 工作",
    "Claude Code · 个人",
    "Codex · 默认",
    "Codex · 工作",
  ]);
  await act(
    async () => void fireEvent.change(box, { target: { value: "周报" } }),
  );
  expect(screen.getAllByRole("option")).toHaveLength(1);
  await act(async () => void fireEvent.keyDown(box, { key: "Enter" }));
  expect(location.hash).toBe("#/prompts/weekly");
  expect(screen.queryByRole("combobox")).toBeNull();
});

it("没有库时只有「开始」", async () => {
  fake.answers["sync.status"] = () => no("not_found");
  render(<App />);
  await screen.findByRole("button", { name: /从这台电脑开始/ });
  expect(screen.queryByRole("navigation")).toBeNull();
  await click(screen.getByRole("button", { name: /从私有仓库恢复/ }));
  expect(location.hash).toBe("#/start/restore");
  await back();
  await screen.findByRole("button", { name: /从这台电脑开始/ });
});

it("深浅色在设置里换，记在这台电脑上", async () => {
  render(<App />);
  await click(within(await nav()).getByTitle("设置"));
  await click(screen.getByRole("radio", { name: "深色" }));
  expect(document.documentElement.dataset.theme).toBe("dark");
  expect(localStorage.getItem("continuo.theme")).toBe("dark");
});

/** 一个只有草稿的小页面，专看「没保存就离开」。 */
let saved: () => void;
function Draft() {
  const { page, path } = useRoute();
  const goAfter = useGoAfter();
  const [dirty, setDirty] = useState(false);
  useDraft(dirty, "「规矩」");
  return (
    <>
      <p>{[page, ...path].join("/")}</p>
      <a href={to("skills")}>技能</a>
      <button onClick={() => setDirty(true)}>改</button>
      <a href={to("settings")}>去设置</a>
      <button onClick={() => void goAfter(to("agents"))}>存好了</button>
      <button
        onClick={async () => {
          setDirty(false);
          await new Promise<void>((done) => (saved = done));
          void goAfter(to("agents"));
        }}
      >
        存一会儿
      </button>
    </>
  );
}
async function draft() {
  render(
    <DraftGuard>
      <Router>
        <Draft />
      </Router>
    </DraftGuard>,
  );
  await click(screen.getByText("技能"));
  await click(screen.getByText("改"));
}
const answer = (name: string) => click(screen.getByRole("button", { name }));

it("有没保存的内容，点链接先问；选继续编辑就留在原地", async () => {
  history.replaceState(null, "", "#/prompts");
  await draft();
  await act(async () => void fireEvent.click(document.body));
  await click(screen.getByText("技能"));
  expect(screen.queryByRole("alertdialog")).toBeNull(); // 还是这一页，不用问
  location.hash = "#/skills";
  await back();
  screen.getByRole("alertdialog", { name: "放弃没保存的修改？" });
  await answer("继续编辑");
  await waitFor(() => expect(location.hash).toBe("#/skills"));
  screen.getByText("skills");
  // 再退一次，这次放弃。
  await back();
  await answer("放弃修改");
  screen.getByText("prompts");
  expect(location.hash).toBe("#/prompts");
});

it("存的时候人已经去了别处，存好也不拽回来", async () => {
  await draft();
  await answer("存一会儿");
  await click(screen.getByText("技能"));
  await click(screen.getByText("去设置"));
  await act(async () => saved());
  screen.getByText("settings");
  // 还在原来那一页的，照常带过去。
  await answer("存一会儿");
  await act(async () => saved());
  screen.getByText("agents");
});
it("刚存好的那一次换页不再问", async () => {
  await draft();
  await answer("存好了");
  expect(screen.queryByRole("alertdialog")).toBeNull();
  screen.getByText("agents");
});
