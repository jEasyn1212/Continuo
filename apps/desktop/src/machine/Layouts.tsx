import { useState } from "react";
import {
  call,
  ErrorNotice,
  Panel,
  useAgents,
  useConnection,
  useLoad,
  type Landing,
} from "../common";
import { useChange } from "./change";
import { Fold, Outcome } from "./parts";
import { patient } from "./patient";
import { oneLine, place } from "./visible";

/** `layout.preview_switch`. `digest` is the `plan` that `layout.select` is bound to. */
interface Switch {
  to: string;
  added: { id: string }[];
  kept: { id: string; changes: string[] }[];
  removed: string[];
  paused: { id: string; status: Landing["status"] }[];
  /** Files the leaving landings used; `release`: nobody else uses it. */
  retire: { path: string; fate: "release" | "drop_reader" }[];
  digest: string;
}

/** What differs for a landing that stays (`Kept.changes`). */
const DIFFERENCES: Record<string, string> = {
  agent: "换了 agent",
  home: "换了目录",
  native_profile: "换了配置档",
  persona: "换了人格",
  install: "技能安装方式变了",
  options: "选项变了",
};
function why(status: Landing["status"]): string {
  if (status.state === "disabled") return "本机已停用";
  if (status.state === "pending")
    return `要先设置 ${status.missing.join("、")}`;
  return status.state === "blocked" ? oneLine(status.reason) : "";
}

/** Preview another layout, then follow it. Only the choice changes; no native file is written. */
export function Layouts({
  round,
  reread,
}: {
  round: number;
  reread: () => void;
}) {
  const { layouts } = useAgents();
  const { can } = useConnection();
  const change = useChange(reread);
  const [wanted, setWanted] = useState<string | null>(null);
  const {
    data: preview,
    error,
    loading,
    reload,
  } = useLoad(wanted && `${wanted}#${round}`, () =>
    patient(() => call<Switch>("layout.preview_switch", { layout: wanted })),
  );
  const allowed =
    can("layout.preview_switch") === "ready" &&
    can("layout.select") === "ready";
  const nameOf = (id: string) => layouts.find((l) => l.id === id)?.title ?? id;

  return (
    <Panel title="布局">
      {!allowed && (
        <p className="muted">
          网页没有开启保存和本机配置权限，这里只能看，不能切换。
        </p>
      )}
      <Outcome change={change} />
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
              {layout.problem && <small>{oneLine(layout.problem)}</small>}
            </span>
            {layout.selected ? (
              <span className="tag done">正在用</span>
            ) : (
              allowed && (
                <button
                  type="button"
                  aria-label={`预览切换到 ${layout.title ?? layout.id}`}
                  onClick={() => {
                    change.clear();
                    if (wanted === layout.id) reload();
                    setWanted(layout.id);
                  }}
                >
                  预览切换
                </button>
              )
            )}
          </li>
        ))}
      </ul>
      {wanted && (
        <section className="inset" aria-label="切换预览">
          {loading && <p role="status">正在预览…</p>}
          {!!error && (
            <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
          )}
          {preview && (
            <>
              <h3>换成「{nameOf(wanted)}」以后</h3>
              <Group
                name="新增"
                items={preview.added.map((t) => ({ id: t.id }))}
              />
              <Group
                name="保留"
                items={preview.kept.map((t) => ({
                  id: t.id,
                  note: t.changes.map((c) => DIFFERENCES[c] ?? c).join("、"),
                }))}
              />
              <Group
                name="不再管理"
                items={preview.removed.map((id) => ({ id }))}
              />
              <Group
                name="暂时不写"
                items={preview.paused.map((t) => ({
                  id: t.id,
                  note: why(t.status),
                }))}
              />
              {preview.retire.length > 0 && (
                <Fold title={`不再管理会涉及 ${preview.retire.length} 处`}>
                  <ul className="machine-files">
                    {preview.retire.map((r, index) => (
                      <li key={index}>
                        <code>{place(r.path)}</code>
                        <small>
                          {r.fate === "release"
                            ? "没有别的 agent 在用，内容原样留着"
                            : "别的 agent 还在用，继续管理"}
                        </small>
                      </li>
                    ))}
                  </ul>
                </Fold>
              )}
              <p className="muted">
                这一步只改本机的选择，不写 agent
                的文件。不再管理的落点，文件会原样留着。
              </p>
            </>
          )}
          <div className="actions">
            <button type="button" onClick={() => setWanted(null)}>
              取消
            </button>
            {preview && (
              <button
                type="button"
                className="primary"
                disabled={change.busy}
                onClick={() =>
                  void change.run(
                    "layout.select",
                    { layout: preview.to, plan: preview.digest },
                    () => {
                      setWanted(null);
                      return (
                        <>
                          <strong>已换成「{nameOf(preview.to)}」</strong>
                          <p>
                            agent
                            的文件还没有动。请在上面逐个落点看过差异，再写入。
                          </p>
                        </>
                      );
                    },
                  )
                }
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

function Group({
  name,
  items,
}: {
  name: string;
  items: { id: string; note?: string }[];
}) {
  if (!items.length) return null;
  return (
    <p>
      {name} {items.length} 个：
      {items.map(({ id, note }) => (note ? `${id}（${note}）` : id)).join("、")}
    </p>
  );
}
