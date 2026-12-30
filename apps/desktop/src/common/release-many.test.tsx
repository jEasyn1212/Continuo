import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { type ComponentProps } from "react";
import { type Releasable, ReleaseMany as Many } from "./ReleaseMany";
import { type LocalProgram, usePrograms } from "./ReleaseProgram";

vi.mock("./agents", () => ({
  useNames: () => (_kind: string, id: string) => id,
  useTitle: () => (id: string) => id,
}));
vi.mock("./connection", () => ({
  useConnection: () => ({ can: () => "ready" }),
}));
afterEach(cleanup);
const ReleaseMany = (props: Omit<ComponentProps<typeof Many>, "programs">) => (
  <Many {...props} programs={usePrograms()} />
);

const ROW = {
  ...{ target: "codex", entry: "press", with: ["codex/work"] },
  ...{ ids: ["press-token"], to: "https://press.invalid/mcp" },
  writes: ["放在请求头 Authorization；密钥写进 ~/.codex/config.toml"],
  ...{ only_read: [] as string[], beside: [] as string[] },
  message: "这台电脑上没有放行它的记录",
};
type Row = typeof ROW & { program?: LocalProgram };
const NPX: LocalProgram = {
  ...{ command: "npx", args: ["-y", "@paper/press"], warnings: [] },
  ...{ candidates: ["/opt/homebrew/bin/npx"], needs_choice: false },
  ...{ selected: "/opt/homebrew/bin/npx", fixed: false, error: null },
};
/** Everything a row says, each as something else. */
const CHANGES: Partial<Row>[] = [
  { ids: ["other-token"] },
  { ids: ["press-token", "other-token"] },
  { with: [] },
  { with: ["codex/work", "codex/spare"] },
  { only_read: ["codex/work"] },
  { beside: ["Hermes（它读的 ~/.hermes/config.yaml 经链接指到这里）"] },
  { to: "https://other.invalid/mcp" },
  { writes: ["放在请求头 X-Token；密钥写进 ~/.codex/config.toml"] },
  { message: "以前放行过。后来布局变了" },
  { program: NPX },
  { program: { ...NPX, args: ["-y", "@paper/other"] } },
  { program: { ...NPX, selected: "/usr/local/bin/npx" } },
];
const KINDS: [string, boolean, (row: Row) => Releasable][] = [
  ["never released", false, (row) => ({ first: [{ ...row, before: false }] })],
  ["released before", true, (row) => ({ first: [{ ...row, before: true }] })],
  ["lapsed", true, (row) => ({ again: [{ ...row, new_value: null }] })],
];

test.each(KINDS)(
  "A row that says something else is not ticked any more: %s",
  (_, ticked, list) => {
    for (const change of CHANGES) {
      const show = (row: Row) => (
        <ReleaseMany
          list={list(row)}
          busy={false}
          release={() => {}}
          alone={() => {}}
        />
      );
      const box = () => screen.getByRole<HTMLInputElement>("checkbox");
      const { rerender, unmount } = render(show(ROW));
      expect(box().checked).toBe(ticked);
      if (!ticked) act(() => void fireEvent.click(box()));
      rerender(show({ ...ROW }));
      expect(box().checked).toBe(true);

      rerender(show({ ...ROW, ...change }));
      expect(box().checked, JSON.stringify(change)).toBe(false);
      // Looked at again, it can be ticked, and stays so.
      act(() => void fireEvent.click(box()));
      rerender(show({ ...ROW, ...change }));
      expect(box().checked).toBe(true);
      // Neither does what it said at first bring the first tick back.
      rerender(show(ROW));
      expect(box().checked).toBe(false);
      unmount();
    }
  },
);

test("A place that was released and taken back is not ticked by what was chosen before", () => {
  const show = (list: Releasable) => (
    <ReleaseMany list={list} busy={false} release={() => {}} alone={() => {}} />
  );
  const box = () => screen.getByRole<HTMLInputElement>("checkbox");
  const listed = { first: [{ ...ROW, before: false }] };
  const { rerender } = render(show(listed));
  act(() => void fireEvent.click(box()));
  // Not read again yet is not gone.
  rerender(show({}));
  rerender(show(listed));
  expect(box().checked).toBe(true);
  rerender(show({ again: [], first: [] }));
  rerender(show(listed));
  expect(box().checked).toBe(false);
});
