import { useState } from "react";
import {
  call,
  Effects,
  ErrorNotice,
  Files,
  NotYet,
  Panel,
  PathText,
  patient,
  useConnection,
  useLoad,
  useTitle,
} from "../common";
import type { Change } from "./change";
import { ReceiptId, time, WritesOff } from "./parts";
import type { Receipt, RollbackPreview, RolledBack } from "./types";

const KINDS: Record<Receipt["kind"], string> = {
  apply: "手动写入",
  round: "同步后写入",
  takeover: "接管",
};

/** Earlier writes to this landing, and taking one back after seeing what that changes. */
export function History({
  target,
  round,
  change,
}: {
  target: string;
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const title = useTitle();
  const ready =
    can("local.receipts") === "ready" &&
    can("local.rollback_preview") === "ready";
  const [open, setOpen] = useState<string | null>(null);
  const { data, error, loading, reload } = useLoad(
    ready ? `${target}#${round}` : null,
    () =>
      patient(() =>
        call<{ receipts: Receipt[] }>("local.receipts", { target }),
      ),
  );
  return (
    <Panel title="回滚">
      {!ready && <NotYet>列出以前写过什么，看过差异以后退回去。</NotYet>}
      {loading && <p role="status">正在读取…</p>}
      {!!error && <ErrorNotice error={error} retry={reload} />}
      {data && !data.receipts.length && (
        <p className="muted">没有能退回的写入。</p>
      )}
      {!!data?.receipts.length && (
        <ul className="rows">
          {data.receipts.map((receipt) => {
            const others = receipt.targets.filter((t) => t !== target);
            const files = receipt.files.filter((f) => f.change !== "unchanged");
            return (
              <li key={receipt.id}>
                <span>
                  <strong>
                    {KINDS[receipt.kind]}
                    {receipt.latest && "（最近一次）"}
                  </strong>
                  <small>
                    {receipt.at !== undefined && `${time(receipt.at)} · `}
                    {files.length} 个文件
                    {others.length > 0 &&
                      ` · 同时写了 ${others.map(title).join("、")}`}
                  </small>
                </span>
                {receipt.kind === "takeover" ? (
                  <span className="muted">要整批退回，见下方「接管」</span>
                ) : (
                  <button
                    type="button"
                    aria-expanded={open === receipt.id}
                    onClick={() =>
                      setOpen(open === receipt.id ? null : receipt.id)
                    }
                  >
                    {open === receipt.id ? "收起" : "预览退回"}
                  </button>
                )}
                {open === receipt.id && (
                  <Rollback
                    receipt={receipt.id}
                    round={round}
                    change={change}
                  />
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}

function Rollback({
  receipt,
  round,
  change,
}: {
  receipt: string;
  round: number;
  change: Change;
}) {
  const { can } = useConnection();
  const title = useTitle();
  const { data, error, loading, reload } = useLoad(`${receipt}#${round}`, () =>
    patient(() => call<RollbackPreview>("local.rollback_preview", { receipt })),
  );
  return (
    <section className="inset machine-rollback" aria-label="退回预览">
      {loading && <p role="status">正在预览…</p>}
      {!!error && (
        <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
      )}
      {data && (
        <>
          <h3>退回以后，文件会变成这样</h3>
          <Files files={data.files} />
          {data.kept?.map(({ path, targets }) => (
            <p key={path}>
              <PathText path={path} /> 留着不动，
              {targets.map(title).join("、")} 还在用。
            </p>
          ))}
          <Effects effects={data.effects} />
          {can("local.rollback") === "ready" ? (
            <div className="actions">
              <button
                type="button"
                className="primary"
                disabled={change.busy}
                onClick={() =>
                  void change.run<RolledBack>(
                    "local.rollback",
                    { receipt, plan: data.binding },
                    (done) => (
                      <>
                        <strong>已退回，写回了 {done.writes} 个文件</strong>
                        <p>在 agent 里开一个新会话，才会用上退回后的内容。</p>
                        <ReceiptId id={done.receipt} />
                      </>
                    ),
                  )
                }
              >
                退回这次写入
              </button>
            </div>
          ) : (
            <WritesOff />
          )}
        </>
      )}
    </section>
  );
}
