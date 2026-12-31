// 提示词、技能页的用例共用的手脚：打开一页、点、写、等影响算好。假后端在 `shell/fake.testing.ts`。
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { expect } from "vitest";
import { App } from "../../shell/App";

/** 打开一条，等它的正文读到。 */
export async function openEntry(at: string) {
  history.replaceState(null, "", `#/${at}`);
  render(<App />);
  // 名字下面那句「给谁用」出来了，这一条就读到了。
  await waitFor(() => expect(document.querySelector(".who")).not.toBeNull());
}
export const button = (name: string | RegExp) =>
  screen.getByRole("button", { name }) as HTMLButtonElement;
export const click = (element: HTMLElement) =>
  act(async () => void fireEvent.click(element));
export const type = (label: string, value: string) =>
  act(
    async () =>
      void fireEvent.change(
        screen.getByLabelText(label, { selector: "input, textarea" }),
        { target: { value } },
      ),
  );
/** 按钮能点了：影响算好了。 */
export const ready = (name: string | RegExp) =>
  waitFor(() => expect(button(name).disabled).toBe(false), { timeout: 3000 });
/** 这一条自己的「⋯」里的一项。 */
export async function menu(item: RegExp) {
  await click(screen.getAllByRole("button", { name: "更多" }).at(-1)!);
  await click(screen.getByRole("menuitem", { name: item }));
}
export const items = (list: string) =>
  within(screen.getByRole("list", { name: list }))
    .getAllByRole("listitem")
    .map((li) => li.textContent);
export const page = () => document.body.textContent!;
