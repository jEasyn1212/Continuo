import { Fragment, useState } from "react";
import {
  ErrorNotice,
  oneLine,
  ServiceError,
  useNames,
  visible,
} from "../../common";
import {
  useAllowed,
  useConfigs,
  useEntry,
  useLibrary,
  useSecrets,
} from "../../data";
import { Bones, Fold, PathText, Prose, Reused, TextButton } from "../../design";
import type { Composed, Kind } from "../../common/entry/types";
import { split } from "../../common/entry/words";
import { keyOf } from "../../common/machine/parts";
import { to } from "../../shell/route";
import { UNAVAILABLE } from "../../common/sync/model";
import type { Overview, Profile } from "./model";

function Paragraph({ id }: { id: string }) {
  const { data, error, loading, reload } = useEntry("note", id);
  const [open, setOpen] = useState(false);
  const text = visible(split(data?.content ?? "").body),
    lines = text.split("\n");
  return (
    <>
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={reload} />
        </Reused>
      )}
      {!data && loading && <Bones rows={3} />}
      {data &&
        (data.content === null ? (
          <p>
            {data.unavailable
              ? UNAVAILABLE[data.unavailable]
              : "这里读不到正文。"}
          </p>
        ) : (
          <>
            <Prose
              close
              text={
                !open && lines.length > 9 ? lines.slice(0, 8).join("\n") : text
              }
            />
            {lines.length > 9 && (
              <TextButton aria-expanded={open} onClick={() => setOpen(!open)}>
                {open ? "收起" : `还有 ${lines.length - 8} 行`}
              </TextButton>
            )}
          </>
        ))}
    </>
  );
}

