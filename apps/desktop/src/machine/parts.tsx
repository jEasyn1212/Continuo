import { ErrorNotice, Fold, oneLine } from "../common";
import type { Change } from "./change";

export const time = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString("zh-CN", {
    dateStyle: "medium",
    timeStyle: "short",
  });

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
