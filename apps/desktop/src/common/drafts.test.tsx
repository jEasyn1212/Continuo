import { useState } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { DraftGuard, useDraft, useLeave } from "./drafts";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
afterEach(cleanup);

function Editor({ id }: { id: string }) {
  const [text, setText] = useState("");
  useDraft(text !== "", `「${id}」`);
  return (
    <textarea
      aria-label={id}
      value={text}
      onChange={(event) => setText(event.target.value)}
    />
  );
}
function Page() {
  const leave = useLeave();
  const [id, setId] = useState("护栏");
  return (
    <>
      <button onClick={() => void leave().then((go) => go && setId("编目"))}>
        下一条
      </button>
      <Editor key={id} id={id} />
    </>
  );
}
const open = () =>
  render(
    <DraftGuard>
      <Page />
    </DraftGuard>,
  );
const click = (name: string) =>
  act(async () => fireEvent.click(screen.getByRole("button", { name })));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const closing = () => {
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
};

test("Without a draft nothing is asked", async () => {
  open();
  expect(closing()).toBe(false);
  await click("下一条");
  expect(screen.getByLabelText("编目")).toBeTruthy();
});

test("A draft is named and kept until the person gives it up", async () => {
  open();
  type("护栏", "还没写完");
  expect(closing()).toBe(true);
  await click("下一条");
  const dialog = screen.getByRole("alertdialog");
  expect(dialog.textContent).toContain("「护栏」");
  // The safe answer has the focus, and Escape means the same.
  expect(document.activeElement?.textContent).toBe("继续编辑");
  await act(async () =>
    fireEvent(dialog, new Event("cancel", { cancelable: true })),
  );
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(screen.getByLabelText<HTMLTextAreaElement>("护栏").value).toBe(
    "还没写完",
  );

  await click("下一条");
  await click("放弃修改");
  expect(screen.getByLabelText<HTMLTextAreaElement>("编目").value).toBe("");
  expect(closing()).toBe(false);
});

test("A saved draft no longer asks", async () => {
  open();
  type("护栏", "x");
  type("护栏", "");
  expect(closing()).toBe(false);
  await click("下一条");
  expect(screen.queryByRole("alertdialog")).toBeNull();
});

test("The App hears how many drafts there are, and nothing about them", async () => {
  invoke.mockClear();
  const { unmount } = open();
  const told = () =>
    invoke.mock.calls.map(([command, args]) => [command, args]);
  await act(async () => {});
  expect(told()).toEqual([["drafts", { count: 0 }]]);
  await act(async () => type("护栏", "还没"));
  await act(async () => type("护栏", "还没写完"));
  expect(told().slice(1)).toEqual([["drafts", { count: 1 }]]);
  await act(async () => type("护栏", ""));
  expect(told().slice(2)).toEqual([["drafts", { count: 0 }]]);
  await act(async () => type("护栏", "又写"));
  await act(async () => unmount());
  expect(told().at(-1)).toEqual(["drafts", { count: 0 }]);
});

test("An editor can ask about its own draft and leave the others alone", async () => {
  function Own({ id }: { id: string }) {
    const [text, setText] = useState("");
    const ask = useDraft(text !== "", `「${id}」`);
    return (
      <>
        <input
          aria-label={id}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        <button onClick={() => void ask().then((go) => go && setText(""))}>
          放下{id}
        </button>
      </>
    );
  }
  render(
    <DraftGuard>
      <Own id="说明" />
      <Own id="脚本" />
    </DraftGuard>,
  );
  const value = (label: string) =>
    screen.getByLabelText<HTMLInputElement>(label).value;
  type("说明", "一");
  await click("放下脚本");
  expect(screen.queryByRole("alertdialog")).toBeNull();
  type("脚本", "二");
  await click("放下脚本");
  const asked = screen.getByRole("alertdialog").textContent;
  expect(asked).toContain("「脚本」");
  expect(asked).not.toContain("「说明」");
  await click("继续编辑");
  expect([value("说明"), value("脚本")]).toEqual(["一", "二"]);
  await click("放下脚本");
  await click("放弃修改");
  expect([value("说明"), value("脚本")]).toEqual(["一", ""]);
  expect(closing()).toBe(true);
});
