import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { effectWords } from "./EffectGroups";
import { Effects } from "./changes";
afterEach(cleanup);

it("每项影响都能核对。相同说明、同名文件和不认识的种类也保留原文", () => {
  const effects = [
    "dynamic_command",
    "executable_bit",
    "executable_content",
    "external_reference",
    "tool_permission",
    "mcp_connection",
    "secret_destination",
    "remote_change",
    "takeover",
    "deletion",
    "layout_change",
    "repository_revert",
    "visibility_expansion",
    "new_operation",
  ].map((kind, i) => ({
    kind,
    entry: "entry-" + i,
    path: "files/" + i,
    detail:
      kind === "new_operation" ? "完全保留原文，落点、布局、接管" : "说明 " + i,
  }));
  effects.push({ ...effects[0] });
  const { container } = render(<Effects effects={effects} />);
  for (const label of [
    /会运行的东西.*6 项/,
    /网址和密钥.*3 项/,
    /会换掉或删掉的文件.*5 项/,
    /其他.*1 项/,
  ]) {
    const b = screen.getByRole("button", { name: label });
    expect(b.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(b);
    expect(
      document
        .getElementById(b.getAttribute("aria-controls")!)
        ?.hasAttribute("hidden"),
    ).toBe(true);
    fireEvent.click(b);
  }
  expect(container.querySelectorAll("[data-effect]")).toHaveLength(
    effects.length,
  );
  for (const { kind, entry, path, detail } of effects) {
    const row = container.querySelector(`[data-effect="${kind}"]`);
    expect(row?.closest("li")?.textContent).toContain(path);
    for (const word of [entry, detail])
      expect(row?.textContent).toContain(word);
  }
  expect(container.textContent).toContain("new_operation");
});
it("已知说明用配置和交接，原文里的条目名不替换", () => {
  const { container } = render(
    <Effects
      effects={[
        {
          kind: "layout_change",
          detail: "落点里切换布局，接管「布局」的凭据去向，私有仓",
        },
      ]}
    />,
  );
  expect(container.textContent).toContain(
    "配置里切换这台电脑用哪一套，交接「布局」的密钥给谁，私有仓库",
  );
});
it("无风险的计划按普通文字列出改过的文件", () => {
  render(
    <Effects
      effects={[]}
      files={[
        { path: "a.md", change: "modify" },
        { path: "b.md", change: "unchanged" },
      ]}
    />,
  );
  const button = screen.getByRole("button", { name: /普通文字.*1 项/ });
  expect(button.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(button);
  expect(screen.getByText("a.md")).toBeTruthy();
  expect(screen.queryByText("b.md")).toBeNull();
});

it("旧标签按当前种类名显示，新说明、路径和引号里的内容保持原样", () => {
  const names =
    "「落点」 ~/接管/布局.md https://example.invalid/私有仓地址 `凭据去向`";
  const old = "落点、接管、凭据去向、布局、私有仓地址";
  const current = "配置、交接、密钥给谁、这台电脑用哪一套、私有仓库地址";
  for (const labels of [old, current])
    expect(effectWords(labels + " " + names)).toBe(current + " " + names);
  expect(effectWords("直接读着知识库文件夹")).toBe("直接读着知识库文件夹");
});
