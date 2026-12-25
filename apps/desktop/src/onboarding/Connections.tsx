import {
  ReadsAlong,
  call,
  LandingLabel,
  useLocalAction,
  useNames,
  useShell,
  useTitle,
} from "../common";
import { dependentKey } from "./labels";
import type { Dependent, Progress, Update } from "./progress";
import { Ended, Needs, useChange, useFresh } from "./steps";

/** Connections that wait for a secret: release each one, or say plainly what will not work. */
export function Connections({
  progress,
  update,
  locked,
  unlock,
}: {
  progress: Progress;
  update: Update;
  /** This machine cannot open the secrets. */
  locked: boolean;
  unlock?: () => void;
}) {
  const { sync } = useShell();
  const nameOf = useNames();
  const title = useTitle();
  const secrets = useFresh(sync ? `secrets@${sync.head}` : null, () =>
    call<{ published: string[]; uses?: Use[] }>("secret.list"),
  );
  const waiting = progress.connections.filter(
    (d) => !progress.granted.includes(dependentKey(d)),
  );
  if (!progress.connections.length)
    return (
      <p>
        {secrets.data?.published.length
          ? `库里有 ${secrets.data.published.length} 个密钥，但在这里没有看到哪个连接要用。请到「本机应用」里核对。`
          : "没有要用密钥的连接，不用处理。"}
      </p>
    );
  if (locked)
    return (
      <>
        <p>
          <strong>这些连接暂时不能用：</strong>
          它们要用加密的密钥，这台电脑还打不开。其他内容不受影响。
        </p>
        <ul className="rows" aria-label="暂时不能用的连接">
          {byConnection(waiting).map(([connection, agents]) => (
            <li key={connection}>
              <strong>{nameOf("mcp", connection)}</strong>
              <span className="muted">{agents.map(title).join("、")}</span>
            </li>
          ))}
        </ul>
        {unlock && (
          <div className="actions">
            <button type="button" onClick={unlock}>
              现在输入恢复口令
            </button>
          </div>
        )}
      </>
    );
  return (
    <Needs methods={["secret.grant"]}>
      <p>
        这些连接要用密钥。逐个核对去向再放行，密钥才会写进那个 agent
        的配置；没放行之前，连接不能用。
      </p>
      <ul className="ob-items" aria-label="要放行的连接">
        {progress.connections.map((d) => (
          <Release
            key={dependentKey(d)}
            dependent={d}
            granted={progress.granted.includes(dependentKey(d))}
            use={secrets.data?.uses?.find(
              (use) =>
                use.id === d.secret &&
                use.entry === d.connection &&
                use.target === d.target,
            )}
            update={update}
          />
        ))}
      </ul>
    </Needs>
  );
}

interface Use {
  id: string;
  target: string;
  entry?: string;
  status?: string;
  /** Other landings that read the same file, also those without this connection. */
  with?: string[];
  /** See `SecretList`. */
  beside?: string[];
  newcomers?: string[];
  why?: string;
}

export const byConnection = (dependents: Dependent[]) => {
  const all = new Map<string, Set<string>>();
  for (const d of dependents)
    all.set(d.connection, (all.get(d.connection) ?? new Set()).add(d.target));
  return [...all].map(([c, agents]) => [c, [...agents]] as const);
};

function Release({
  dependent,
  granted,
  use,
  update,
}: {
  dependent: Dependent;
  granted: boolean;
  /** Its row in `secret.list`. */
  use?: Use;
  update: Update;
}) {
  const run = useLocalAction();
  const change = useChange();
  const title = useTitle();
  const nameOf = useNames();
  const { target, agent, secret } = dependent;
  const connection = nameOf("mcp", dependent.connection);
  return (
    <li aria-label={`${connection}，${title(target)}`}>
      <div className="ob-head">
        <span>
          <strong>{connection}</strong>{" "}
          <LandingLabel agent={agent} landing={target} />
        </span>
        {granted ? (
          <span className="tag done">
            {use?.status === "recorded" ? "已记下" : "上次在这里放行过"}
          </span>
        ) : (
          <button
            type="button"
            disabled={change.busy}
            onClick={() =>
              void change.go(
                () =>
                  run("secret.grant", {
                    id: secret,
                    target,
                    entry: dependent.connection,
                  }),
                (done) => {
                  const { targets = [] } = (done ?? {}) as {
                    targets?: string[];
                  };
                  const all = new Set([target, ...targets]);
                  update((old) => ({
                    granted: [
                      ...new Set([
                        ...old.granted,
                        ...[...all].map((t) =>
                          dependentKey({ ...dependent, target: t }),
                        ),
                      ]),
                    ],
                  }));
                },
              )
            }
          >
            放行
          </button>
        )}
      </div>
      {use?.status === "recorded" && (
        <p className="muted">
          还没写进配置：应用或接管这个落点时一起写，那时的确认里会列出来。
        </p>
      )}
      {!granted && use?.status === "lapsed" && (
        <p className="warn-text">
          换了布局，密钥发布了新值，或者连接、读它的 agent
          有了变化，要重新放行；在那之前，agent 文件里原来的密钥还在。
        </p>
      )}
      {!granted && !!use?.with?.length && (
        <p className="muted">
          {use.with.map(title).join("、")}{" "}
          也读得到这个文件，其中用这条连接的会一起放行。
        </p>
      )}
      <ReadsAlong use={use} />
      <Ended
        change={change}
        now="这个连接还没有显示放行成功，先当作不能用。重新放行一次是安全的。"
      />
    </li>
  );
}
