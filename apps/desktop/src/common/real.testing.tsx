// The App against the real service: `invoke` reaches the real CLI in a temporary HOME, and the
// CLI's terminal stands in for the native dialog.
import {
  act,
  cleanup,
  configure,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { expect, vi } from "vitest";
import { App } from "../App";
import { App as Shell } from "../shell/App";
import type { Lab } from "./lab.testing";

// Every step starts real processes and Git; a busy machine takes several times as long.
export const LONG = { timeout: 90_000 };
// What the page says tells more than its markup.
configure({
  getElementError: (message) => new Error(`${message}\n${page()}`),
});
vi.setConfig({ testTimeout: 400_000, hookTimeout: 300_000 });

export const region = (name: string | RegExp, where?: HTMLElement) =>
  (where ? within(where) : screen).findByRole("region", { name }, LONG);
/** Waits until it can be pressed: it is not while the page reads again. */
export async function click(name: string | RegExp, where?: HTMLElement) {
  const button = await waitFor(() => {
    const found = (where ? within(where) : screen).getByRole<HTMLButtonElement>(
      "button",
      { name },
    );
    expect(found.disabled, `${name}\n${page()}`).toBe(false);
    return found;
  }, LONG);
  await act(async () => fireEvent.click(button));
}
/** Answers the page's own dialog, which leads to the confirmation outside the page. */
export async function answer(name: "去确认" | "取消") {
  await click(name, await screen.findByRole("dialog", {}, LONG));
}
export const choose = async (
  role: "radio" | "checkbox",
  name: RegExp,
  which?: number,
) => {
  const box =
    which === undefined
      ? await screen.findByRole(role, { name }, LONG)
      : (await screen.findAllByRole(role, { name }, LONG))[which];
  await act(async () => fireEvent.click(box));
};
export const says = (text: string | RegExp) =>
  screen.findByText(text, {}, LONG);
export const page = () => document.body.textContent!;

/** The new interface at an address, as after a click that led there. */
export function open(at: string) {
  cleanup();
  history.replaceState(null, "", `/#/${at}`);
  render(<Shell />);
}
export async function machine() {
  cleanup();
  render(<App />);
  await click("本机应用");
  await screen.findByRole("heading", { level: 1, name: "本机应用" }, LONG);
}
/** Nothing of these files changed. */
export function same(lab: Lab, before: Record<string, string>) {
  for (const [file, text] of Object.entries(before))
    expect(lab.read(file), file).toBe(text);
}
