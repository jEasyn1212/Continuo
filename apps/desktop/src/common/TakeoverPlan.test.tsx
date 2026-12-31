import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import {
  TakeoverPlan,
  type TakeoverPreview,
  type PlanFile,
} from "./TakeoverPlan";

afterEach(cleanup);
it("交接文件插槽逐条传递后端的变更，保留配置、差异、截断和替换信息", () => {
  const resources: TakeoverPreview["resources"] = [
    "~/dir",
    "~/dir/a",
    "~/dir/b",
    "~/gone",
  ].map((path, i) => ({
    path,
    targets: i === 0 ? [] : ["one", "two"],
    before_sha256: i < 2 ? null : "before",
    after_sha256: i === 3 ? null : "after",
    diff: i === 0 ? undefined : "-old\n+new",
    truncated: i === 1,
    imported_duplicates_removed: i === 2 ? 1 : 0,
    legacy_blocks_replaced: [],
  }));
  const plan: TakeoverPreview = {
    ready: true,
    plan: "sample",
    targets: [],
    blockers: [],
    effects: [],
    resources,
    links: [],
    legacy_entries: [],
    manual_steps: [],
    reload_required: [],
    unverified_native_capabilities: [],
  };
  const renderFiles = vi.fn((files: PlanFile[]) =>
    files.map((f) => <p key={f.path}>{f.path}</p>),
  );
  render(
    <TakeoverPlan
      handover
      plan={plan}
      skip={{ agents: [], set: vi.fn() }}
      retry={null}
      renderFiles={renderFiles}
    />,
  );
  const files = renderFiles.mock.calls[0][0];
  expect(files).toHaveLength(resources.length);
  resources.forEach((resource, i) => {
    expect(files[i]).toMatchObject(resource);
    screen.getByText(resource.path);
  });
  expect(files.map((f) => f.change)).toEqual([
    "create",
    "create",
    "modify",
    "remove",
  ]);
  expect(files[2].note).toBe("1 处已经收进来的原文");
});
