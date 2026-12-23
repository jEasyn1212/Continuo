import type { ReactNode } from "react";
import { DiffView, ErrorNotice } from "../common";
import type { Change } from "./change";
import type { Effect, FileSummary, Plan } from "./types";
import { oneLine, place, visible } from "./visible";

export const time = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString("zh-CN", {
    dateStyle: "medium",
    timeStyle: "short",
  });

const CHANGES: Record<FileSummary["change"], string> = {
  create: "新建",
  modify: "修改",
  remove: "删除",
  unchanged: "不变",
};
/** Effect kinds as core names them (`EffectKind::label`). */
const EFFECTS: Record<string, string> = {
  dynamic_command: "会运行的命令",
  external_reference: "引用外部文件",
  tool_permission: "工具权限",
  executable_bit: "可执行标记",
  executable_content: "可执行内容",
  mcp_connection: "MCP 连接",
  secret_destination: "凭据去向",
  deletion: "删除",
  layout_change: "布局",
  visibility_expansion: "可见范围",
  takeover: "接管",
};

/** A fold with its own label; `open` for what should be read first. */
export function Fold({
  title,
  open,
  children,
}: {
  title: ReactNode;
  open?: boolean;
  children: ReactNode;
}) {
  return (
    <details className="machine-fold" open={open}>
      <summary>{title}</summary>
      <div>{children}</div>
    </details>
  );
}

/** Files a preview or a receipt names, each with its difference. A structured file has several
 * entries, one per managed key. */
export function Files({
  files,
  empty = "没有文件要改。",
}: {
  files: {
    path: string;
    change?: string;
    diff?: string;
    /** What it takes the place of. */
    note?: string;
  }[];
  empty?: string;
}) {
  const changed = files.filter((f) => f.change !== "unchanged");
  if (!changed.length) return <p className="muted">{empty}</p>;
  return (
    <ul className="machine-files">
      {changed.map((file, index) => {
        const name = (
          <>
            {file.change && (
              <span className={file.change === "remove" ? "tag warn" : "tag"}>
                {CHANGES[file.change as FileSummary["change"]] ?? file.change}
              </span>
            )}
            <code>{place(file.path)}</code>
          </>
        );
        return (
          <li key={index}>
            {file.diff ? (
              <Fold title={name} open={changed.length <= 3}>
                <DiffView diff={visible(file.diff)} />
              </Fold>
            ) : (
              <p className="machine-file">{name}</p>
            )}
            {file.note && <small>会替换掉：{file.note}</small>}
          </li>
        );
      })}
    </ul>
  );
}

export function Effects({ effects }: { effects: Effect[] }) {
  if (!effects.length)
    return <p className="muted">只改文字，没有需要特别留意的影响。</p>;
  return (
    <ul className="confirm-effects" aria-label="影响">
      {effects.map((effect, index) => (
        <li key={index}>
          <span className="tag warn">{EFFECTS[effect.kind] ?? "其他影响"}</span>
          <span>
            {oneLine(effect.detail)}
            {(effect.path || effect.entry) && (
              <code>{place(effect.path ?? effect.entry!)}</code>
            )}
          </span>
        </li>
      ))}
    </ul>
  );
}

const SUPPORT = {
  simulated: "换一种方式做到",
  skipped: "不会写",
  blocked: "做不到",
};
/** What this agent cannot take exactly as the library has it. */
export function Degradations({ items }: { items: Plan["degradations"] }) {
  const shown = items.filter((d) => d.support !== "native");
  if (!shown.length) return null;
  return (
    <Fold title={`${shown.length} 处和知识库里不完全一样`}>
      <ul className="confirm-effects">
        {shown.map((d, index) => (
          <li key={index}>
            <span className={d.support === "simulated" ? "tag" : "tag warn"}>
              {SUPPORT[d.support as keyof typeof SUPPORT]}
            </span>
            <span>
              {oneLine(d.item)}
              <small>{oneLine(d.reason)}</small>
            </span>
          </li>
        ))}
      </ul>
    </Fold>
  );
}

export function Steps({ title, items }: { title: string; items: string[] }) {
  if (!items.length) return null;
  return (
    <section>
      <h4>{title}</h4>
      <ul className="machine-steps">
        {items.map((step, index) => (
          <li key={index}>{oneLine(step)}</li>
        ))}
      </ul>
    </section>
  );
}

/** How the last change ended. It stays until the next one or until it is dismissed. */
export function Outcome({ change }: { change: Change }) {
  const { result } = change;
  if (change.busy)
    return (
      <p role="status" className="muted">
        正在处理…
      </p>
    );
  if (!result) return null;
  if (result.kind === "failed")
    return (
      <>
        <ErrorNotice error={result.error} />
        <p className="muted">下面已经重新读取，请以现在显示的状态为准。</p>
      </>
    );
  return (
    <div className="notice" role="status">
      {result.kind === "done" ? (
        result.receipt
      ) : (
        <p>还没有做改动。在 App 或终端里确认完以后，回到这里点「刷新」。</p>
      )}
      <button type="button" onClick={change.clear}>
        知道了
      </button>
    </div>
  );
}

/** The number of a receipt matters only when looking something up later. */
export function ReceiptId({ id }: { id: string | null }) {
  return id ? (
    <Fold title="回执编号">
      <code>{id}</code>
    </Fold>
  ) : null;
}

export function WritesOff() {
  return (
    <p className="muted">
      网页没有开启保存和本机配置权限，这里只能看。重启 Continuo Web 并加上
      --allow-writes --allow-admin 就能操作。
    </p>
  );
}

/** Which key of a structured file; the markers around a managed text say nothing to a person. */
export const keyOf = (locator: string | null) =>
  locator && !locator.startsWith("<!--") ? `${oneLine(locator)} · ` : "";
