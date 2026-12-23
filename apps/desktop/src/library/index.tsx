import { useState } from "react";
import {
  AgentLabel,
  call,
  Empty,
  ErrorNotice,
  Icon,
  NotYet,
  Page,
  Panel,
  Reload,
  useAgents,
  useLoad,
  useShell,
  type IconName,
} from "../common";

type Kind = "note" | "skill" | "mcp";
/** `compose.preview`: what each landing of the current layout receives. */
interface Composition {
  layout: string;
  targets: ({ target: string } & (
    | {
        agent: string;
        always: string[];
        on_demand: { id: string; when?: string }[];
        manual: string[];
        budget: { resident_chars: number; index_chars: number };
        sources: {
          kind: Kind;
          id: string;
          set: string;
          layer: "common" | "persona" | "project";
        }[];
        error?: undefined;
      }
    | { error: { code: string; message: string } }
  ))[];
}
interface Entry {
  key: string;
  kind: Kind;
  id: string;
  landings: { target: string; agent: string; use: string }[];
}
interface Group {
  key: string;
  title: string;
  entries: Entry[];
}

const KINDS: Record<Kind, { name: string; icon: IconName }> = {
  note: { name: "文字", icon: "note" },
  skill: { name: "技能", icon: "skill" },
  mcp: { name: "MCP 连接", icon: "mcp" },
};
const LAYERS = { common: "共用", persona: "人格", project: "项目补充" };

/** Entries by the set that brings them in, shared ones first. */
function group(composition: Composition): Group[] {
  const groups = new Map<string, Group>();
  for (const layer of ["common", "persona", "project"] as const)
    for (const row of composition.targets) {
      if (row.error) continue;
      for (const source of row.sources.filter((s) => s.layer === layer)) {
        const key = `${layer}/${source.set}`;
        const set = groups.get(key) ?? {
          key,
          title:
            layer === "common"
              ? LAYERS.common
              : `${LAYERS[layer]} · ${source.set}`,
          entries: [],
        };
        groups.set(key, set);
        const id = `${key}/${source.kind}/${source.id}`;
        let entry = set.entries.find((e) => e.key === id);
        if (!entry)
          set.entries.push(
            (entry = {
              key: id,
              kind: source.kind,
              id: source.id,
              landings: [],
            }),
          );
        entry.landings.push({
          target: row.target,
          agent: row.agent,
          use:
            source.kind !== "note"
              ? "已配置"
              : row.always.includes(source.id)
                ? "常驻"
                : row.manual.includes(source.id)
                  ? "手动"
                  : "按需",
        });
      }
    }
  return [...groups.values()];
}

/** 知识库. D2a shows what the current layout uses; editing and impact are D2b. */
export function LibraryPage() {
  const { sync, refresh, refreshing, openEntry, openPage } = useShell();
  const { layout, layouts, layoutsError, loading } = useAgents();
  // Composed again whenever the library or the layout moves.
  const composition = useLoad(
    layout ? `${layout.id}@${sync?.head}` : null,
    () => call<Composition>("compose.preview"),
  );
  const [selected, setSelected] = useState<string | null>(null);

  const groups = composition.data ? group(composition.data) : [];
  const entries = groups.flatMap((g) => g.entries);
  const entry = entries.find((e) => e.key === selected) ?? entries[0];
  const busy = refreshing || loading || composition.loading;

  return (
    <Page
      title="知识库"
      help="你写给 agent 的规矩、资料、技能和 MCP 连接，都存在自己的私有仓库里。"
      actions={
        <Reload
          loading={busy}
          onClick={() => {
            refresh();
            composition.reload();
          }}
        />
      }
    >
      {layoutsError || composition.error ? (
        <ErrorNotice error={layoutsError ?? composition.error} />
      ) : !layout ? (
        loading ? (
          <p role="status">正在读取…</p>
        ) : layouts.length ? (
          <Empty title="这台电脑还没选布局">
            <p>选好布局以后，这里会列出它用到的内容。</p>
            <button
              type="button"
              className="primary"
              onClick={() => openPage("machine")}
            >
              去选布局
            </button>
          </Empty>
        ) : (
          <Empty title="知识库里还没有内容">
            <p>可以把这台电脑上已有的 agent 配置收进来。</p>
            <button
              type="button"
              className="primary"
              onClick={() => openEntry("import")}
            >
              从这台电脑导入
            </button>
          </Empty>
        )
      ) : !composition.data ? (
        <p role="status">正在读取…</p>
      ) : (
        <div className="split">
          <nav className="split-list" aria-label="条目">
            {groups.map((g) => (
              <section key={g.key} aria-label={g.title}>
                <h2>{g.title}</h2>
                {g.entries.map((e) => (
                  <button
                    key={e.key}
                    type="button"
                    className="row"
                    aria-current={e === entry ? "true" : undefined}
                    onClick={() => setSelected(e.key)}
                  >
                    <Icon name={KINDS[e.kind].icon} size={16} />
                    <span>{e.id}</span>
                  </button>
                ))}
              </section>
            ))}
            {!entries.length && <p className="muted">当前布局没有用到内容</p>}
          </nav>
          <div className="split-detail">
            {entry && (
              <Panel
                title={entry.id}
                aside={<span className="tag">{KINDS[entry.kind].name}</span>}
              >
                <p className="muted">
                  这台电脑上有 {entry.landings.length} 个落点会用到它
                </p>
                <ul className="rows">
                  {entry.landings.map((l) => (
                    <li key={l.target}>
                      <AgentLabel agent={l.agent} landing={l.target} />
                      <span className="tag">{l.use}</span>
                    </li>
                  ))}
                </ul>
              </Panel>
            )}
            <Budget composition={composition.data} />
            <NotYet>
              查看和编辑正文、列出没被用到的条目、改动会影响哪些文件。
            </NotYet>
          </div>
        </div>
      )}
    </Page>
  );
}

function Budget({ composition }: { composition: Composition }) {
  return (
    <Panel title="每个落点要读多少字">
      <ul className="rows">
        {composition.targets.map((row) =>
          row.error ? (
            <li key={row.target}>
              <span>{row.target}</span>
              <span className="tag warn">暂时算不出来</span>
            </li>
          ) : (
            <li key={row.target}>
              <AgentLabel agent={row.agent} landing={row.target} />
              <span className="muted">
                常驻 {row.budget.resident_chars} 字 · 索引{" "}
                {row.budget.index_chars} 字
              </span>
            </li>
          ),
        )}
      </ul>
    </Panel>
  );
}
