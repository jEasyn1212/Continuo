import { useState } from "react";
import {
  byWaiting,
  ErrorNotice,
  outcomeUnknown,
  ServiceError,
  Unknown,
  useLocalAction,
  useSettled,
  useShell,
  PathText,
  Said,
  useTitle,
  type LocalOutcome,
  type Method,
  oneLine,
} from "../common";
import { StillPlain } from "./StillPlain";
import type { Encrypted, Preview, Written } from "./types";
import { landingName } from "./Impact";

type Result = { kind: "elsewhere" } | { kind: "failed"; error: unknown };
export interface Acting {
  busy: boolean;
  /** Why the last change has no receipt; `null` after a finished or a cancelled one. */
  result: Result | null;
  clear: () => void;
  run: <T>(
    method: Method,
    params: Record<string, unknown>,
  ) => Promise<LocalOutcome<T>>;
}
/**
 * One change at a time, from a preview the person has just seen. `reread` runs whenever what
 * is on screen may be out of date afterwards: done, failed (a step may have been kept, or the
 * answer was lost) and stale. `about` is what the page shows of the thing that is changed
 * (`useSettled`).
 */
export function useActing(reread: () => void, about?: unknown): Acting {
  const action = useLocalAction();
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Result | null>(null);
  useSettled(result?.kind === "elsewhere", about, () => setResult(null));
  return {
    busy,
    result,
    clear: () => setResult(null),
    async run<T>(method: Method, params: Record<string, unknown>) {
      setBusy(true);
      setResult(null);
      const outcome = await action<T>(method, params);
      setBusy(false);
      if (outcome.status === "elsewhere") setResult({ kind: "elsewhere" });
      if (outcome.status === "failed")
        setResult({ kind: "failed", error: outcome.error });
      if (outcome.status !== "cancelled" && outcome.status !== "elsewhere")
        reread();
      return outcome;
    },
  };
}

/** Why there is no receipt. */
export function Unfinished({ acting }: { acting: Acting }) {
  const { result } = acting;
  if (!result) return null;
  if (result.kind === "failed")
    return (
      <div>
        {outcomeUnknown(result.error) ? (
          <Unknown error={result.error} />
        ) : (
          <ErrorNotice error={result.error} />
        )}
        {result.error instanceof ServiceError && (
          <Permissions of={result.error.details} />
        )}
        <p className="muted">已经重新读取，请以现在显示的内容为准。</p>
      </div>
    );
  return (
    <div className="notice" role="status">
      <p>还没有做改动。在 App 或终端里确认完以后，回到这里点「刷新」。</p>
      <button type="button" onClick={acting.clear}>
        知道了
      </button>
    </div>
  );
}

