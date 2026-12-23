import { useState } from "react";
import {
  call,
  ErrorNotice,
  Panel,
  useAgents,
  useConnection,
  useLatest,
  useLocalAction,
  useShell,
} from "../common";

/** `layout.preview_switch`. `digest` is the `plan` that `layout.select` is bound to. */
interface Switch {
  to: string;
  added: { id: string }[];
  kept: { id: string; changes: string[] }[];
  removed: string[];
  paused: { id: string }[];
  digest: string;
}
type Preview = { layout: string } & (
  | { state: "loading" }
  | { state: "ready"; change: Switch }
  | { state: "failed"; error: unknown }
);

/** Preview another layout, then follow it. Only the choice changes; no native file is written. */
export function Layouts() {
  const { layouts } = useAgents();
  const { can } = useConnection();
  const { refresh } = useShell();
  const run = useLocalAction();
  const latest = useLatest();
  const [preview, setPreview] = useState<Preview | null>(null);
  const allowed =
    can("layout.preview_switch") === "ready" &&
    can("layout.select") === "ready";

  async function open(layout: string) {
    const isCurrent = latest.begin();
    setPreview({ layout, state: "loading" });
    try {
      const change = await call<Switch>("layout.preview_switch", { layout });
      if (isCurrent()) setPreview({ layout, state: "ready", change });
    } catch (error) {
      if (isCurrent()) setPreview({ layout, state: "failed", error });
    }
  }
  function close() {
    latest.invalidate();
    setPreview(null);
  }
  async function follow(change: Switch) {
    const isCurrent = latest.begin();
    const outcome = await run("layout.select", {
      layout: change.to,
      plan: change.digest,
    });
    if (outcome.status === "done") refresh();
    if (!isCurrent()) return;
    if (outcome.status === "done") setPreview(null);
    else if (outcome.status === "stale") void open(change.to);
    else if (outcome.status === "failed")
      setPreview({
        layout: change.to,
        state: "failed",
        error: outcome.error,
      });
  }

  return (
    <Panel title="布局">
      {!allowed && (
        <p className="muted">
          网页没有开启保存和本机配置权限，这里只能看，不能切换。
        </p>
      )}
      <ul className="rows">
        {layouts.map((layout) => (
          <li key={layout.id}>
            <span>
              <strong>{layout.title ?? layout.id}</strong>
              {layout.description && <small>{layout.description}</small>}
              <small>
                {layout.targets.length} 个落点
                {layout.needs.length > 0 &&
                  ` · 要先设置 ${layout.needs.join("、")}`}
              </small>
            </span>
            {layout.selected ? (
              <span className="tag done">正在用</span>
            ) : (
              allowed && (
                <button
                  type="button"
                  aria-label={`预览切换到 ${layout.title ?? layout.id}`}
                  onClick={() => void open(layout.id)}
                >
                  预览切换
                </button>
              )
            )}
          </li>
        ))}
      </ul>
      {preview && (
        <section className="inset" aria-label="切换预览">
          {preview.state === "loading" && <p role="status">正在预览…</p>}
          {preview.state === "failed" && (
            <ErrorNotice
              error={preview.error}
              retry={() => void open(preview.layout)}
              retryLabel="重新预览"
            />
          )}
          {preview.state === "ready" && (
            <>
              <h3>
                换成「
                {layouts.find((l) => l.id === preview.layout)?.title ??
                  preview.layout}
                」以后
              </h3>
              <Change name="新增" ids={preview.change.added.map((t) => t.id)} />
              <Change name="保留" ids={preview.change.kept.map((t) => t.id)} />
              <Change name="不再管理" ids={preview.change.removed} />
              <Change
                name="暂时不写"
                ids={preview.change.paused.map((t) => t.id)}
              />
              <p className="muted">
                这一步只改本机的选择，不写 agent
                的文件。不再管理的落点，文件会原样留着。
              </p>
            </>
          )}
          <div className="actions">
            <button type="button" onClick={close}>
              取消
            </button>
            {preview.state === "ready" && (
              <button
                type="button"
                className="primary"
                onClick={() => void follow(preview.change)}
              >
                切换到这个布局
              </button>
            )}
          </div>
        </section>
      )}
    </Panel>
  );
}

function Change({ name, ids }: { name: string; ids: string[] }) {
  if (!ids.length) return null;
  return (
    <p>
      {name} {ids.length} 个：{ids.join("、")}
    </p>
  );
}
