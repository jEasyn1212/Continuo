import { useState } from "react";
import {
  call,
  Effects,
  ErrorNotice,
  Files,
  oneLine,
  Panel,
  PathText,
  patient,
  useAgents,
  useConnection,
  useLoad,
  useTitle,
  type Effect,
  type FileSummary,
} from "../common";
import { useChange } from "./change";
import { NextStep, Outcome, WritesOff, type Round } from "./parts";

/** `layout.vars`: `local` is what this machine set, `value` what results; null is missing. */
interface Variable {
  name: string;
  default: string | null;
  local: string | null;
  value: string | null;
  targets: string[];
  mcp: string[];
}
type Side = Pick<Variable, "local" | "value">;
/** `layout.preview_vars`. `plan` is what `layout.set_vars` is bound to. */
interface Preview {
  plan: string;
  unchanged: boolean;
  effects: Effect[];
  vars: (Omit<Variable, keyof Side> & { before: Side; after: Side })[];
  targets: {
    target: string;
    title: string | null;
    files: FileSummary[];
    error?: { code: string; message: string };
  }[];
  /** Cannot be written with these values; `stops`: it can be now. */
  unresolved: {
    target: string;
    title: string | null;
    message: string;
    details?: { variable?: string; status?: { missing?: string[] } } | null;
    stops: boolean;
  }[];
}
interface Done {
  written: boolean;
  apply: Round | null;
}

/** What the layout leaves to each machine. Setting it changes no file of an agent yet. */
export function Variables({
  round,
  reread,
}: {
  round: number;
  reread: () => void;
}) {
  const { layout } = useAgents();
  const { can } = useConnection();
  const title = useTitle();
  const change = useChange(reread);
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [asked, setAsked] = useState<string | null>(null);
  const list = useLoad(
    layout && can("layout.vars") === "ready" ? `${layout.id}#${round}` : null,
    () => patient(() => call<{ vars: Variable[] }>("layout.vars")),
  );
  const rows = list.data?.vars ?? [];
  const vars: Record<string, string | null> = {};
  for (const { name, local } of rows) {
    const text = typed[name]?.trim();
    if (text !== undefined && text !== (local ?? "")) vars[name] = text || null;
  }
  const wanted = JSON.stringify(vars);
  // A preview counts only for the values that are in the fields now.
  const shown = asked === wanted;
  const preview = useLoad(shown ? `${wanted}#${round}` : null, () =>
    patient(() => call<Preview>("layout.preview_vars", { vars })),
  );
  const { data } = preview;
  if (list.error)
    return (
      <Panel title="布局变量">
        <ErrorNotice error={list.error} retry={list.reload} />
      </Panel>
    );
  if (!rows.length && !change.result) return null;
  const allowed =
    can("layout.preview_vars") === "ready" &&
    can("layout.set_vars") === "ready";

  return (
    <Panel title="布局变量">
      <p className="muted">
        布局里留给每台电脑自己填的值，多半是文件夹的位置。只存在这台电脑上，不会同步。
      </p>
      <Outcome change={change} />
      <ul className="rows machine-vars">
        {rows.map((row) => (
          <li key={row.name}>
            <label>
              <strong>{row.name}</strong>
              <input
                value={typed[row.name] ?? row.local ?? ""}
                placeholder={row.default ?? "还没有值"}
                disabled={!allowed || change.busy}
                spellCheck={false}
                autoCapitalize="off"
                onChange={(e) =>
                  setTyped({ ...typed, [row.name]: e.target.value })
                }
              />
            </label>
            <small>
              {row.value === null ? (
                <span className="warn-text">
                  还没有值，用到它的落点写不了。{" "}
                </span>
              ) : (
                <>
                  现在是 <PathText path={row.value} />
                  {row.local === null && "，用的是布局里的默认值"}。{" "}
                </>
              )}
              {row.targets.length || row.mcp.length
                ? `用到它的：${[
                    ...row.targets.map(title),
                    ...row.mcp.map((id) => `MCP 连接 ${id}`),
                  ].join("、")}。`
                : "现在没有落点用到它。"}
              {row.local !== null &&
                (row.default === null
                  ? "清空就没有值了。"
                  : `清空就改回默认值 ${oneLine(row.default)}。`)}
            </small>
          </li>
        ))}
      </ul>
      {!allowed ? (
        <WritesOff />
      ) : (
        !shown && (
          <div className="actions">
            {wanted !== "{}" && (
              <button type="button" onClick={() => setTyped({})}>
                放弃修改
              </button>
            )}
            <button
              type="button"
              disabled={wanted === "{}" || change.busy}
              onClick={() => {
                change.clear();
                setAsked(wanted);
              }}
            >
              预览影响
            </button>
          </div>
        )
      )}
      {shown && (
        <section className="inset" aria-label="变量预览">
          {preview.loading && <p role="status">正在预览…</p>}
          {!!preview.error && (
            <ErrorNotice
              error={preview.error}
              retry={preview.reload}
              retryLabel="重新预览"
            />
          )}
          {data && <Impact preview={data} />}
          <div className="actions">
            <button type="button" onClick={() => setAsked(null)}>
              取消
            </button>
            {data && !preview.error && !data.unchanged && (
              <button
                type="button"
                className="primary"
                disabled={change.busy || preview.loading}
                onClick={() =>
                  void change.run<Done>(
                    "layout.set_vars",
                    { vars, plan: data.plan },
                    (done) => {
                      setTyped({});
                      setAsked(null);
                      return (
                        <NextStep
                          title="变量已设好，agent 的文件还没有动"
                          apply={done.apply}
                        />
                      );
                    },
                  )
                }
              >
                设成这些值
              </button>
            )}
          </div>
        </section>
      )}
    </Panel>
  );
}

