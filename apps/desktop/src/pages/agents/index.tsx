import {
  agentName,
  ErrorNotice,
  oneLine,
  ServiceError,
  useShell,
} from "../../common";
import {
  AgentMark,
  agoText,
  Back,
  Bones,
  Button,
  Empty,
  Group,
  Head,
  More,
  Page as Layout,
  Reused,
  Segmented,
  Table,
  Title,
} from "../../design";
import type { DeclinedHere } from "../../common/held";
import { useChange } from "../../common/machine/change";
import { Left } from "../../common/machine/Left";
import { Outcome } from "../../common/machine/parts";
import { to, useGo, useRoute } from "../../shell/route";
import { History } from "./History";
import { useOverview, useReceipts, type Overview, type Profile } from "./model";
import { Reads } from "./Reads";
import { Waiting } from "./Waiting";
import "./agents.css";

export function Page() {
  const {
    path: [id, section],
  } = useRoute();
  const view = useOverview();
  const { registry, rows, machine, refresh } = view;
  const active = rows.find((r) => r.id === id);
  if (active)
    return <Detail key={id} view={view} profile={active} section={section} />;
  if (id === "removed" && machine.data)
    return (
      <Layout bar={<Back href={to("agents")}>Agent</Back>}>
        <div className="agent-content">
          <Reused>
            <Left
              status={{
                ...machine.data,
                // 移除预览只在待处理里做。认不出的旧文件和以前的退回记录在这里保留。
                left: machine.data.left?.map((l) => ({
                  ...l,
                  removable: false,
                })),
              }}
              present={rows.map((r) => r.id)}
              round={Number(view.when.split("#").at(-1))}
              reread={refresh}
            />
          </Reused>
        </div>
      </Layout>
    );
  if (id)
    return (
      <Layout bar={<Back href={to("agents")}>Agent</Back>}>
        {view.reading && !registry.layoutsError ? (
          <Bones rows={4} />
        ) : registry.layoutsError ? (
          <Reused>
            <ErrorNotice error={registry.layoutsError} retry={refresh} />
          </Reused>
        ) : (
          <Empty
            title="这台电脑现在没有用这份配置"
            actions={
              <a className="link" href={to("settings", "plan")}>
                看这台电脑用什么
              </a>
            }
          />
        )}
      </Layout>
    );
  return <List view={view} />;
}
/**
 * 库里有新代码还没换上：这之前本机服务不说每份配置读到什么。这不是出错，也没有什么要重试。
 * 都选过不要的，待处理里没有，要到同步记录里重新决定。
 */
