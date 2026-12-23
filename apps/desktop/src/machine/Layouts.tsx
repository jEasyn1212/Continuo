import { useState } from "react";
import {
  call,
  ErrorNotice,
  Fold,
  oneLine,
  Panel,
  PathText,
  patient,
  useAgents,
  useConnection,
  useLoad,
  useShell,
  KeptPackages,
  type KeptPackage,
  type Landing,
} from "../common";
import { useChange } from "./change";
import { keyOf, Outcome } from "./parts";

/** `layout.preview_switch`. `digest` is the `plan` that `layout.select` is bound to. */
interface Switch {
  to: string;
  added: { id: string }[];
  kept: { id: string; changes: string[] }[];
  removed: string[];
  paused: { id: string; status: Landing["status"] }[];
  /** What Continuo wrote for the leaving landings, and what accepting that they leave does. */
  retire: { path: string; locator: string | null; fate: Fate }[];
  kept_packages?: KeptPackage[];
  digest: string;
}
type Fate = "release" | "keep" | "drop_reader";
const FATES: Record<Fate, string> = {
  release: "接受以后会移除",
  keep: "不会移除：被手改过、文件夹里有别人的文件，或者现在判断不了",
  drop_reader: "别的 agent 还在用，留着",
};
const ORDER = Object.keys(FATES);

/** `layout.select`. `apply` lists what waits now; no file was written yet. */
interface Selected {
  apply?: {
    held?: { base: string | null; candidate: string | null }[];
    error?: { code: string; message: string };
  };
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

/**
 * Preview another layout, then follow it. Only the choice changes; what that removes from the
 * agents waits for a decision on the sync page.
 */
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
                name="离开"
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
                <Fold open title={retiring(preview.retire)}>
                  <ul className="files">
                    {[...preview.retire]
                      .sort(
                        (a, b) => ORDER.indexOf(a.fate) - ORDER.indexOf(b.fate),
                      )
                      .map((r, index) => (
                        <li key={index}>
                          <PathText path={r.path} />
                          <small>
                            {keyOf(r.locator)}
                            {FATES[r.fate] ?? "会怎么处理，要到同步页再看"}
                          </small>
                        </li>
                      ))}
                  </ul>
                </Fold>
              )}
              <KeptPackages items={preview.kept_packages} />
              <p className="muted">
                这一步只改本机的选择，agent
                的文件先不动。切换以后，要移除和要改的内容会列出来，你接受了才会动。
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
                  void change.run<Selected>(
                    "layout.select",
                    { layout: preview.to, plan: preview.digest },
                    (done) => {
                      setWanted(null);
                      return (
                        <SelectedReceipt
                          name={nameOf(preview.to)}
                          apply={done.apply}
                        />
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

function retiring(retire: Switch["retire"]): string {
  const going = retire.filter((r) => r.fate === "release").length;
  const staying = retire.length - going;
  return [
    going && `接受以后会移除 ${going} 处`,
    staying && `留下 ${staying} 处`,
  ]
    .filter(Boolean)
    .join("，");
}

/** The choice is made; what it changes in the agents is decided next, and nothing is yet. */
function SelectedReceipt({
  name,
  apply,
}: {
  name: string;
  apply: Selected["apply"];
}) {
  const { openPage } = useShell();
  // A landing that was never written has nothing to protect: it is previewed and written whole.
  const waiting = apply?.held?.filter((h) => h.base !== null) ?? [];
  const going = waiting.filter((h) => h.candidate === null).length;
  const fresh = (apply?.held?.length ?? 0) > waiting.length;
  return (
    <>
      <strong>已换成「{name}」，agent 的文件还没有动</strong>
      {apply?.error && (
        <p>
          要移除的内容还没算出来。同步一次就会列出来，在那之前什么都不会移除。
        </p>
      )}
      {waiting.length > 0 && (
        <p>
          有 {waiting.length} 项等你决定
          {going > 0 && `，其中 ${going} 项接受以后会从 agent 里移除`}。
        </p>
      )}
      {fresh && <p>新的落点请在上面看过差异，再写入。</p>}
      {(waiting.length > 0 || apply?.error) && (
        <button
          type="button"
          className="primary"
          onClick={() =>
            waiting.length ? openPage("sync", "waiting") : openPage("sync")
          }
        >
          {waiting.length ? "去决定" : "去同步"}
        </button>
      )}
    </>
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
