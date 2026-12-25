import {
  byWaiting,
  type CodeChange,
  ErrorNotice,
  Fold,
  oneLine,
  useShell,
} from "../common";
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

/** `apply` after this machine's choices changed: what waits now; no file was written yet. */
export interface Round {
  held?: {
    item: string;
    base: string | null;
    candidate: string | null;
    new?: boolean;
    reasons?: { reason: string }[];
    unreachable?: object;
  }[];
  code_changes?: CodeChange[] | null;
  /** Landings nobody applied or took over on this computer yet. */
  not_started?: string[];
  /** Landings an earlier tool writes in again: left alone until that is gone. */
  written_back?: string[];
  error?: { code: string; message: string };
  /** Folders a landing left with something still in them. */
  left?: { target: string; home: string; removable: boolean }[];
}
/** The choice is made; what it changes in the agents is decided next, and nothing is yet. */
export function NextStep({
  title,
  apply,
}: {
  title: string;
  apply: Round | null | undefined;
}) {
  const { openPage } = useShell();
  // What was waiting before is not of this change.
  const sorted = byWaiting(apply?.held, apply?.code_changes);
  const [waiting, version, parked] = [
    sorted.decide,
    sorted.version,
    sorted.parked,
  ].map((rows) => rows.filter((h) => h.new !== false));
  const going = waiting.filter((h) => h.candidate === null).length;
  return (
    <>
      <strong>{title}</strong>
      {apply?.error && (
        <p>
          会改哪些内容还没算出来。同步一次就会列出来，在那之前什么都不会移除。
        </p>
      )}
      {waiting.length > 0 && (
        <p>
          有 {waiting.length} 项等你决定
          {going > 0 && `，其中 ${going} 项接受以后会从 agent 里移除`}。
        </p>
      )}
      {version.length > 0 && (
        <p>
          有 {version.length} 项因为 agent
          的版本先不写，不用你决定，怎么处理见这个落点的说明。
        </p>
      )}
      {parked.length > 0 && (
        <p>
          有 {parked.length}{" "}
          项因为有个位置现在读写不了先不写，不用你决定，是哪个位置见这个落点的说明。
        </p>
      )}
      {!!apply?.not_started?.length && (
        <p>还没写过的落点请在上面看过差异，再写入。</p>
      )}
      {!!apply?.written_back?.length && (
        <p>旧工具又写过文件的落点先不自动写，怎么处理写在最上面。</p>
      )}
      {!!apply?.left?.length && (
        <p>
          有落点离开以后，还留着一些内容，列在下面的「离开布局后留下的内容」里。
        </p>
      )}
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
