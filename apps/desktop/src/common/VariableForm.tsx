import { useState } from "react";
import { call, ServiceError } from "../api";
import { useNames, useTitle } from "./agents";
import { Effects, Files, type Effect, type FileSummary } from "./changes";
import { describeError, ErrorNotice } from "./errors";
import { PathText } from "./PathText";
import { patient } from "./patient";
import { useLoad } from "./requests";
import { useDraft } from "./drafts";
import { BY_HAND } from "./saveStates";
import { UnresolvedList, type Unresolved } from "./unresolved";
import { oneLine } from "./visible";

/** `layout.vars`: `local` is what this machine set, `value` what results; null is missing. */
export interface Variable {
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
    reasons?: { reason: string }[];
    files: FileSummary[];
    error?: { code: string; message: string };
  }[];
  unresolved: Unresolved[];
}
/** What `layout.set_vars` takes. */
export interface VariableChange extends Record<string, unknown> {
  vars: Record<string, string | null>;
  plan: string;
}

/**
 * The values of a layout that every machine sets for itself: type them, look at what they
 * change, then set them. Setting them changes no file of an agent yet.
 */
export function VariableForm({
  rows,
  stamp,
  busy,
  locked = false,
  draftLabel,
  onLook,
  onSet,
}: {
  rows: Variable[];
  /** Moves when the preview has to be read again. */
  stamp: string | number;
  busy: boolean;
  /** Only for looking: nothing can be typed or set. */
  locked?: boolean;
  /** Asks before what is typed here is left behind, and calls it this. */
  draftLabel?: string;
  /** A preview was asked for. */
  onLook?: () => void;
  /** Confirms and sets them; `done` empties the fields. */
  onSet: (change: VariableChange, done: () => void) => void;
}) {
  const title = useTitle();
  const nameOf = useNames();
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [asked, setAsked] = useState<string | null>(null);
  const vars: Record<string, string | null> = {};
  for (const { name, local } of rows) {
    const text = typed[name]?.trim();
    if (text !== undefined && text !== (local ?? "")) vars[name] = text || null;
  }
  const wanted = JSON.stringify(vars);
  // A preview counts only for the values that are in the fields now.
  const shown = asked === wanted;
  const preview = useLoad(shown ? `${wanted}#${stamp}` : null, () =>
    patient(() => call<Preview>("layout.preview_vars", { vars })),
  );
  const { data } = preview;
  return (
    <>
      {draftLabel && <Typed dirty={wanted !== "{}"} label={draftLabel} />}
      <ul className="rows layout-vars">
        {rows.map((row) => (
          <li key={row.name}>
            <label>
              <strong>{row.name}</strong>
              <input
                value={typed[row.name] ?? row.local ?? ""}
                placeholder={row.default ?? "还没有值"}
                disabled={locked || busy}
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
                    ...row.mcp.map((id) => `MCP 连接「${nameOf("mcp", id)}」`),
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
      {!locked && !shown && (
        <div className="actions">
          {wanted !== "{}" && (
            <button type="button" onClick={() => setTyped({})}>
              放弃修改
            </button>
          )}
          <button
            type="button"
            disabled={wanted === "{}" || busy}
            onClick={() => {
              onLook?.();
              setAsked(wanted);
            }}
          >
            预览影响
          </button>
        </div>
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
          {data && <VariableImpact preview={data} />}
          <div className="actions">
            <button type="button" onClick={() => setAsked(null)}>
              取消
            </button>
            {data && !preview.error && !data.unchanged && (
              <button
                type="button"
                className="primary"
                disabled={busy || preview.loading}
                onClick={() =>
                  onSet({ vars, plan: data.plan }, () => {
                    setTyped({});
                    setAsked(null);
                  })
                }
              >
                设成这些值
              </button>
            )}
          </div>
        </section>
      )}
    </>
  );
}

function Typed({ dirty, label }: { dirty: boolean; label: string }) {
  useDraft(dirty, label);
  return null;
}

function VariableImpact({ preview }: { preview: Preview }) {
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
      {targets.map((row) => {
        // What only the person writes: no round changes it, and the page shows it next.
        const byHand = row.reasons?.find((r) => r.reason in BY_HAND);
        return byHand ? (
          <section key={row.target} aria-label={name(row)}>
            <h4>{name(row)}</h4>
            <p>{BY_HAND[byHand.reason]}。</p>
          </section>
        ) : (
          <section key={row.target} aria-label={name(row)}>
            <h4>{name(row)} 以后会改这些文件</h4>
            {row.error ? (
              <p className="warn-text">
                现在算不出会怎么写：
                {
                  describeError(
                    new ServiceError(row.error.code, row.error.message),
                  ).title
                }
              </p>
            ) : (
              <Files files={row.files} empty="不会改动任何文件。" />
            )}
          </section>
        );
      })}
      <UnresolvedList items={unresolved} />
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
