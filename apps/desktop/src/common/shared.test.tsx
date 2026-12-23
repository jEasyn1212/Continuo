// What the pages share: paths, unknown effects, reads that wait their turn, landing names.
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { ServiceError } from "../api";
import { effectName, patient, PathText, place, shorten } from ".";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const LONG =
  "/Users/paper/.config/continuo/backups/takeover-0123456789abcdef/files/instructions.md";

test("A path starts at ~, and a long one keeps where it starts and what it is", () => {
  expect(place("/Users/paper/.claude/CLAUDE.md")).toBe("~/.claude/CLAUDE.md");
  expect(place("/home/paper")).toBe("~");
  expect(place("/Users/paper2x/a")).toBe("~/a");
  expect(place("/opt/Users/paper/a")).toBe("/opt/Users/paper/a");
  expect(shorten("~/.claude/CLAUDE.md")).toBe("~/.claude/CLAUDE.md");
  const brief = shorten(place(LONG));
  expect(brief).toBe("~/.config/…/files/instructions.md");
  // One endless name still fits, and is cut by characters, not by halves of them.
  const name = shorten(`~/${"🦊".repeat(200)}.md`);
  expect([...name].length).toBeLessThanOrEqual(56);
  expect(name).toMatch(/^~\/🦊+…🦊+\.md$/u);
});

test("The whole path shows on hover and on a click; a short one is only text", () => {
  render(<PathText path={LONG} />);
  const path = screen.getByRole("button");
  expect(path.title).toBe(LONG);
  expect(path.textContent).toContain("…");
  fireEvent.click(path);
  expect(path.textContent).toBe(place(LONG));
  expect(path.getAttribute("aria-expanded")).toBe("true");
  cleanup();
  render(<PathText path="/Users/paper/a\u202e.md" />);
  expect(screen.queryByRole("button")).toBeNull();
  cleanup();
  render(<PathText path={LONG} still />);
  expect(screen.queryByRole("button")).toBeNull();
});

test("An effect this version does not know is still named", () => {
  expect(effectName("layout_change")).not.toBe("未知影响");
  expect(effectName("something_new")).toBe("未知影响");
});

test("Only busy is asked again, and not for ever", async () => {
  vi.useFakeTimers();
  const fails = (code: string) =>
    vi.fn(() => Promise.reject(new ServiceError(code, "", {})));
  const other = fails("blocked");
  await expect(patient(other)).rejects.toThrow();
  expect(other).toHaveBeenCalledTimes(1);
  const busy = fails("busy");
  const end = expect(patient(busy)).rejects.toMatchObject({ code: "busy" });
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  await end;
  expect(busy).toHaveBeenCalledTimes(41);
});