export interface Done {
  /** What was done, e.g. 「护栏」改好了. */
  what: string;
  /** Absent for encryption, which publishes by itself. */
  written?: Written;
  note?: string;
  /** Of an encryption: what became of the files other accounts could read. */
  encrypted?: Encrypted;
  /** What the person had seen; names the landings. */
  preview?: Preview;
}
const LEFT: Record<string, string> = {
  edited: "确认以后它变了，所以没有动",
  denied: "没有权限改它",
};
function Permissions({ of }: { of: Encrypted }) {
  const { tightened = [], not_tightened: open = [] } = of;
  return (
    <>
      {tightened.length > 0 && (
        <>
          <p>这些文件已经改成只有你的账户能读：</p>
          <ul className="bullets" aria-label="已经改成只有你能读的文件">
            {tightened.map((path) => (
              <li key={path}>
                <PathText path={path} />
              </li>
            ))}
          </ul>
        </>
      )}
      {open.length > 0 && (
        <>
          <p className="warn-text">
            这些文件别的账户还能读。处理完原因，到「本机应用」里写入一次，就会改成只有你的账户能读：
          </p>
          <ul className="bullets" aria-label="别的账户还能读的文件">
            {open.map(({ path, reason, why }) => (
              <li key={path}>
                <PathText path={path} />{" "}
                <small>
                  {why ? oneLine(why) : (LEFT[reason] ?? "没有成功")}
                </small>
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}

/**
 * After a change: where it is now and where it is not yet, each from what the service reported.
 */
export function Receipt({
  done: { what, written, note, encrypted, preview },
  onClose,
}: {
  done: Done;
  onClose: () => void;
}) {
  const { openPage, sync } = useShell();
  const title = useTitle();
  const names = new Map(
    preview?.targets.map((t) => [t.target, landingName(t)]) ?? [],
  );
  const landings = (list: string[]) =>
    [...new Set(list)].map((t) => names.get(t) ?? title(t)).join("、");
  // What waited before is not of this encryption.
  const sealed = byWaiting(
    encrypted?.apply?.held,
    encrypted?.apply?.code_changes,
  ).decide.filter((h) => h.new);
  if (!written)
    return (
      <div className="notice" role="status">
        <strong>{what}</strong>
        {note && encrypted ? (
          <StillPlain text={note} done />
        ) : (
          note && (
            <p>
              <Said text={note} />
            </p>
          )
        )}
        {encrypted && <Permissions of={encrypted} />}
        {sealed.length > 0 && (
          <>
            <p>
              {landings(sealed.map((h) => h.key.target))}
              的文件要换，先等你确认。在那之前 agent 读的还是原来的。
            </p>
            <button
              type="button"
              className="primary"
              onClick={() => openPage("sync", "waiting")}
            >
              去同步页确认
            </button>
          </>
        )}
        {encrypted?.apply?.error && (
          <>
            <p>加密成功了，但写进 agent 那一步没有完成，下次同步会再试。</p>
            <details>
              <summary>排查信息</summary>
              <pre>
                {encrypted.apply.error.message} ({encrypted.apply.error.code})
              </pre>
            </details>
            <button type="button" onClick={() => openPage("sync")}>
              去同步
            </button>
          </>
        )}
        <button type="button" onClick={onClose}>
          知道了
        </button>
      </div>
    );
  // The round after a save also reports whatever was already waiting on this machine.
  const items = preview && new Set(preview.targets.flatMap((t) => t.items));
  const mine = (key: { target: string; slot: string; id: string }) =>
    !items || items.has(`${key.target}:${key.slot}:${key.id}`);
  const wrote = written.apply?.applied ?? [];
  const {
    decide: waiting,
    version,
    parked,
  } = byWaiting(written.apply?.held, written.apply?.code_changes);
  const applied = wrote.filter(mine);
  const abandoned = (preview?.targets ?? [])
    .filter((t) => t.reasons.some((r) => r.reason === "abandoned"))
    .filter((t) =>
      written.apply?.unreachable?.some((u) => u.target === t.target),
    )
    .map((t) => t.target);
  const held = waiting.filter((h) => h.new ?? mine(h.key)).map((h) => h.key);
  const landingsOfMine = (rows: typeof waiting) =>
    rows.filter((h) => h.new ?? mine(h.key)).map((h) => h.key.target);
  const stopped = landingsOfMine(version.filter((h) => !h.tied));
  const barred = landingsOfMine(parked.filter((h) => !h.tied));
  // What runs the same copy of the code as those can only be written with them.
  const tied = landingsOfMine([...version, ...parked].filter((h) => h.tied));
  const earlier = waiting.length - held.length;
  const caughtUp = wrote.length - applied.length;
  if (!written.written)
    return (
      <div className="notice" role="status">
        <p>内容和库里的一样，没有新的改动。</p>
        <button type="button" onClick={onClose}>
          知道了
        </button>
      </div>
    );
  return (
    <div className="notice library-receipt" role="status">
      <strong>{what}</strong>
      <ul>
        <li>
          <span className="tag done">已存到本机</span>
          <span>存进了这台电脑上的知识库。</span>
        </li>
        {applied.length > 0 && (
          <li>
            <span className="tag done">已写进 agent</span>
            <span>
              {landings(applied.map((a) => a.target))}
              。在 agent 里开新会话才会读到。
            </span>
          </li>
        )}
        {held.length > 0 && (
          <li>
            <span className="tag warn">等你确认</span>
            <span>
              还没写进 {landings(held.map((h) => h.target))}
              ，在那之前 agent 读到的是旧内容。
            </span>
            <button
              type="button"
              onClick={() =>
                openPage(
                  "sync",
                  "waiting",
                  `${held[0].target}:${held[0].slot}:${held[0].id}`,
                )
              }
            >
              去同步页确认
            </button>
          </li>
        )}
        {stopped.length > 0 && (
          <li>
            <span className="tag">先不写</span>
            <span>
              因为 agent 的版本，还没写进 {landings(stopped)}
              ，不用你确认。怎么处理见「本机应用」。
            </span>
          </li>
        )}
        {abandoned.length > 0 && (
          <li>
            <span className="tag warn">没有写进 agent</span>
            <span>{landings(abandoned)} 已放弃过，要重新接管才会继续写。</span>
            <button type="button" onClick={() => openPage("machine")}>
              看本机应用
            </button>
          </li>
        )}
        {barred.length > 0 && (
          <li>
            <span className="tag">先不写</span>
            <span>
              有个位置现在读写不了，还没写进 {landings(barred)}
              ，不用你确认。是哪个位置、怎么处理见「本机应用」。
            </span>
          </li>
        )}
        {tied.length > 0 && (
          <li>
            <span className="tag">先不写</span>
            <span>
              用同一份代码的只能一起换，所以也还没写进 {landings(tied)}
              ，不用你确认。
            </span>
          </li>
        )}
        {caughtUp > 0 && (
          <li>
            <span className="tag">顺带写入</span>
            <span>之前还没生效的 {caughtUp} 项也一起写进了 agent。</span>
          </li>
        )}
        {earlier > 0 && (
          <li>
            <span className="tag warn">之前的改动</span>
            <span>还有 {earlier} 项在等你确认，和这次保存无关。</span>
            {!held.length && (
              <button type="button" onClick={() => openPage("sync", "waiting")}>
                去同步页确认
              </button>
            )}
          </li>
        )}
        {written.apply?.error && (
          <li>
            <span className="tag warn">还没写进 agent</span>
            <span>
              存好了，但写入那一步没有完成，下次同步会再试。
              <details>
                <summary>排查信息</summary>
                <pre>
                  {written.apply.error.message} ({written.apply.error.code})
                </pre>
              </details>
            </span>
            <button type="button" onClick={() => openPage("machine")}>
              看本机应用
            </button>
          </li>
        )}
        {!applied.length &&
          !held.length &&
          !stopped.length &&
          !abandoned.length &&
          !barred.length &&
          !tied.length &&
          !written.apply?.error && (
            <li>
              <span className="tag">没有写进 agent</span>
              <span>
                {preview?.unresolved?.length
                  ? `有 ${preview.unresolved.length} 个落点暂时算不出影响，其他落点不用更新。`
                  : written.apply?.written_back?.length
                    ? "旧工具又写了 agent 的文件，先不自动写。怎么处理写在本机应用页最上面。"
                    : written.apply?.not_started?.length
                      ? "还没有写进过的 agent，应用或接管以后才会自动更新。"
                      : "这台电脑上没有落点因为这次改动要更新。"}
              </span>
            </li>
          )}
        {sync?.unpushed !== 0 && (
          <li>
            <span className="tag warn">还没推送</span>
            <span>其他设备还看不到这次改动。</span>
            <button type="button" onClick={() => openPage("sync")}>
              去推送
            </button>
          </li>
        )}
      </ul>
      <button type="button" onClick={onClose}>
        知道了
      </button>
    </div>
  );
}
