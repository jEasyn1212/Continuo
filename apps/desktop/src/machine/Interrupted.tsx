import {
  call,
  Effects,
  ErrorNotice,
  Fold,
  OPERATIONS,
  Panel,
  PathText,
  patient,
  useConnection,
  useLoad,
  type Method,
} from "../common";
import { useChange } from "./change";
import { Outcome, WritesOff } from "./parts";
import type { Interruption, MachineStatus, Settled } from "./types";

const named = (method: string | undefined) => {
  const name = method && OPERATIONS[method as Method];
  return name ? `「${name}」` : "";
};

const Paths = ({ rows }: { rows: { path: string }[] }) => (
  <ul className="files">
    {rows.map(({ path }) => (
      <li key={path}>
        <PathText path={path} />
      </li>
    ))}
  </ul>
);

/**
 * A write that stopped halfway: what it did, what it met and what it did not reach, before
 * anything is touched again. It comes first, since every other write waits for it.
 */
export function Interrupted({
  status,
  round,
  reread,
}: {
  status: MachineStatus | undefined;
  round: number;
  reread: () => void;
}) {
  const stopped = status?.interrupted;
  const change = useChange(reread, status && [stopped]);
  if (!stopped && !change.busy && !change.result) return null;
  return (
    <Panel
      title="中断的写入"
      aside={stopped && <span className="tag warn">等你处理</span>}
    >
      <Outcome change={change} />
      {stopped && <Left round={round} change={change} />}
    </Panel>
  );
}

function Left({
  round,
  change,
}: {
  round: number;
  change: ReturnType<typeof useChange>;
}) {
  const { can } = useConnection();
  const { data, error, loading, reload } = useLoad(`recover#${round}`, () =>
    patient(() => call<Interruption>("local.recover_preview")),
  );
  if (loading) return <p role="status">正在核对写到了哪里…</p>;
  if (error)
    return <ErrorNotice error={error} retry={reload} retryLabel="重新核对" />;
  if (!data?.plan) return null;
  const rows = (state: Interruption["files"][number]["state"]) =>
    data.files.filter((file) => file.state === state);
  const [written, changed, rest] = [
    rows("written"),
    rows("changed"),
    rows("not_written"),
  ];
  return (
    <>
      <div className="notice error" role="alert">
        <strong>上次{named(data.method)}写到一半停了</strong>
        <p>
          {data.complete
            ? data.files.length > 0
              ? "文件都已经写好，只差最后的记录。确认以后补上记录，不改文件。"
              : "没有写到一半的文件，确认以后把记录收好。"
            : "处理好以前，别的写入都先不做，下面各个落点的状态也不准。"}
        </p>
      </div>
      {!data.complete && written.length > 0 && (
        <>
          <h3>已经写了，会恢复成写入以前的样子</h3>
          <Paths rows={written} />
        </>
      )}
      {changed.length > 0 && (
        <>
          <h3>被别的程序改过，按现在的样子留着</h3>
          <Paths rows={changed} />
          <p className="muted">
            {data.moved?.length
              ? "写到一半的文件夹被移走或换掉了。把原来的放回去再点「重新核对」，就能一起恢复；不放回去，Continuo 就不动它。"
              : "想换回写入以前的内容，把文件改回去再点「重新核对」。留着的，以后在它的落点里当成本机改动处理。"}
          </p>
        </>
      )}
      {rest.length > 0 && (
        <Fold title={`还没写到的 ${rest.length} 个，不用动`}>
          <Paths rows={rest} />
        </Fold>
      )}
      <Effects effects={data.effects ?? []} />
      <div className="actions">
        {can("local.recover") === "ready" && (
          <button
            type="button"
            className="primary"
            disabled={change.busy}
            onClick={() =>
              void change.run<Settled>(
                "local.recover",
                { plan: data.plan },
                (done) => <Done done={done} />,
              )
            }
          >
            {data.complete
              ? "补上记录"
              : changed.length > 0
                ? "恢复其他的，留着改过的"
                : "恢复成写入以前"}
          </button>
        )}
        <button type="button" disabled={change.busy} onClick={reload}>
          重新核对
        </button>
      </div>
      {can("local.recover") !== "ready" && <WritesOff />}
    </>
  );
}

function Done({ done }: { done: Settled }) {
  return (
    <>
      <strong>
        {done.restored.length > 0
          ? `中断的写入收好了，恢复了 ${done.restored.length} 处`
          : "中断的写入收好了"}
      </strong>
      {done.kept.length > 0 && (
        <>
          <p>按现在的样子留着，在它们的落点里再决定要不要收进知识库：</p>
          <Paths rows={done.kept.map((path) => ({ path }))} />
        </>
      )}
      <p>
        {done.finished
          ? "要写的内容上次就写好了，这次没有改文件。"
          : "没有写进去的，重新做一次原来那一步就好。"}
      </p>
    </>
  );
}
