import { useState } from "react";
import {
  BeforeReleases,
  ErrorNotice,
  noReleaseRecord,
  oneLine,
  ReadsAlong,
  releaseItems,
  Said,
  secretName,
  settle,
  useConnection,
  useNames,
  usePrograms,
  useReleased,
  type Programs,
  type ReleaseRow,
  type Released,
} from "../../common";
import {
  useConfigName,
  useConfigs,
  useEntry,
  useLibrary,
  useMachine,
  useRefresh,
  useSecrets,
  type Item,
} from "../../data";
import {
  Back,
  Bones,
  Button,
  Choice,
  Fold,
  Head,
  PathText,
  Reused,
  Route,
  TextButton,
  type Stop,
} from "../../design";
import type { Entry } from "../../common/entry/types";
import { destination, toForm } from "../../common/entry/connection";
import { to } from "../../shell/route";
import { Can, Outcome, useChange } from "../../common/sync/change";
import type { Revoked, RunReport, SecretList } from "../../common/sync/model";
import { runText } from "../../common/sync/runText";

type Use = NonNullable<SecretList["uses"]>[number];
type Place = Pick<Use, "target" | "entry" | "program" | "with">;
type Granted = { targets?: string[]; status?: string };

// Renewals carry reason codes. Older and first-use rows may only have a message.
function permissionsChanged(row: ReleaseRow) {
  return "because" in row && Array.isArray(row.because)
    ? row.because.includes("permissions")
    : row.message.includes("权限不再是只有你能读");
}
const matches = (a: Place, b: Place) =>
  a.entry === b.entry &&
  (a.target === b.target || !!a.with?.includes(b.target));

// secret.list 给出的写入说明没有单独的路径字段。只拆已知的两种写法，其他原样展示。
function writePlace(line: string) {
  const direct = /^放在(.+?)；密钥写进 (.+)，这个文件只有你的账户能读$/.exec(
    line,
  );
  if (direct) {
    const [, slot, path] = direct;
    const env = /^环境变量 ([A-Za-z_][A-Za-z0-9_]*)$/.exec(slot);
    return {
      path,
      note:
        (env ? "放在 " + env[1] + " 里" : "放在" + slot) + "，只有你的账户能读",
    };
  }
  const indirect = /^放在(.+?)；(.+) 里只写环境变量名 (.+)，不写密钥$/.exec(
    line,
  );
  if (indirect)
    return {
      path: indirect[2],
      note:
        "用在" +
        indirect[1] +
        "，文件里只写环境变量名 " +
        indirect[3] +
        "，不写密钥",
    };
  return { path: null, note: line };
}

