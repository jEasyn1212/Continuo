import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  describeError,
  ErrorNotice,
  Listed,
  NotYet,
  OPERATIONS,
  ServiceError,
  useConnection,
  useLocalAction,
  type LocalOutcome,
  type Method,
} from "../common";
import { mergedText, outcomeUnknown } from "./model";

type Result =
  | { kind: "done" | "note"; text: string; steps?: string[] }
  | { kind: "failed"; error: unknown };

/** What a round leaves for the person to do by hand; `sync.run` tells it with `apply`. */
function stepsOf(data: unknown): string[] | undefined {
  type Report = { manual_steps?: string[] } | null | undefined;
  const report = data as (Report & { apply?: Report }) | null | undefined;
  return report?.manual_steps ?? report?.apply?.manual_steps;
}

/**
 * One change at a time for one part of the page: runs it through the shared confirmation, keeps
 * how it ended on screen, and reads everything again whenever something may have moved. Nothing
 * is ever repeated on its own.
 */
export function useChange(reread: () => void) {
  const run = useLocalAction();
  const [result, setResult] = useState<Result | null>(null);
  const [busy, setBusy] = useState(false);
  const there = useRef(true);
  useEffect(() => {
    there.current = true;
    return () => void (there.current = false);
  }, []);

  async function change<T>(
    start: () => Promise<LocalOutcome<T>>,
    done: string | ((data: T) => string),
  ): Promise<LocalOutcome<T> | null> {
    if (busy) return null;
    setBusy(true);
    setResult(null);
    const outcome = await start();
    if (!there.current) return outcome;
    setBusy(false);
    if (outcome.status === "done")
      setResult({
        kind: "done",
        text: typeof done === "string" ? done : done(outcome.data),
        steps: stepsOf(outcome.data),
      });
    if (outcome.status === "stale")
      setResult({
        kind: "note",
        text: "内容在你确认之前变了，没有做任何改动。已经重新读取，请再看一遍。",
      });
    if (outcome.status === "elsewhere")
      setResult({
        kind: "note",
        text: "这里还没有做任何改动。在 App 或终端里做完后，点右上角「刷新」看结果。",
      });
    if (outcome.status === "failed")
      setResult({
        kind: "failed",
        error: outcome.error,
      });
    if (["done", "stale", "failed"].includes(outcome.status)) reread();
    return outcome;
  }
  return { run, change, busy, result, clear: () => setResult(null) };
}
export type Change = ReturnType<typeof useChange>;

/** How the last change of this part ended. `explain` may put a failure in better words. */
export function Outcome({
  of: { result },
  explain,
}: {
  of: Change;
  explain?: (error: unknown) => ReactNode;
}) {
  if (!result) return null;
  if (result.kind !== "failed")
    return (
      <div className="notice" role="status">
        <p>{result.text}</p>
        <Listed title="还要你自己做" items={result.steps ?? []} />
      </div>
    );
  if (outcomeUnknown(result.error)) return <Unknown error={result.error} />;
  return explain?.(result.error) ?? <ErrorNotice error={result.error} />;
}

export function Unknown({ error }: { error: unknown }) {
  const { detail } = describeError(error);
  // The push began; only the private repository knows how it ended.
  if (error instanceof ServiceError && error.details.publication === "unknown")
    return (
      <div className="notice error" role="alert">
        <strong>
          {error.code === "cancelled" ? "已取消；" : ""}
          还不能确定有没有推上去，下次同步会核对
        </strong>
        <p>
          {mergedText(error.details)}
          本机的改动都还在。下次同步会先查私有仓，已经推上去的不会再推一遍。
        </p>
        {detail && (
          <details>
            <summary>排查信息</summary>
            <pre>{detail}</pre>
          </details>
        )}
      </div>
    );
  return (
    <div className="notice error" role="alert">
      <strong>结果未知：不知道这次改动有没有生效</strong>
      <p>
        可能已经做了一部分，也可能什么都没做。先不要重做：点右上角「刷新」，对照刷新后的状态再决定。
      </p>
      {detail && (
        <details>
          <summary>排查信息</summary>
          <pre>{detail}</pre>
        </details>
      )}
    </div>
  );
}

const READ: Method[] = ["sync.held", "sync.check", "device.list"];
const NETWORK: Method[] = [
  ...(["sync.run", "sync.resolve", "sync.repair", "sync.rebuild"] as const),
  ...(["repo.remote", "secret.publish", "secret.forget"] as const),
  ...(["device.request", "device.approve", "device.revoke"] as const),
  "recovery.create",
];
/**
 * Shows the controls when the service can do it here, and otherwise says why it cannot; a list
 * says it once above its rows and keeps the rows `quiet`.
 */
export function Can({
  method,
  quiet,
  children,
}: {
  method: Method;
  quiet?: boolean;
  children?: ReactNode;
}) {
  const { can } = useConnection();
  const state = can(method);
  if (state === "ready") return children;
  if (quiet) return null;
  if (state === "not_provided") return <NotYet>{OPERATIONS[method]}。</NotYet>;
  const flags = READ.includes(method)
    ? "--allow-admin"
    : NETWORK.includes(method)
      ? "--allow-admin、--allow-writes 和 --allow-network"
      : "--allow-admin 和 --allow-writes";
  return (
    <p className="muted">
      网页没有开启「{OPERATIONS[method]}」需要的权限。重启 Continuo Web 并加上{" "}
      {flags}，或者打开 Continuo App。
    </p>
  );
}

/** What the service of this version does not tell yet. */
export function Unseen({ children }: { children: ReactNode }) {
  return <p className="muted">{children}这一版还看不到。</p>;
}