function newCode(
  error: unknown,
  declined: DeclinedHere[] = [],
): "waiting" | "kept" | null {
  if (!(error instanceof ServiceError) || error.code !== "blocked") return null;
  const { checkout, commit, items, links, unreachable } = error.details;
  if (!checkout || !commit || !Array.isArray(items) || links || unreachable)
    return null;
  const kept = declined.flatMap((d) => d.items.map(({ item }) => item));
  return items.every((item) => kept.includes(item)) ? "kept" : "waiting";
}
function Errors({ view }: { view: Overview }) {
  const code = newCode(view.composition.error, view.sync?.declined);
  const errors = [
    view.registry.layoutsError,
    view.machine.data?.interrupted ? null : view.machine.error,
    code ? null : view.composition.error,
    view.held.error,
    view.syncError,
  ].filter(Boolean);
  if (!code && !errors.length && !view.unread.length) return null;
  return (
    <>
      {code === "waiting" && (
        <p className="mid">
          库里有新代码等你决定，决定以后才看得到每份配置读到什么。{" "}
          <a className="link" href={to("todo")}>
            去待处理
          </a>
        </p>
      )}
      {code === "kept" && (
        <p className="mid">
          库里的新代码没换上，还在用旧的，所以看不到每份配置读到什么。要换，到{" "}
          <a className="link" href={to("sync")}>
            同步记录
          </a>{" "}
          里重新决定。
        </p>
      )}
      <Reused>
        {[...new Set(errors)].map((error, i) => (
          <ErrorNotice key={i} error={error} retry={view.refresh} />
        ))}
        {!!view.unread.length && (
          <p>
            {view.unread.map((u) => u.what).join("、")} 没读到，状态可能不全。
          </p>
        )}
      </Reused>
    </>
  );
}
function List({ view: v }: { view: Overview }) {
  const { openEntry } = useShell();
  const { rows, reading, registry } = v;
  const receipts = useReceipts();
  const past = receipts.data?.receipts;
  const due = rows.filter((r) => r.due.length).length;
  const fresh = rows.filter((r) => r.fresh).length;
  const rest = rows.filter((r) => !r.same && !r.fresh && !r.due.length).length;
  const summary = [
    due && `${due} 份有事要你处理`,
    fresh && `${fresh} 份还没写进去过`,
    rest && `${rest} 份请看下面的状态`,
  ]
    .filter(Boolean)
    .join("，");
  const add = (
    <Button onClick={() => openEntry("import_more")}>接上新装的 agent</Button>
  );
  const earlier =
    v.machine.data?.left?.length ||
    v.machine.data?.unavailable.some((f) => f.error.details?.abandon) ||
    past?.some(
      (r) =>
        r.kind === "apply" &&
        r.targets.length &&
        !r.targets.some((t) => rows.some((row) => row.id === t)) &&
        r.files.some((f) => f.change !== "unchanged") &&
        !r.files.some((f) => f.change === "create"),
    );
  return (
    <Layout
      bar={
        <>
          <Title
            count={rows.length ? `${rows.length} 份配置` : undefined}
            end={add}
          >
            Agent
          </Title>
          {rows.length > 0 && (
            <p className="mid">
              {reading
                ? "正在核对本机文件和 agent 版本…"
                : summary
                  ? summary + "。"
                  : "都写进去了，没有要你处理的事。"}
              {v.composition.data && "数量按库里安排的内容算。"}
            </p>
          )}
        </>
      }
    >
      <Errors view={v} />
      {!!receipts.error && (
        <Reused>
          <ErrorNotice error={receipts.error} retry={receipts.reload} />
        </Reused>
      )}
      {!rows.length ? (
        reading ? (
          <Bones cols rows={7} />
        ) : (
          !registry.layoutsError && (
            <Empty
              title={
                registry.layout ? "这一套里还没有配置" : "还没选这台电脑用什么"
              }
              actions={
                <a className="link" href={to("settings", "plan")}>
                  去设置
                </a>
              }
            />
          )
        )
      ) : (
        <Table
          className="agents"
          head={
            <>
              <span>配置</span>
              <span>现在的情况</span>
              {["每次读", "用到再读", "技能", "连接", "上次写入"].map((h) => (
                <span className="r" key={h}>
                  {h}
                </span>
              ))}
            </>
          }
        >
          {[...new Set(rows.map((r) => r.config.agent))].map((a) => (
            <Group
              key={a}
              title={
                <>
                  <AgentMark agent={a} />
                  {agentName(a)}
                </>
              }
            >
              {rows
                .filter((r) => r.config.agent === a)
                .map((r) => {
                  const c = r.wanted?.error ? undefined : r.wanted;
                  const last = past?.find((p) => p.targets.includes(r.id))?.at;
                  const label =
                    r.config.use ||
                    (r.config.set
                      ? v.registry.names.get(`set/${r.config.set}`)
                      : null) ||
                    "默认";
                  const text = r.text;
                  return (
                    <a
                      key={r.id}
                      className="tr"
                      data-row
                      href={to("agents", r.id)}
                      title={r.config.name}
                    >
                      <span className="line agent-config">
                        <span className="strong clip">{label}</span>
                        <span className="sub mono small clip">
                          {oneLine(r.id)}
                        </span>
                      </span>
                      <span
                        className={
                          r.due.length
                            ? "mark clip"
                            : r.fresh
                              ? "strong clip"
                              : "sub clip"
                        }
                        title={text}
                      >
                        {text}
                      </span>
                      <span
                        className="r num"
                        title={c ? `${c.always.length} 条` : undefined}
                      >
                        {c ? `${c.budget.resident_chars} 字` : "—"}
                      </span>
                      <span className="r num">
                        {c?.on_demand.length ?? "—"}
                      </span>
                      <span className="r num">{c?.skills.length ?? "—"}</span>
                      <span className="r num">{c?.mcp.length ?? "—"}</span>
                      <span className="r num sub clip">
                        {!r.fresh && last ? agoText(last) : "—"}
                      </span>
                    </a>
                  );
                })}
            </Group>
          ))}
        </Table>
      )}
      {!!earlier && (
        <a className="link agent-earlier" href={to("agents", "removed")}>
          旧文件夹和移除记录
        </a>
      )}
    </Layout>
  );
}

function Detail({
  view: v,
  profile: r,
  section,
}: {
  view: Overview;
  profile: Profile;
  section?: string;
}) {
  const go = useGo();
  const tab =
    section === "history"
      ? "history"
      : section === "left" || section === "write"
        ? "left"
        : "reads";
  const change = useChange(v.refresh, r.row);
  const locked = change.busy || v.busy;
  const open = (next: string) => go(to("agents", r.id, next));
  return (
    <div className="page">
      <Head
        back={<Back href={to("agents")}>Agent</Back>}
        name={
          <div className="line">
            <AgentMark agent={r.config.agent} big />
            <h1 className="name" tabIndex={-1}>
              {r.config.name}
            </h1>
            <span className="sub mono small clip">{oneLine(r.id)}</span>
          </div>
        }
        end={
          <div className="line">
            {r.fresh && tab === "reads" && r.writable && (
              <Button kind="pri" onClick={() => open("left")}>
                写进去
              </Button>
            )}
            <More
              items={[
                !r.fresh && {
                  text: "照 Continuo 里的重写一遍…",
                  disabled: locked || !r.writable,
                  onSelect: () => open("write"),
                },
                { text: "退回以前的样子", onSelect: () => open("history") },
                "-",
                {
                  text: "交接之前的样子…",
                  onSelect: () => go(to("settings", "handover")),
                },
              ]}
            />
          </div>
        }
      >
        <div className="agent-tabs">
          <Segmented
            label="看什么"
            value={tab}
            onChange={open}
            options={[
              { id: "reads", text: r.fresh ? "会读到什么" : "它读到什么" },
              {
                id: "left",
                text: "还没写进去",
                count: r.pendingCount || undefined,
              },
              { id: "history", text: "写入历史" },
            ]}
          />
        </div>
      </Head>
      <div className="body scroll" key={section}>
        <Errors view={v} />
        {(change.result || change.busy) && (
          <Reused>
            <Outcome change={change} />
          </Reused>
        )}
        {tab === "reads" ? (
          <Reads profile={r} view={v} />
        ) : tab === "left" ? (
          <Waiting
            profile={r}
            view={v}
            write={section === "write"}
            change={{ ...change, busy: locked }}
          />
        ) : (
          <History
            profile={r}
            view={v}
            change={{ ...change, busy: locked || v.failed }}
          />
        )}
      </div>
    </div>
  );
}