function Impact({ preview }: { preview: Preview }) {
  const { targets, unresolved } = preview;
  const name = (row: { title: string | null; target: string }) =>
    oneLine(row.title ?? row.target);
  const stops = unresolved.filter((u) => u.stops);
  if (preview.unchanged) return <p>和现在的值一样，不用改。</p>;
  return (
    <>
      <h3>改了以后</h3>
      <ul className="bullets">
        {preview.vars.map(({ name, after }) => (
          <li key={name}>
            {name}：
            {after.value === null ? (
              "没有值"
            ) : (
              <>
                <PathText path={after.value} />
                {after.local === null && "（布局里的默认值）"}
              </>
            )}
          </li>
        ))}
      </ul>
      {targets.map((row) => (
        <section key={row.target} aria-label={name(row)}>
          <h4>{name(row)} 以后会改这些文件</h4>
          {row.error ? (
            <p className="warn-text">
              现在算不出会怎么写：{oneLine(row.error.message)}
            </p>
          ) : (
            <Files files={row.files} empty="不会改动任何文件。" />
          )}
        </section>
      ))}
      {unresolved.length > 0 && (
        <ul className="bullets warn-text">
          {unresolved.map((u) => {
            const lacks =
              u.details?.variable ?? u.details?.status?.missing?.[0];
            return (
              <li key={u.target}>
                {name(u)}
                {u.stops ? "会停下，已有的文件先留着：" : "还是写不了："}
                {lacks ? `缺变量「${oneLine(lacks)}」` : oneLine(u.message)}
              </li>
            );
          })}
        </ul>
      )}
      {!targets.length && !stops.length && (
        <p>
          {unresolved.length
            ? "能算出来的落点都不受影响。"
            : "这台电脑上没有落点受影响。"}
        </p>
      )}
      <Effects effects={preview.effects} />
      <p className="muted">
        这一步只存下这些值，agent
        的文件先不动。存好以后，要改的内容会列出来，你同意了才会写。
      </p>
    </>
  );
}
