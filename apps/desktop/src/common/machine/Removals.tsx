import {
  call,
  Effects,
  ErrorNotice,
  Files,
  Listed,
  PathText,
  patient,
  useConnection,
  useLoad,
  useTitle,
} from "..";
import type { Change } from "./change";
import { ReceiptId, time, WritesOff } from "./parts";
import type { Receipt, RollbackPreview, RolledBack } from "./types";

/** What was removed of landings that left, each with its preview of putting it back. */
export function Removals({
  receipts,
  picked,
  round,
  change,
}: {
  receipts: Receipt[];
  /** Which one is open. The caller keeps it, for the list goes while it is read again. */
  picked: [string | null, (id: string | null) => void];
  round: number;
  change: Change;
}) {
  const title = useTitle();
  const [open, setOpen] = picked;
  return (
    <ul className="rows">
      {receipts.map((receipt) => {
        const files = receipt.files.filter((f) => f.change !== "unchanged");
        return (
          <li key={receipt.id}>
            <span>
              <strong>
                移除了 {receipt.targets.map(title).join("、")} 留下的内容
              </strong>
              <small>
                {receipt.at !== undefined && `${time(receipt.at)} · `}
                {files.length} 个文件
              </small>
            </span>
            {receipt.unavailable ? (
              <span className="notice">{receipt.unavailable}</span>
            ) : (
              <button
                type="button"
                aria-expanded={open === receipt.id}
                onClick={() => setOpen(open === receipt.id ? null : receipt.id)}
              >
                {open === receipt.id ? "收起" : "预览退回"}
              </button>
            )}
            {!receipt.unavailable && open === receipt.id && (
              <Rollback receipt={receipt.id} round={round} change={change} />
            )}
          </li>
        );
      })}
    </ul>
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
          <Listed
            title="退回以后还要你自己做"
            items={data.manual_steps ?? []}
          />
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
                        <p>
                          这些内容又回到了原来的文件夹，照旧列在这里，可以再移除。
                        </p>
                        <Listed
                          title="还要你自己做"
                          items={done.manual_steps ?? []}
                        />
                        <p>在 agent 里开一个新会话，才会用上退回后的内容。</p>
                        <ReceiptId id={done.receipt} />
                      </>
                    ),
                  )
                }
              >
                退回这次移除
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