/** 同一文件的配置一起处理。仅读到文件的也要告诉人。 */
export function KeyRoute({
  use,
  ids,
  entry,
  row,
  programs,
}: {
  use: Place;
  ids: string[];
  entry?: Entry;
  row?: ReleaseRow;
  programs?: Programs;
}) {
  const { data } = useSecrets();
  const { data: machine } = useMachine();
  const name = useNames(),
    title = useConfigName();
  const { program } = use;
  const form = entry?.fields ? toForm(entry.fields) : null;
  const path = programs ? programs.pathOf(use) : program?.selected;
  const destinations = row?.writes?.map(writePlace) ?? [];
  const paths = destinations.flatMap((d) => (d.path ? [d.path] : []));
  const files = [
    ...new Set(
      paths.length
        ? paths
        : machine?.targets
            ?.find((t) => t.target === use.target)
            ?.regions.filter((r) =>
              r.candidates?.some((c) => c.kind === "mcp" && c.id === use.entry),
            )
            .map((r) => r.region.path),
    ),
  ];
  const only =
    row?.only_read ??
    (use.with ?? []).filter(
      (t) =>
        !data?.uses?.some(
          (u) => u.entry === use.entry && u.target === t && ids.includes(u.id),
        ),
    );
  const users = [
    use.target,
    ...(use.with ?? []).filter((t) => !only.includes(t)),
  ];
  const stops: Stop[] = [
    {
      what: ids
        .map((id) =>
          secretName(id, data?.uses, name).replace(
            /^导入的密钥/,
            "收进来的密钥",
          ),
        )
        .join("、"),
      fact: "密钥，只显示名字",
    },
    {
      what: files.length
        ? files.map((file) => (
            <span className="mcp-line" key={file}>
              <PathText path={file} />
            </span>
          ))
        : "文件路径还不知道，下一步再核对",
      fact: (
        <>
          {users.map(title).join("、")}
          {users.length > 1 ? " 共用这个文件" : " 的配置文件"}
          {destinations.map(({ path, note }, i) =>
            path ? (
              <span key={i}>，{oneLine(note)}</span>
            ) : (
              <span key={i} className="mcp-line mark">
                <Said text={note} />
              </span>
            ),
          )}
          {only.length > 0 && (
            <span className="mcp-line mark">
              {only.map(title).join("、")} 没有这条连接，也读得到密钥
            </span>
          )}
          {row?.beside?.map((line, i) => (
            <span key={i} className="mcp-line mark">
              <Said text={line} />
            </span>
          ))}
        </>
      ),
    },
  ];
  if (program) {
    stops.push({
      what: path ? (
        <PathText path={path} />
      ) : (
        "还没选用哪个 " + oneLine(program.command)
      ),
      fact: "启动时把密钥交给它",
      mono: !!path,
    });
    if (program.warnings.length) {
      const download = program.warnings.some((w) => w.includes("下载"));
      const urls = program.args.filter((a) => /^https?:\/\//.test(a));
      const args = program.args
        .filter((a) => !urls.includes(a))
        .map(oneLine)
        .join(" ");
      stops.push({
        what: args || oneLine(program.command),
        mono: true,
        risk: download,
        fact: download
          ? "会从网上下载并运行代码。运行的代码也能看到密钥。以后代码变了不会再问你。"
          : program.warnings.map((line, i) => (
              <span key={i} className="mcp-line">
                <Said text={line} />
              </span>
            )),
      });
      for (const url of urls)
        stops.push({
          what: oneLine(url),
          mono: true,
          fact: "程序参数里的网址，程序可能把密钥发到这里。",
        });
    }
  } else {
    const target = row ? row.to : form ? destination(form) : null;
    stops.push({
      what: target ? oneLine(target) : "还不知道交给谁",
      fact: !target
        ? "在本机确认时核对去向"
        : form?.transport === "stdio"
          ? "启动时交给这个程序"
          : "每次连接都发给它",
      mono: !!target,
    });
  }
  return (
    <div className="block">
      <Route stops={stops} />
      {program && (
        <Fold title="完整的命令">
          <pre className="src scroll">
            {oneLine(
              row?.to ??
                [program.command, ...program.args]
                  .map((a) => JSON.stringify(a))
                  .join(" "),
            )}
          </pre>
          {program.warnings.map((line, i) => (
            <p key={i}>
              <Said text={line} />
            </p>
          ))}
        </Fold>
      )}
    </div>
  );
}

function Program({
  place,
  programs,
  busy,
}: {
  place: Place;
  programs: Programs;
  busy: boolean;
}) {
  const p = place.program;
  if (!p || (p.fixed && !p.error)) return null;
  const selected = p.selected,
    edit = programs.edit(place),
    path = programs.pathOf(place);
  const options = [
    ...new Set([...(selected ? [selected] : []), ...p.candidates]),
  ];
  const own = edit?.own || !options.length;
  const choosing =
    !p.fixed && (!p.error || p.error_in === "program") && (!selected || !!edit);
  const others = programs.along(place);
  const name = place.target + "-" + place.entry;
  return (
    <div className="block">
      {p.error && !programs.changed(place) && (
        <p className="mark">
          <Said text={p.error} />
        </p>
      )}
      {!p.fixed && (!p.error || p.error_in === "program") && !choosing && (
        <div className="line wrap">
          <PathText path={selected!} />
          <TextButton
            disabled={busy}
            onClick={() =>
              programs.choose(place, { path: selected!, own: false })
            }
          >
            换成别的程序
          </TextButton>
        </div>
      )}
      {choosing && (
        <>
          <h2>交给哪个 {oneLine(p.command)}</h2>
          <div>
            {options.map((option) => (
              <Choice
                key={option}
                name={name}
                title={<span className="mono">{oneLine(option)}</span>}
                disabled={busy}
                checked={!own && path === option}
                onChange={() =>
                  programs.choose(place, { path: option, own: false })
                }
              />
            ))}
            {!!options.length && (
              <Choice
                title="都不是，自己填路径"
                name={name}
                checked={!!own}
                disabled={busy}
                onChange={() => programs.choose(place, { path: "", own: true })}
              />
            )}
            {own && (
              <>
                <input
                  className="in mono"
                  aria-label={"填 " + p.command + " 的完整路径"}
                  disabled={busy}
                  autoComplete="off"
                  placeholder="以 / 开头，比如 /opt/tools/bin/npx"
                  spellCheck={false}
                  value={edit?.path ?? ""}
                  onChange={(e) =>
                    programs.choose(place, { path: e.target.value, own: true })
                  }
                />
                {!!edit?.path.trim() && !path && (
                  <p className="mark">要写完整路径，以 / 开头。</p>
                )}
              </>
            )}
          </div>
          {!own && /^[a-zA-Z0-9_.-]+$/.test(p.command) && (
            <p className="sub">
              分不清？在终端里输入 <code>which {oneLine(p.command)}</code>
              ，平时用的是哪个就选哪个。
            </p>
          )}
          {!!others.length && (
            <p className="mid">
              {others.map(oneLine).join("、")}{" "}
              也用这个程序，会一起换。已经允许过的要重新允许。
            </p>
          )}
          {selected && (
            <div className="line wrap">
              现在用的是 <PathText path={selected} />
              <TextButton
                disabled={busy}
                onClick={() => programs.choose(place, null)}
              >
                不换了
              </TextButton>
            </div>
          )}
        </>
      )}
    </div>
  );
}

function revoked(done: Revoked | null) {
  const { changed, remains } = done ?? {};
  const did = changed
    ? "已经把写进去的那一处换回密钥名。"
    : changed === false
      ? "只取消了允许记录，没有改配置文件。"
      : "已收回。";
  if (remains === "no") return did + "文件里没有它的密钥了。";
  if (remains === "yes")
    return (
      did +
      "相同内容还留在文件里，没有动" +
      (changed ? "" : "，以后不再提醒") +
      "。"
    );
  return did + "没法确认文件里还有没有这个密钥，请打开看一眼。";
}

export function Access({
  row,
  mode,
  changeId,
}: {
  row?: Item;
  mode: "allow" | "revoke";
  changeId?: string;
}) {
  const id = row?.id;
  const { data: entry } = useEntry(
    "mcp",
    row?.encrypted || mode === "revoke" ? null : (id ?? null),
  );
  const keys = useSecrets(),
    list = keys.data;
  const { refresh } = useRefresh();
  const { connections } = useLibrary();
  const { configs } = useConfigs();
  const { can } = useConnection();
  const { data: machine, error: machineError } = useMachine();
  const title = useConfigName(),
    nameOf = useNames();
  const change = useChange(refresh, list);
  const programs = usePrograms(list?.uses);
  const released = useReleased();
  const [target, setTarget] = useState("");
  const [secret, setSecret] = useState("");
  const back = to("connections", ...(id ? [id] : []));
  const take = mode === "revoke";
  const existing = (list?.uses ?? [])
    .filter(
      (u) =>
        (id ? u.entry === id : !connections.some((c) => c.id === u.entry)) &&
        (!take || u.status !== "pending"),
    )
    .filter(
      (u, i, all) => all.findIndex((v) => v.id === u.id && matches(v, u)) === i,
    );
  const rows = take
    ? []
    : [
        ...(list?.first ?? []),
        ...(list?.again ?? []),
        ...(list?.alone ?? []),
      ].filter((r) => r.entry === id);
  const extra = existing.filter(
    (u) => !rows.some((r) => matches(r, u) && r.ids.includes(u.id)),
  );
  const old = !list?.uses && !rows.length;
  const busy = !!keys.error || keys.loading || change.busy || !!list?.paused;
  const blocked = busy || !!list?.held_back || !!list?.sync_first || !!changeId;
  const named = (id: string) =>
    secretName(id, list?.uses, nameOf).replace(/^导入的密钥/, "收进来的密钥");
  const who = (use: Place, targets?: string[]) =>
    (targets?.length ? targets : [use.target]).map(title).join("、");
  const grant = (use: Place, key: string) =>
    void change.change(
      () =>
        change.run<Granted | null>("secret.grant", {
          id: key,
          target: use.target,
          ...(use.entry && { entry: use.entry }),
          ...programs.params(use),
        }),
      (done) => {
        programs.choose(use, null);
        const label = who(use, done?.targets);
        return done?.status === "已记下"
          ? "已记下，没改文件。写进或交接 " + label + " 时会再列出密钥。"
          : done?.status === "待配置"
            ? named(key) +
              " 已允许。" +
              label +
              " 还缺别的密钥，都允许以后才写进文件。"
            : named(key) +
              " 已写进 " +
              label +
              " 的配置文件。在 agent 里开一个新会话读取。";
      },
    );
  const batch = (r: ReleaseRow) =>
    void change.change(
      () =>
        change.run<Released>("secret.grant_again", releaseItems([r], programs)),
      (done) => {
        settle([r], done, programs);
        const outcome = released(done);
        return {
          ...outcome,
          text: done.results.some((v) => v.status === "已放行")
            ? "已允许并写进配置文件。"
            : "这次没能写进去。",
        };
      },
    );
  const revoke = (use: Use) =>
    void change.change(
      () =>
        change.run<Revoked | null>("secret.revoke", {
          id: use.id,
          target: use.target,
          ...(use.entry && { entry: use.entry }),
        }),
      (done) =>
        who(use, done?.targets) +
        " · " +
        (use.status === "recorded"
          ? "不再记着这次允许，没有改文件。"
          : revoked(done)) +
        (done?.notice ?? ""),
    );
  const actions = (use: Place, ids: string[], r?: ReleaseRow) => {
    const alone = !r || list?.alone?.includes(r);
    const together =
      r &&
      !alone &&
      can("secret.grant_again") === "ready" &&
      (ids.length > 1 || can("secret.grant") !== "ready");
    if (programs.barred(use)) return null;
    const disabled =
      blocked ||
      !programs.ready(use) ||
      existing.some(
        (u) =>
          matches(use, u) &&
          ids.includes(u.id) &&
          (u.status === "unknown" || (!!u.why && !programs.changed(use))),
      );
    return together ? (
      <Button
        kind="pri"
        icon="finger"
        disabled={disabled}
        onClick={() => batch(r)}
      >
        允许这条连接
      </Button>
    ) : (
      <Can method="secret.grant">
        {ids.map((key) => (
          <Button
            key={key}
            kind="pri"
            icon="finger"
            disabled={disabled}
            onClick={() => grant(use, key)}
          >
            {ids.length > 1 ? "允许用 " + named(key) : "允许用密钥"}
          </Button>
        ))}
      </Can>
    );
  };
  return (
    <>
      <Head
        name={take ? "不再允许用密钥" : "允许 " + oneLine(id ?? "") + " 用密钥"}
        back={<Back href={back}>{id || "MCP 连接"}</Back>}
      >
        {id && (take || rows.length + extra.length > 0) && (
          <p className="mid">
            {take
              ? oneLine(id)
              : "给 " +
                [
                  ...new Set([...rows, ...extra].map((u) => title(u.target))),
                ].join("、")}
          </p>
        )}
      </Head>
      <div className="body scroll pad">
        <div className="stack mcp-access">
          {!!keys.error && (
            <Reused>
              <ErrorNotice error={keys.error} retry={keys.reload} />
            </Reused>
          )}
          {change.result && (
            <Reused>
              <Outcome of={change} />
            </Reused>
          )}
          {!list && !keys.error && <Bones rows={5} />}
          {list && (
            <>
              {list.paused && (
                <a className="link" href={to("settings", "computers")}>
                  密钥暂停更新了，去核对名单和上次的操作
                </a>
              )}
              {!take && (list.sync_first || list.held_back) && (
                <Reused>
                  <BeforeReleases
                    list={list}
                    busy={busy}
                    sync={() =>
                      void change.change(
                        () => change.run<RunReport>("sync.run"),
                        runText,
                      )
                    }
                  />
                </Reused>
              )}
              {!take && changeId && (
                <a className="link" href={to("todo", changeId)}>
                  先决定这条连接的改动，再允许用密钥
                </a>
              )}
              {take && existing.length > 0 && (
                <p className="mid">
                  收回时会尝试拿掉写进文件的密钥。如果文件改过，密钥可能还留在里面。以后要用请再允许一次。
                </p>
              )}
              {rows.map((r) => (
                <section key={r.target} className="block mcp-release">
                  <Program place={r} programs={programs} busy={busy} />
                  <h2>密钥会走到哪</h2>
                  <KeyRoute
                    use={r}
                    ids={r.ids}
                    row={r}
                    entry={entry}
                    programs={programs}
                  />
                  <p className={permissionsChanged(r) ? "mark" : "mid"}>
                    {noReleaseRecord(r.message) ? (
                      "这台电脑还没允许过它"
                    ) : (
                      <Said text={r.message} />
                    )}
                    {"new_value" in r &&
                      (r.new_value === null
                        ? " 换没换新值还没比过，确认时会列出来。"
                        : r.new_value
                          ? " 已换过新值。"
                          : "")}
                  </p>
                  {existing
                    .filter(
                      (u) =>
                        matches(r, u) &&
                        (u.newcomers?.length ||
                          u.why ||
                          u.manual_steps?.length),
                    )
                    .map((u) => (
                      <Reused key={u.id}>
                        <ReadsAlong
                          use={
                            !take && u.program?.error
                              ? { ...u, why: undefined }
                              : u
                          }
                        />
                        {u.manual_steps?.map((s) => (
                          <p key={s}>
                            <Said text={s} />
                          </p>
                        ))}
                      </Reused>
                    ))}
                  {rows.length + extra.length > 1 && (
                    <div className="line wrap">{actions(r, r.ids, r)}</div>
                  )}
                </section>
              ))}
              {extra.map((u) => {
                const known = ["granted", "recorded"].includes(u.status);
                const paths = machine?.targets
                  ?.find((t) => t.target === u.target)
                  ?.regions.filter((r) =>
                    r.candidates?.some(
                      (c) => c.kind === "mcp" && c.id === u.entry,
                    ),
                  )
                  .map((r) => r.region.path);
                return (
                  <section
                    key={[u.entry, u.target, u.id].join("/")}
                    className="block"
                  >
                    <h2>
                      {named(u.id)} · {title(u.target)}{" "}
                      {u.entry && oneLine(u.entry)}
                    </h2>
                    {take ? (
                      <>
                        <p>
                          {u.status === "recorded"
                            ? "只记下了允许，还没写进文件。"
                            : u.with?.length
                              ? "读同一个文件的还有 " +
                                u.with.map(title).join("、") +
                                "。共用的允许也会收回。"
                              : "从这份配置文件收回。"}
                        </p>
                        {paths?.map((path) => (
                          <PathText key={path} path={path} />
                        ))}
                      </>
                    ) : (
                      <>
                        {u.status !== "unknown" && (
                          <Program place={u} programs={programs} busy={busy} />
                        )}
                        {u.status !== "unknown" && (
                          <KeyRoute
                            use={u}
                            ids={[u.id]}
                            entry={entry}
                            programs={programs}
                          />
                        )}
                      </>
                    )}
                    {u.why || u.beside?.length || u.newcomers?.length ? (
                      <Reused>
                        <ReadsAlong
                          use={
                            !take && u.program?.error
                              ? { ...u, why: undefined }
                              : u
                          }
                        />
                      </Reused>
                    ) : null}
                    {u.status === "recorded" && (
                      <p>还没写进文件，写进或交接时一起写。</p>
                    )}
                    {u.status === "unknown" && !u.manual_steps?.length && (
                      <p>
                        现在还说不准。连接有改动或还没推送，文件里可能还留着原来的密钥。
                      </p>
                    )}
                    {u.status === "lapsed" && (
                      <p>需要再允许一次，文件里还有旧值。</p>
                    )}
                    {u.manual_steps?.map((s) => (
                      <p key={s}>
                        <Said text={s} />
                      </p>
                    ))}
                    {take ? (
                      <Can method="secret.revoke">
                        <Button
                          disabled={busy}
                          icon="finger"
                          onClick={() => revoke(u)}
                        >
                          收回
                        </Button>
                      </Can>
                    ) : (
                      u.status !== "unknown" &&
                      (!known || programs.changed(u)) &&
                      actions(u, [u.id])
                    )}
                  </section>
                );
              })}
              {!take && old && (
                <section className="block">
                  <p>
                    这一版看不到密钥用途。先选密钥和配置，再在本机核对具体去向。
                  </p>
                  <select
                    className="pick"
                    aria-label="选一个密钥"
                    value={secret}
                    onChange={(e) => setSecret(e.target.value)}
                  >
                    <option value="">选一个密钥</option>
                    {[...new Set([...list.published, ...list.local_only])].map(
                      (s) => (
                        <option key={s} value={s}>
                          {named(s)}
                        </option>
                      ),
                    )}
                  </select>
                  <select
                    className="pick"
                    aria-label="给哪份配置"
                    value={target}
                    onChange={(e) => setTarget(e.target.value)}
                  >
                    <option value="">选一份配置</option>
                    {configs.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                  <Can method="secret.grant">
                    <Button
                      disabled={blocked || !target || !secret}
                      onClick={() => grant({ target }, secret)}
                    >
                      允许用密钥
                    </Button>
                  </Can>
                </section>
              )}
              {!keys.error &&
                !change.result &&
                !rows.length &&
                !extra.length &&
                !old && (
                  <p>
                    {take ? "没有可以收回的允许记录。" : "没有需要允许的密钥。"}
                  </p>
                )}
              {!!machineError && (
                <Reused>
                  <ErrorNotice error={machineError} retry={refresh} />
                </Reused>
              )}
            </>
          )}
        </div>
      </div>
      <div className="foot-bar">
        <span className="msg">
          {!take && rows.length
            ? rows.length === 1 &&
              rows[0].program &&
              !programs.pathOf(rows[0]) &&
              !programs.barred(rows[0])
              ? "先选交给哪个 " + oneLine(rows[0].program.command)
              : "只对这台电脑上的这份设置有效。"
            : ""}
        </span>
        <a className="btn txt" href={back}>
          {take || change.result?.kind === "done" ? "返回" : "先不允许"}
        </a>
        {rows.length === 1 &&
          !extra.length &&
          actions(rows[0], rows[0].ids, rows[0])}
      </div>
    </>
  );
}