export function Reads({
  profile: r,
  view: v,
}: {
  profile: Profile;
  view: Overview;
}) {
  const name = useNames();
  const { wanted: c } = r;
  const unknown =
    v.sync?.applied !== v.sync?.head ||
    r.missing ||
    !!v.stuck ||
    !!r.pending.length ||
    r.back ||
    !r.state.same;
  return (
    <div className="agent-read">
      {r.fresh ? (
        <p className="mid">
          还没写进去，agent 现在读的是原来的文件。下面是写进去以后的安排。
        </p>
      ) : (
        unknown &&
        c &&
        !c.error && (
          <p>
            下面是库里安排的内容，和本机现在读到的可能不同。{" "}
            <a className="link" href={to("agents", r.id, "left")}>
              看还没写进去的
            </a>
          </p>
        )
      )}
      {!c ? (
        v.composition.loading ? (
          <Bones rows={5} />
        ) : (
          !v.composition.error && <p>没读到这份配置的内容。</p>
        )
      ) : c.error ? (
        <Reused>
          <ErrorNotice
            error={new ServiceError(c.error.code, c.error.message)}
            retry={v.refresh}
          />
        </Reused>
      ) : (
        <Pieces row={c} profile={r} />
      )}
      {!!r.regions.length && (
        <Fold title={`Continuo 在这里管理 ${r.regions.length} 处`}>
          <ul className="rows">
            {r.regions.map(({ region, candidates }, i) => (
              <li key={i}>
                <span className="grow">
                  <PathText path={region.path} />
                  <br />
                  <span className="mid">
                    {keyOf(region.locator)} 来自{" "}
                    {candidates?.map((c) => name(c.kind, c.id)).join("、") ||
                      "库里"}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </Fold>
      )}
    </div>
  );
}
function Pieces({ row: c, profile: r }: { row: Composed; profile: Profile }) {
  const name = useNames();
  const { titleOf } = useConfigs();
  const { skills, connections } = useLibrary();
  const { data: secrets } = useSecrets();
  const allowed = useAllowed();
  const source = (kind: Kind, id: string) => {
    const s = c.sources.find((s) => s.kind === kind && s.id === id);
    return !s
      ? ""
      : s.required_by
        ? `技能 ${name("skill", s.required_by)} 需要它`
        : `来自「${titleOf(s.set)}」`;
  };
  /** 都来自同一处时，在标题下面说一次就够了。 */
  const shared = (kind: Kind, ids: string[]) => {
    const all = new Set(ids.map((id) => source(kind, id)));
    return all.size === 1 ? [...all][0] : "";
  };
  const commonSource = shared(
    "skill",
    c.skills.map(({ id }) => id),
  );
  const commonConnection = shared("mcp", c.mcp);
  const locations = [
    ...new Set(
      r.regions
        .filter((z) =>
          z.candidates?.some(
            (x) => x.kind === "note" && c.always.includes(x.id),
          ),
        )
        .map((z) => z.region.path),
    ),
  ];
  const connection = (id: string) => {
    const uses =
      secrets?.uses?.filter((u) => u.entry === id && u.target === r.id) ?? [];
    const changed = r.due.find(
      (t) =>
        t.kind === "change" &&
        t.rows.some((h) => h.key.id === id && h.key.slot === "mcp"),
    );
    const pending = r.due.find(
      (t) =>
        t.kind === "keys" &&
        t.rows.some(
          (k) =>
            k.group !== "unsure" &&
            (k.target === r.id || k.row?.with.includes(r.id)) &&
            k.entry === id,
        ),
    );
    const status = changed
      ? "连接改动等你决定"
      : pending
        ? "等你允许用密钥"
        : uses.some((u) => u.status === "unknown" && !allowed(r.id, id))
          ? "还说不准"
          : uses.some((u) => u.status === "lapsed")
            ? "密钥要重新允许"
            : uses.some((u) => u.status === "recorded")
              ? "允许了，还没写"
              : uses.some((u) => u.status === "pending")
                ? "还缺密钥"
                : null;
    return (
      <li key={id}>
        <a className="link" href={to("connections", id)}>
          {name("mcp", id)}
        </a>
        <span className="mid grow">
          {[
            oneLine(connections.find((m) => m.id === id)?.description ?? ""),
            !commonConnection && source("mcp", id),
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
        {status && (
          <a
            className="mark"
            href={
              changed || pending
                ? to("todo", (changed || pending)!.id)
                : to("connections", id)
            }
          >
            {status}
          </a>
        )}
      </li>
    );
  };
  return (
    <div className="reads">
      <div className="from">
        <h2 className="h">每次都读</h2>
      </div>
      <div className="piece sub">
        按这个顺序，共 {c.budget.resident_chars} 字，索引 {c.budget.index_chars}{" "}
        字
        {locations.map((p) => (
          <div key={p}>
            <PathText path={p} />
          </div>
        ))}
      </div>
      {c.always.map((id) => (
        <Fragment key={id}>
          <div className="from">
            <a className="link" href={to("prompts", id)}>
              {name("note", id)}
            </a>
            <p className="small sub">{source("note", id)}</p>
          </div>
          <div className="piece">
            <Paragraph id={id} />
          </div>
        </Fragment>
      ))}
      <div className="full" />
      <div className="from">
        <h2 className="h">用到再读</h2>
      </div>
      <ul className="piece">
        {c.on_demand.map((p) => (
          <li key={p.id}>
            <a className="link" href={to("prompts", p.id)}>
              {name("note", p.id)}
            </a>
            <span className="mid">
              {[
                p.when && oneLine(p.when),
                p.paths?.length && `只在 ${p.paths.map(oneLine).join("、")}`,
                source("note", p.id),
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </li>
        ))}
        {!c.on_demand.length && <li className="sub">没有</li>}
      </ul>
      <div className="full" />
      <div className="from">
        <h2 className="h">技能</h2>
        <p className="num sub">{c.skills.length} 个</p>
        {commonSource && <p className="sub small">{commonSource}</p>}
      </div>
      <div className="piece cols">
        {c.skills.map(({ id }) => (
          <a
            key={id}
            className="link clip"
            href={to("skills", id)}
            title={[
              name("skill", id),
              source("skill", id),
              skills.find((s) => s.id === id)?.description,
            ]
              .filter(Boolean)
              .join(" · ")}
          >
            {name("skill", id)}{" "}
            {!commonSource && (
              <span className="sub small">{source("skill", id)}</span>
            )}
          </a>
        ))}
      </div>
      <div className="full" />
      <div className="from">
        <h2 className="h">MCP 连接</h2>
        <p className="sub num">{c.mcp.length} 条</p>
        {commonConnection && <p className="sub small">{commonConnection}</p>}
      </div>
      <ul className="piece">{c.mcp.map(connection)}</ul>
      {!!c.manual.length && (
        <>
          <div className="full" />
          <div className="from">
            <h2 className="h">只给你复制</h2>
          </div>
          <div className="piece">
            <p className="mid">这些不会写给 agent。</p>
            {c.manual.map((id) => (
              <p key={id}>
                <a className="link" href={to("prompts", id)}>
                  {name("note", id)}
                </a>
              </p>
            ))}
          </div>
        </>
      )}
      <div className="full" />
      <div className="from sub">不在这里的</div>
      <p className="sub">
        你自己写在配置文件里的内容。Continuo 不动它，也不列出来。
      </p>
    </div>
  );
}
