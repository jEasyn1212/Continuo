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
import { App } from "../shell/App";
import type { Lab } from "./lab.testing";

// Every step starts real processes and Git; a busy machine takes several times as long. While
// writing a test, `CONTINUO_TEST_WAIT=15000` tells sooner what is missing.
export const LONG = {
  timeout: Number(process.env.CONTINUO_TEST_WAIT ?? 90_000),
};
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
/** Types into a field; `change` gets what is in it. */
export async function fill(
  label: string | RegExp,
  change: string | ((old: string) => string),
  where?: HTMLElement,
) {
  const field = await (where ? within(where) : screen).findByLabelText<
    HTMLInputElement | HTMLTextAreaElement
  >(label, { selector: "input, textarea, select" }, LONG);
  const value = typeof change === "string" ? change : change(field.value);
  await act(async () => fireEvent.change(field, { target: { value } }));
}
/** Opens the 「⋯」 of what is shown and takes an item of it. */
export async function menu(item: RegExp) {
  await screen.findAllByRole("button", { name: "更多" }, LONG);
  await act(async () =>
    fireEvent.click(screen.getAllByRole("button", { name: "更多" }).at(-1)!),
  );
  // Some wait for the entry to be read.
  const found = await waitFor(() => {
    const one = screen.getByRole<HTMLButtonElement>("menuitem", { name: item });
    expect(one.disabled, page()).toBe(false);
    return one;
  }, LONG);
  await act(async () => fireEvent.click(found));
}
/**
 * Answers what the page shows before the confirmation outside the page. The dialog that asked for
 * it may still be open below.
 */
export async function answer(name: "去确认" | "取消") {
  const button = await waitFor(() => {
    const asked = document.querySelector<HTMLElement>(".asking dialog");
    expect(asked, page()).toBeTruthy();
    return within(asked!).getByRole("button", { name });
  }, LONG);
  await act(async () => fireEvent.click(button));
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
/** Text that several elements make up together, like a line of a difference. */
export const holds = (text: string, where?: HTMLElement) =>
  waitFor(() => expect(where?.textContent ?? page()).toContain(text), LONG);

/** The App at an address, as after a click that led there. */
export function open(at: string) {
  cleanup();
  history.replaceState(null, "", `/#/${at}`);
  render(<App />);
}
/**
 * The App in a browser, over the real bridge, at an address. The first address carries the
 * one-time key, so the page is opened after the connection stands.
 */
export async function browse(lab: Lab, permissions: object, at: string) {
  cleanup();
  sessionStorage.clear();
  await lab.open(permissions);
  render(<App />);
  await screen.findByRole("navigation", { name: "主导航" }, LONG);
  await act(async () => window.location.assign(`#/${at}`));
}
/** Opens the thing on 待处理 whose row says this. */
export async function pick(row: RegExp) {
  const found = await waitFor(() => {
    const [one] = [
      ...document.querySelectorAll<HTMLElement>(".todo-list a"),
    ].filter((a) => row.test(a.textContent!));
    expect(one, `${row}\n${page()}`).toBeTruthy();
    return one;
  }, LONG);
  await act(async () => fireEvent.click(found));
  return region("这一件");
}
/** Nothing of these files changed. */
export function same(lab: Lab, before: Record<string, string>) {
  for (const [file, text] of Object.entries(before))
    expect(lab.read(file), file).toBe(text);
}
