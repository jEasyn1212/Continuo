import { useState } from "react";
import {
  ReadsAlong,
  call,
  LandingLabel,
  type LocalProgram,
  type Programs,
  Listed,
  BeforeReleases,
  type Releasable,
  type Released,
  releaseItems,
  ReleaseMany,
  ReleaseProgram,
  settle,
  type ReleaseRow,
  useLocalAction,
  useNames,
  usePrograms,
  useReleased,
  useShell,
  useTitle,
} from "../common";
import { dependentKey } from "./labels";
import type { Dependent, Progress, Update } from "./progress";
import { Ended, Needs, useChange, useFresh } from "./steps";
import type { SyncRun } from "./types";

interface Secrets extends Releasable {
  published: string[];
  uses?: Use[];
}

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
    call<Secrets>("secret.list"),
  );
  const run = useLocalAction();
  const change = useChange();
  const released = useReleased();
  const programs = usePrograms(secrets.data?.uses);
  const [ended, setEnded] = useState<ReturnType<typeof released>>();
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
  // What this wizard wrote; the page of the devices has the others too.
  const about = (row: ReleaseRow) => (d: Dependent) =>
    d.connection === row.entry &&
    [row.target, ...row.with].includes(d.target) &&
    row.ids.includes(d.secret);
  const mine = (row: ReleaseRow) => progress.connections.some(about(row));
  const list = {
    ...secrets.data,
    again: secrets.data?.again?.filter(mine),
    alone: secrets.data?.alone?.filter(mine),
    first: secrets.data?.first?.filter(mine),
  };
  const together = [
    ...(list.again ?? []),
    ...(list.alone ?? []),
    ...(list.first ?? []),
  ];
  const rest = progress.connections.filter(
    (d) => !together.some((row) => about(row)(d)),
  );
  const mark = (keys: string[]) =>
    update((old) => ({ granted: [...new Set([...old.granted, ...keys])] }));
  const release = (rows: ReleaseRow[], again: boolean) => {
    setEnded(undefined);
    void change.go(
      () => run<Released>("secret.grant_again", releaseItems(rows, programs)),
      (done) => {
        settle(rows, done, programs);
        setEnded(released(done, again));
        mark(
          done.results
            .filter((row) => row.status === "已放行")
            .flatMap(({ target, targets, entry, ids = [] }) =>
              [target, ...(targets ?? [])].flatMap((target) =>
                ids.map((secret) =>
                  dependentKey({
                    ...{ target, agent: "", connection: entry, secret },
                  }),
                ),
              ),
            ),
        );
      },
    );
  };
  const one = ({
    program,
    with: others,
    ...use
  }: {
    id: string;
    target: string;
    entry: string;
    with?: string[];
    program?: LocalProgram | null;
  }) => {
    setEnded(undefined);
    void change.go(
      () =>
        run<{ targets?: string[] }>("secret.grant", {
          ...use,
          ...programs.params({ target: use.target, program }),
        }),
      (done) => {
        programs.choose({ ...use, with: others, program }, null);
        mark(
          [use.target, ...(done?.targets ?? [])].map((target) =>
            dependentKey({
              ...{ target, agent: "", connection: use.entry, secret: use.id },
            }),
          ),
        );
      },
    );
  };
  return (
    <Needs methods={["secret.grant"]}>
      <p>
        这些连接要用密钥。核对去向再放行，密钥才会写进那个 agent
        的配置；没放行之前，连接不能用。
      </p>
      <BeforeReleases
        list={list}
        busy={change.busy}
        sync={() => {
          setEnded(undefined);
          void change.go(() => run<SyncRun>("sync.run"));
        }}
      />
      <ReleaseMany
        list={list}
        busy={change.busy}
        release={release}
        alone={one}
        programs={programs}
      />
      {ended && (
        <div className="notice" role="status">
          <p>{ended.text}</p>
          <Listed title="这些没有放行" items={ended.failed} />
        </div>
      )}
      <Ended
        change={change}
        now="没有显示放行成功的连接，先当作不能用。重新放行一次是安全的。"
      />
      {rest.length > 0 && (
        <ul className="ob-items" aria-label="其余的连接">
          {rest.map((d) => (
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
              programs={programs}
              wait={!!(list.sync_first || list.held_back)}
              update={update}
            />
          ))}
        </ul>
      )}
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
  program?: LocalProgram | null;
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
  programs,
  wait,
  update,
}: {
  dependent: Dependent;
  granted: boolean;
  /** Nothing can be released yet: `BeforeReleases` says why. */
  wait: boolean;
  /** Its row in `secret.list`. */
  use?: Use;
  programs: Programs;
  update: Update;
}) {
  const run = useLocalAction();
  const change = useChange();
  const title = useTitle();
  const nameOf = useNames();
  const { target, agent, secret } = dependent;
  const connection = nameOf("mcp", dependent.connection);
  const place = {
    ...{ target, entry: dependent.connection },
    ...{ with: use?.with, program: use?.program },
  };
  const barred = programs.barred(place);
  return (
    <li aria-label={`${connection}，${title(target)}`}>
      <div className="ob-head">
        <span>
          <strong>{connection}</strong>{" "}
          <LandingLabel agent={agent} landing={target} />
        </span>
        {granted && !programs.edit(place) ? (
          <span className="tag done">
            {use?.status === "recorded" ? "已记下" : "上次在这里放行过"}
          </span>
        ) : barred ? (
          <span className="tag warn">放行不了</span>
        ) : (
          <button
            type="button"
            disabled={
              change.busy ||
              wait ||
              !programs.ready(place) ||
              (granted && !programs.changed(place))
            }
            onClick={() =>
              void change.go(
                () =>
                  run("secret.grant", {
                    id: secret,
                    target,
                    entry: dependent.connection,
                    ...programs.params(place),
                  }),
                (done) => {
                  const { targets = [] } = (done ?? {}) as {
                    targets?: string[];
                  };
                  const all = new Set([target, ...targets]);
                  programs.choose(place, null);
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
            {granted ? "重新放行" : "放行"}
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
      <ReadsAlong
        use={use?.program?.error ? { ...use, why: undefined } : use}
      />
      <ReleaseProgram
        of={place}
        name={connection}
        programs={programs}
        busy={change.busy}
        released={granted}
      />
      <Ended
        change={change}
        now="这个连接还没有显示放行成功，先当作不能用。重新放行一次是安全的。"
      />
    </li>
  );
}
