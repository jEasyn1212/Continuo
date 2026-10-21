import { DirectoryPicker } from "./DirectoryPicker";
import { remoteExecution, executionLabel } from "./api";
import { useState } from "react";
import { call } from "./api";
import { Tabs } from "./ui";
import { useDiscardConfirmation } from "./useDiscardConfirmation";

type Project = {
  id: string;
  name: string;
  kind: string;
  remote: string | null;
};
type Candidate = {
  path: string;
  name: string;
  match: string;
  verified_remote: boolean;
};
type ClonePreview = {
  plan_digest: string;
  workspace_revision: string;
  binding_revision: string;
  destination: string;
  project: Project;
};
export function ProjectSetup({
  workspaceId,
  project,
  initialPath,
  expectedRevision,
  expectedMappingRevision,
  networkAllowed,
  onComplete,
  onCancel,
  onBusyChange,
}: {
  workspaceId: string;
  project: Project;
  initialPath: string;
  expectedRevision: string;
  expectedMappingRevision: string;
  networkAllowed: boolean;
  onComplete: (inspection: unknown) => void;
  onCancel: () => void;
  onBusyChange: (busy: boolean) => void;
}) {
  const [mode, setMode] = useState("existing");
  const [source, setSource] = useState(initialPath),
    [root, setRoot] = useState(""),
    [parent, setParent] = useState("");
  const [directoryName, setDirectoryName] = useState(
    project.remote
      ?.split("/")
      .at(-1)
      ?.replace(/\.git$/, "") || project.name,
  );
  const [candidates, setCandidates] = useState<Candidate[] | null>(null),
    [truncated, setTruncated] = useState(false);
  const [preview, setPreview] = useState<ClonePreview | null>(null),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const { confirm, confirmation } = useDiscardConfirmation();
  async function act(action: () => Promise<void>) {
    setBusy(true);
    onBusyChange(true);
    setError("");
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      onBusyChange(false);
    }
  }
  async function choose(
    purpose: "source" | "search" | "clone",
    setter: (path: string) => void,
  ) {
    if (remoteExecution()) {
      setError(`请填写 ${executionLabel()} 上的绝对路径。`);
      return;
    }
    await act(async () => {
      const result = await call<{ cancelled: boolean; path?: string }>(
        "workspace.choose_directory",
        { purpose },
      );
      if (!result.cancelled && result.path) {
        setter(result.path);
        setPreview(null);
        if (purpose === "search") setCandidates(null);
      }
    });
  }
  async function bind(path: string) {
    const result = await call("workspace.map_project", {
      id: workspaceId,
      project_id: project.id,
      expected_revision: expectedRevision,
      expected_mapping_revision: expectedMappingRevision,
      path,
    });
    onComplete(result);
  }
  return (
    <div className="project-setup">
      {confirmation}
      <Tabs
        label="准备项目源码"
        value={mode}
        disabled={busy}
        onChange={setMode}
        items={[
          { value: "existing", label: "已有源码" },
          { value: "search", label: "查找源码" },
          ...(project.kind !== "local"
            ? [{ value: "clone", label: "获取源码" }]
            : []),
        ]}
      />
      {error && (
        <p role="alert" className="notice error">
          {error}
        </p>
      )}
      {mode === "existing" && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void act(() => bind(source));
          }}
        >
          <fieldset disabled={busy} className="project-setup-fields">
            <label>
              本机项目目录
              <input
                required
                value={source}
                onChange={(e) => setSource(e.target.value)}
                placeholder="已有源码目录的绝对路径"
              />
            </label>
            <div className="actions">
              {remoteExecution() ? (
                <DirectoryPicker
                  value={source}
                  onSelect={(path) => {
                    setSource(path);
                    setPreview(null);
                  }}
                  disabled={busy}
                />
              ) : (
                <button
                  type="button"
                  onClick={() => void choose("source", setSource)}
                >
                  选择目录…
                </button>
              )}
              <button className="primary" disabled={!source.trim()}>
                保存本机位置
              </button>
            </div>
          </fieldset>
        </form>
      )}
      {mode === "search" && (
        <div>
          <fieldset disabled={busy} className="project-setup-fields">
            <label>
              查找范围
              <input
                value={root}
                onChange={(e) => {
                  setRoot(e.target.value);
                  setCandidates(null);
                }}
                placeholder="例如 /Users/you/Projects"
              />
            </label>
            <div className="actions">
              {remoteExecution() ? (
                <DirectoryPicker
                  value={root}
                  onSelect={(path) => {
                    setRoot(path);
                    setCandidates(null);
                  }}
                  disabled={busy}
                />
              ) : (
                <button
                  type="button"
                  onClick={() => void choose("search", setRoot)}
                >
                  选择查找目录…
                </button>
              )}
              <button
                type="button"
                className="primary"
                disabled={!root.trim()}
                onClick={() =>
                  void act(async () => {
                    const result = await call<{
                      candidates: Candidate[];
                      truncated: boolean;
                    }>("workspace.find_projects", {
                      id: workspaceId,
                      project_id: project.id,
                      root,
                      max_depth: 3,
                    });
                    setCandidates(result.candidates);
                    setTruncated(result.truncated);
                  })
                }
              >
                查找匹配仓库
              </button>
            </div>
          </fieldset>
          <p className="help">
            只在选定目录内查找最多三层，不扫描整台设备、不自动绑定。优先匹配 Git
            远端地址，也显示名称相同的候选。
          </p>
          {candidates && (
            <div className="project-candidates">
              {!candidates.length && (
                <p role="status" className="help">
                  没有找到候选目录，可以换一个查找范围，或直接选择已有源码。
                </p>
              )}
              {candidates.map((c) => (
                <article key={c.path}>
                  <div>
                    <strong>{c.name}</strong>
                    <span className="badge">
                      {c.verified_remote ? "仓库地址匹配" : "名称匹配 · 请核对"}
                    </span>
                    <code>{c.path}</code>
                  </div>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => {
                      setSource(c.path);
                      setMode("existing");
                    }}
                  >
                    使用这个目录
                  </button>
                </article>
              ))}
              {truncated && (
                <p className="help">
                  查找已达到范围或时间上限，可缩小目录后再查找。
                </p>
              )}
            </div>
          )}
        </div>
      )}
      {mode === "clone" && (
        <div>
          <fieldset disabled={busy} className="project-setup-fields">
            <label>
              源码存放的父目录
              <input
                value={parent}
                onChange={(e) => {
                  setParent(e.target.value);
                  setPreview(null);
                }}
                placeholder="选择源码实际存放的位置"
              />
            </label>
            {remoteExecution() ? (
              <DirectoryPicker
                value={parent}
                onSelect={(path) => {
                  setParent(path);
                  setPreview(null);
                }}
                disabled={busy}
              />
            ) : (
              <button
                type="button"
                onClick={() => void choose("clone", setParent)}
              >
                选择存放目录…
              </button>
            )}
            <label>
              新建目录名称
              <input
                value={directoryName}
                onChange={(e) => {
                  setDirectoryName(e.target.value);
                  setPreview(null);
                }}
              />
            </label>
            <button
              type="button"
              disabled={!parent.trim() || !directoryName.trim()}
              onClick={() =>
                void act(async () => {
                  const p = await call<ClonePreview>(
                    "workspace.clone_preview",
                    {
                      id: workspaceId,
                      project_id: project.id,
                      parent,
                      directory_name: directoryName,
                    },
                  );
                  if (
                    p.workspace_revision !== expectedRevision ||
                    p.binding_revision !== expectedMappingRevision
                  )
                    throw new Error(
                      "工作区或本机绑定已变化，请关闭准备面板、刷新后重试。",
                    );
                  setPreview(p);
                })
              }
            >
              预览获取位置
            </button>
          </fieldset>
          {!networkAllowed && (
            <p className="notice">
              当前入口没有开启网络操作。可以先用 Git/SVN
              获取源码，再选择已有目录。
            </p>
          )}
          {preview && (
            <section
              className="project-clone-preview"
              aria-label="源码获取预览"
            >
              <dl>
                <dt>仓库地址</dt>
                <dd>
                  <code>{preview.project.remote}</code>
                </dd>
                <dt>实际存放位置</dt>
                <dd>
                  <code>{preview.destination}</code>
                </dd>
              </dl>
              <p className="help">
                确认后{project.kind === "git" ? "克隆" : "检出"}
                源码并绑定本机位置。只创建新目录；不会覆盖已有目录，不自动获取
                submodules 或 SVN externals。完成后重新生成工作区以建立软链接。
              </p>
              <button
                type="button"
                className="primary"
                disabled={busy || !networkAllowed}
                onClick={() =>
                  void act(async () => {
                    const result = await call<{ inspection: unknown }>(
                      "workspace.clone_project",
                      {
                        id: workspaceId,
                        project_id: project.id,
                        parent,
                        directory_name: directoryName,
                        plan_digest: preview.plan_digest,
                        confirm_clone: true,
                      },
                    );
                    onComplete(result.inspection);
                  })
                }
              >
                {busy ? "正在获取源码…" : "确认获取源码并绑定"}
              </button>
            </section>
          )}
        </div>
      )}
      <p className="help">
        绑定后在工作区生成 <code>projects/</code>{" "}
        软链接，源码仍在真实目录；通过链接编辑会直接修改该项目。
      </p>
      <button
        type="button"
        disabled={busy}
        onClick={async () => {
          if (
            (source !== initialPath || root || parent) &&
            !(await confirm("放弃尚未保存的源码准备选项？"))
          )
            return;
          onCancel();
        }}
      >
        取消绑定
      </button>
    </div>
  );
}
