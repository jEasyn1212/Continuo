import { useState } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { DraftGuard, useDraft, useLeave } from "./drafts";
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
