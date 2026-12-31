import { useState } from "react";
import {
  call,
  ErrorNotice,
  Fold,
  type KeptPackage,
  KeptPackages,
  type Landing,
  PathText,
  patient,
  plainText,
  Said,
  useAgents,
  useConnection,
  useLoad,
  useTitleIn,
} from "../../common";
import { useChange } from "../../common/machine/change";
import {
  keyOf,
  NextStep,
  Outcome,
  type Round,
} from "../../common/machine/parts";
import { useConfigName, useRefresh } from "../../data";
import {
  Bones,
  Empty,
  Part,
  Setting,
  Button,
  Reused,
  Icon,
} from "../../design";
import { Variables } from "./Variables";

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

/** `layout.select`. */
interface Selected {
  apply?: Round;
}

/** What differs for a landing that stays (`Kept.changes`). */
const DIFFERENCES: Record<string, string> = {
  agent: "换了 agent",
  home: "换了目录",
  native_profile: "换了配置",
  persona: "换了用途",
  install: "技能安装方式变了",
  options: "选项变了",
};
function why(status: Landing["status"]): string {
  if (status.state === "disabled") return "本机已停用";
  if (status.state === "pending")
    return `要先设置 ${status.missing.join("、")}`;
  return status.state === "blocked" ? plainText(status.reason) : "";
}

/**
 * Preview another layout, then follow it. Only the choice changes; what that removes from the
 * agents waits for a decision on the sync page.
 */

export function Plan() {
  const {
    layouts,
    layout: current,
    layoutsError,
    loading: reading,
  } = useAgents();
  const { refresh: reread, when: round } = useRefresh();
  const title = useConfigName();
  const titleIn = useTitleIn();
  const { can } = useConnection();
  const change = useChange(reread, current?.id);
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
  const next = layouts.find((l) => l.id === wanted);
  const nameOf = (id: string) => layouts.find((l) => l.id === id)?.title ?? id;

  return (
    <>
      {!!layoutsError && (
        <Reused>
          <ErrorNotice error={layoutsError} retry={reread} />
        </Reused>
      )}
      {!layouts.length &&
        !layoutsError &&
        (reading ? <Bones rows={3} /> : <Empty title="还没有可选的配置" />)}
      {!!layouts.length && (
        <Part title="这台电脑用哪一套">
          {!allowed && (
            <p className="sub">网页没有开启保存和本机配置权限，只能看。</p>
          )}
          <Reused>
            <Outcome change={change} />
          </Reused>
          {layouts.map((layout) => (
            <Setting
              key={layout.id}
              name={layout.title ?? layout.id}
              about={
                <>
                  {layout.description && layout.description + " · "}
                  {layout.targets.length} 份配置
                  {!!layout.needs.length &&
                    " · 要先设置 " + layout.needs.join("、")}
                  {layout.problem && (
                    <>
                      {" "}
                      · 暂时用不了，
                      <Said text={layout.problem} />
                    </>
                  )}
                </>
              }
            >
              {layout.selected ? (
                <span className="line mid">
                  <Icon name="check" />
                  正在用
                </span>
              ) : (
                allowed && (
                  <Button
                    disabled={!!layoutsError || change.busy}
                    aria-label={`预览换成 ${layout.title ?? layout.id}`}
                    onClick={() => {
                      change.clear();
                      setWanted(wanted === layout.id ? null : layout.id);
                    }}
                  >
                    {wanted === layout.id ? "收起" : "换成这套…"}
                  </Button>
                )
              )}
            </Setting>
          ))}
          {wanted && allowed && !layoutsError && next && !next.selected && (
            <Reused>
              <section className="inset" aria-label="切换预览">
                {loading && <p role="status">正在预览…</p>}
                {!!error && (
                  <ErrorNotice
                    error={error}
                    retry={reload}
                    retryLabel="重新预览"
                  />
                )}
                {preview && (
                  <>
                    <h3>换成「{nameOf(wanted)}」以后</h3>
                    <Group
                      what="新增"
                      items={preview.added.map((t) => ({
                        name: titleIn(t.id, next),
                      }))}
                    />
                    <Group
                      what="保留"
                      items={preview.kept.map((t) => ({
                        name: titleIn(t.id, next),
                        note: t.changes
                          .map((c) => DIFFERENCES[c] ?? c)
                          .join("、"),
                      }))}
                    />
                    <Group
                      what="离开"
                      items={preview.removed.map((id) => ({ name: title(id) }))}
                    />
                    <Group
                      what="暂时不写"
                      items={preview.paused.map((t) => ({
                        name: titleIn(t.id, next),
                        note: why(t.status),
                      }))}
                    />
                    {preview.retire.length > 0 && (
                      <Fold open title={retiring(preview.retire)}>
                        <ul className="files">
                          {[...preview.retire]
                            .sort(
                              (a, b) =>
                                ORDER.indexOf(a.fate) - ORDER.indexOf(b.fate),
                            )
                            .map((r, index) => (
                              <li key={index}>
                                <PathText path={r.path} />
                                <small>
                                  {keyOf(r.locator)}
                                  {FATES[r.fate] ?? "会怎么处理，到待处理里看"}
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
                              <NextStep
                                title={`已换成「${nameOf(preview.to)}」，agent 的文件还没有动`}
                                apply={done.apply}
                              />
                            );
                          },
                        )
                      }
                    >
                      换成这套
                    </button>
                  )}
                </div>
              </section>
            </Reused>
          )}
        </Part>
      )}
      {current && <Variables key={current.id} round={round} reread={reread} />}
    </>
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

function Group({
  what,
  items,
}: {
  what: string;
  items: { name: string; note?: string }[];
}) {
  if (!items.length) return null;
  return (
    <p>
      {what} {items.length} 个：
      {items
        .map(({ name, note }) => (note ? `${name}（${note}）` : name))
        .join("、")}
    </p>
  );
}
