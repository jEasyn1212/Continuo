import {
  agentName,
  CHANGES,
  Degradations,
  effectName,
  Files,
  oneLine,
  PathText,
  place,
  useNames,
  visible,
  type Effect,
  type LegacyEntry,
  type Skip,
  type TakeoverPreview,
} from "../../common";
import type { ReactNode } from "react";
import { AgentMark, Button, Facts, Fold, Reused } from "../../design";
import { Lines, Told, useConfigName } from "./parts";

/** 为什么还不能换。核心的原话收在「详细」里。 */
const BLOCKED: Record<string, string> = {
  revert_incomplete: "上次全部还原没有做完，先把它做完",
  pending_transaction: "上一次写入没有做完，先恢复它",
  legacy_writer_unverified: "看不出旧的同步脚本停没停，先确认它停了",
  unreviewed_worktree: "库的文件夹里有还没存好的改动，先处理它们",
  invalid_library: "库里的内容没有通过检查，先修好它",
  incomplete_snapshot: "有别人写的技能还没有收完整，先把它补全",
  merge_driver_mismatch: "要用到的合并程序没有通过检查",
  auto_memory_forbidden: "这里是 agent 自己的记忆，Continuo 不能写",
  render_failed: "算不出要写给它的内容",
  blocked_plan: "有一处现在不能写",
  unknown_effect: "有一处改动看不出会带来什么影响，先不写",
  planner_conflict: "两处内容要写到同一个地方",
};
const LEGACY: Record<LegacyEntry["state"], string> = {
  manual_only: "要你自己停用",
  active: "换的时候会暂停",
  writing: "正在写，等它结束",
  paused: "已经停了",
  unknown: "看不出停没停",
};

/** 换过去以后有变化的文件。旧链接另外说，不算在里面。 */
export function changedIn(plan: TakeoverPreview) {
  const chosen = new Set(plan.replaced_links?.map((l) => l.path));
  return plan.resources
    .filter((r) => r.before_sha256 !== r.after_sha256 && !chosen.has(r.path))
    .map((r) => ({
      ...r,
      change: !r.before_sha256
        ? ("create" as const)
        : !r.after_sha256
          ? ("remove" as const)
          : ("modify" as const),
      note: [
        ...r.legacy_blocks_replaced.map((b) => `${oneLine(b.tool)} 写的一段`),
        ...(r.imported_duplicates_removed
          ? [`${r.imported_duplicates_removed} 处已经收进库里的原文`]
          : []),
      ].join("、"),
    }));
}
/** 核心写的是 `work（claude-code）`，页面上叫它的名字。 */
export function useWhom() {
  const title = useConfigName();
  return (who: string) => title(/^(.+)（[^（）]+）$/.exec(who)?.[1] ?? who);
}
/** 还没允许用密钥的连接：换过去以后先断开。 */
const unreleasedIn = (plan: TakeoverPreview) =>
  plan.effects.filter((e) => e.kind === "secret_destination" && e.entry);

/** 还不能换的原因，能跳过哪一家。 */
export function Blocked({
  plan,
  skip,
  why,
  retry,
}: {
  plan: TakeoverPreview;
  skip: Skip;
  /** 每一份配置各自的原因。 */
  why: ReactNode;
  retry: ReactNode;
}) {
  const title = useConfigName();
  // 旧链接在上面单独问。
  const list = plan.blockers.filter((b) => b.kind !== "unverified_link");
  if (plan.ready || (!list.length && plan.blockers.length > 0)) return null;
  const skippable = [
    ...new Set(list.flatMap((b) => (b.may_skip ? [b.may_skip] : []))),
  ];
  return (
    <section className="block" role="alert">
      <h2 className="mark">
        {list.length ? `还不能换，先解决这 ${list.length} 处` : "现在还不能换"}
      </h2>
      <ul className="tight dots">
        {list.map((b, index) => {
          const words = BLOCKED[b.kind];
          return (
            <li key={index} className="wrap">
              {b.target && `${title(b.target)}：`}
              {words ?? <Told text={b.detail} />}
              {b.path && !b.detail.includes(b.path) && (
                <>
                  {" "}
                  <PathText path={b.path} />
                </>
              )}
              {words && <Fold title="详细">{oneLine(b.detail)}</Fold>}
            </li>
          );
        })}
      </ul>
      {skippable.length > 0 && (
        <div className="line apart">
          <p className="mid grow">
            也可以这次先跳过它：它的文件一个字不动，其他的照常换。以后能用了再换它。
          </p>
          {skippable.map((agent) => (
            <Button
              key={agent}
              onClick={() => skip.set([...new Set([...skip.agents, agent])])}
            >
              这次先跳过 {agentName(agent)}
            </Button>
          ))}
        </div>
      )}
      {why}
      <div className="line">{retry}</div>
    </section>
  );
}

/** 换过去之前的完整计划：换哪几份、改哪些文件、移走什么、备份在哪、什么要自己做。 */
export function Plan({
  plan,
  skip,
  locked,
}: {
  plan: TakeoverPreview;
  skip: Skip;
  /** 这台电脑还打不开密钥。 */
  locked?: boolean;
}) {
  const title = useConfigName();
  const whom = useWhom();
  const files = changedIn(plan);
  const replaced = plan.replaced_links ?? [];
  const kept = plan.kept_links ?? [];
  const chosen = new Set(replaced.map((l) => l.path));
  const links = plan.links.filter(
    (l) => l.original_target !== l.new_target && !chosen.has(l.path),
  );
  const repeats = plan.resources.flatMap((r) =>
    (r.imported_duplicates ?? []).map((d) => ({ ...d, path: r.path })),
  );
  const unreleased = unreleasedIn(plan);
  const waiting = [...new Set(unreleased.map((e) => oneLine(e.entry!)))];
  const without = [...new Set(unreleased.flatMap((e) => e.path ?? []))];
  const effects = plan.effects.filter(
    (e) =>
      !unreleased.includes(e) &&
      (e.kind !== "deletion" || !e.path || !chosen.has(e.path)),
  );
  const steps = plan.manual_steps.filter(
    (step) =>
      !plan.legacy_entries.some((e) => step.includes(e.stop_instructions)),
  );
  const count = (change: keyof typeof CHANGES) =>
    files.filter((f) => f.change === change).length;
  const kinds = (["create", "modify", "remove"] as const)
    .filter(count)
    .map((change) => `${CHANGES[change]} ${count(change)}`)
    .join("、");
  return (
    <>
      <section className="block" aria-label="会换这些">
        <h2>会换这 {plan.targets.length} 份</h2>
        <ul className="rows">
          {plan.targets.map((t) => (
            <li key={t.id} aria-label={title(t.id)}>
              <AgentMark agent={t.agent} />
              <span className="agent">
                <span className="firm clip">
                  {/* 下面就是它的文件夹，重名时不用再带编号。 */}
                  {title(t.id).replace(`（${t.id}）`, "")}
                </span>
                <span className="sub small mono clip" title={t.home}>
                  {place(t.home)}
                </span>
              </span>
              <Contents target={t} />
            </li>
          ))}
          {plan.skipped?.map(({ agent, detail, chosen }) => (
            <li key={agent} className="off">
              <AgentMark agent={agent} />
              <span className="firm">{agentName(agent)}</span>
              <span className="grow mid wrap">
                跳过。
                <Told text={detail} />
              </span>
              {chosen && (
                <Button
                  kind="txt"
                  aria-label={`不跳过 ${agentName(agent)}`}
                  onClick={() =>
                    skip.set(skip.agents.filter((a) => a !== agent))
                  }
                >
                  不跳过
                </Button>
              )}
            </li>
          ))}
        </ul>
        {files.length > 0 ? (
          <Fold title={`看是哪 ${files.length} 个文件（${kinds}）`}>
            <div className="scroll tall">
              <Reused>
                <Files files={files} />
              </Reused>
            </div>
          </Fold>
        ) : (
          !plan.ready && (
            <p className="sub">上面的都解决以后，才列得出会改哪些文件。</p>
          )
        )}
        {repeats.length > 0 && (
          <Fold
            title={`会删掉 ${repeats.reduce((n, r) => n + r.places, 0)} 处重复的原文`}
          >
            <div className="block">
              <p className="mid">
                它们和库里的文字一模一样，或者是它以前的版本。留着的话 agent
                会读两遍。备份里有原来的文件。
              </p>
              <ul className="block" aria-label="会删掉的原文">
                {repeats.map((r, index) => (
                  <li key={index} className="tight">
                    <span className="wrap">
                      <PathText path={r.path} />{" "}
                      <span className="sub">
                        {r.places} 处，提示词「{r.note}」
                      </span>
                    </span>
                    {r.text ? (
                      <pre className="quoted" tabIndex={0}>
                        {visible(r.text)}
                      </pre>
                    ) : (
                      <span className="sub">
                        它在库里是加密的，这里不显示原文
                      </span>
                    )}
                  </li>
                ))}
              </ul>
            </div>
          </Fold>
        )}
        {replaced.length > 0 && (
          <p>
            会移走你选的 {replaced.length}{" "}
            个旧链接，用库里的。它们指向的文件夹和文件不动。
          </p>
        )}
        {kept.length > 0 && (
          <Fold title={`${kept.length} 个旧链接名字不同，会留着`}>
            <ul className="tight">
              {kept.map((l) => (
                <li key={l.path} className="wrap">
                  <PathText path={l.path} />
                  {l.original_target && (
                    <span className="sub">
                      {" "}
                      指向 <PathText path={l.original_target} />
                    </span>
                  )}
                </li>
              ))}
            </ul>
          </Fold>
        )}
        {links.length > 0 && (
          <Fold title={`${links.length} 个链接会改指向`}>
            <ul className="block">
              {links.map((l) => (
                <li key={l.path} className="tight">
                  <PathText path={l.path} />
                  <span className="sub wrap">
                    {l.original_target ? (
                      <>
                        原来指向 <PathText path={l.original_target} />
                      </>
                    ) : (
                      "原来没有"
                    )}
                    {l.new_target ? (
                      <>
                        ，以后指向 <PathText path={l.new_target} />
                      </>
                    ) : (
                      "，以后是普通文件"
                    )}
                  </span>
                </li>
              ))}
            </ul>
          </Fold>
        )}
        <Reused>
          <Degradations items={plan.targets.flatMap((t) => t.degradations)} />
        </Reused>
      </section>
      {waiting.length > 0 && (
        <section className="block" aria-label="会先断开的连接">
          <h2 className="mark">这 {waiting.length} 条连接会先断开</h2>
          <p>
            {waiting.join("、")}{" "}
            {locked
              ? "要用密钥，这台电脑还打不开。先不写密钥，以后打开密钥、你再允许，才能用。"
              : "要用密钥。先不写密钥，换完以后你允许了才写进去、才能再用。"}
          </p>
          <Fold title={`在这 ${without.length} 个文件里`}>
            <ul className="tight">
              {without.map((path) => (
                <li key={path}>
                  <PathText path={path} />
                </li>
              ))}
            </ul>
          </Fold>
        </section>
      )}
      {plan.ready && effects.length > 0 && (
        <section className="block" aria-label="要留意的">
          <h2>要留意的</h2>
          <Watch effects={effects} />
        </section>
      )}
      <section className="block" aria-label="另外">
        <h2>另外</h2>
        <Facts
          items={[
            [
              "备份",
              plan.backup_root ? (
                <>
                  先存一份原来的文件，在 <PathText path={plan.backup_root} />
                </>
              ) : (
                "先存一份原来的文件，换完以后告诉你在哪"
              ),
            ],
            plan.legacy_entries.length > 0 && [
              "旧的脚本",
              <ul className="tight">
                {plan.legacy_entries.map((e) => (
                  <li key={e.id} className="wrap">
                    <span className="firm">{oneLine(e.name)}</span>{" "}
                    <span className={e.state === "paused" ? "sub" : "mark"}>
                      {LEGACY[e.state]}
                    </span>
                    <br />
                    <Told text={e.stop_instructions} />
                  </li>
                ))}
                <li className="sub">
                  它们的文件和服务 Continuo 不动。两边一起写会互相盖掉
                </li>
              </ul>,
            ],
            ["不动的", "模型、权限这些设置，和你自己写在文件里的其他内容"],
            waiting.length > 0 && [
              "密钥",
              `先不写进文件。${locked ? "打开密钥以后" : "换完以后"}，${waiting.length} 条连接要你允许才写`,
            ],
            [
              "以后",
              "别的电脑同步来的文字，会自动写进 agent，不再问你。会运行程序、换网址、删东西的，每次都问",
            ],
          ]}
        />
      </section>
      <Lines title="要你自己做的" items={steps} mark />
      {plan.reload_required.length > 0 && (
        <p className="mid">
          {plan.reload_required.length < plan.targets.length
            ? `换完以后要重新打开，它们才会读到新的：${plan.reload_required.map(whom).join("、")}。`
            : "换完以后，这几份都要重新打开，才会读到新的。"}
        </p>
      )}
      <Untried items={plan.unverified_native_capabilities} />
    </>
  );
}
const WATCH: Record<string, string> = {
  external_reference: "指向别处",
  secret_destination: "密钥去哪",
  layout_change: "用哪一套",
  visibility_expansion: "谁看得到",
  remote_change: "仓库地址",
  takeover: "换过去",
};
const RUNS = ["dynamic_command", "executable_content", "deletion", "unknown"];
/** 要留意的影响：同一件事只说一次，后面跟着是哪几处。 */
function Watch({ effects }: { effects: Effect[] }) {
  const nameOf = useNames();
  const rows = new Map<string, { of: Effect; at: Set<string> }>();
  for (const of of effects) {
    const key = JSON.stringify([of.kind, of.detail]);
    const row = rows.get(key) ?? { of, at: new Set() };
    const at = of.path ?? (of.entry && nameOf(null, of.entry));
    if (at) row.at.add(at);
    rows.set(key, row);
  }
  const list = [...rows.values()];
  return (
    <Facts
      items={list.map(({ of, at }, index) => [
        // 接着上一行的，前面的名目不再写一遍。
        list[index - 1]?.of.kind !== of.kind && (
          <span className={RUNS.includes(of.kind) ? "mark" : undefined}>
            {WATCH[of.kind] ?? effectName(of.kind)}
          </span>
        ),
        <>
          <Told text={of.detail} />
          {at.size > 3 ? (
            <Fold title={`看是哪 ${at.size} 处`}>
              <ul className="tight scroll tall">
                {[...at].map((path) => (
                  <li key={path}>
                    <PathText path={path} />
                  </li>
                ))}
              </ul>
            </Fold>
          ) : (
            at.size > 0 && (
              <span className="sub at">
                {[...at].map((path) => (
                  <PathText key={path} path={path} />
                ))}
              </span>
            )
          )}
        </>,
      ])}
    />
  );
}
export const Untried = ({
  items,
}: {
  items: { agent: string; reason: string }[];
}) =>
  items.length > 0 && (
    <Fold title={`${items.length} 处还没有在真的 agent 上试过`}>
      <ul className="tight dots">
        {items.map((u, index) => (
          <li key={index}>
            <Told text={u.reason} />
          </li>
        ))}
      </ul>
    </Fold>
  );

/** 一份配置会得到什么：几条，点开看是哪些。 */
function Contents({ target }: { target: TakeoverPreview["targets"][number] }) {
  const parts = (
    [
      ["条提示词", target.always_notes],
      ["条用到再读的", target.on_demand_notes],
      ["个技能", [...target.skills, ...target.vendor_skills]],
      ["条连接", target.mcp],
    ] as const
  ).filter(([, ids]) => ids.length);
  if (!parts.length) return <span className="sub grow">没有内容</span>;
  return (
    <span className="grow">
      <Fold
        title={parts.map(([unit, ids]) => `${ids.length} ${unit}`).join("、")}
      >
        <ul className="tight">
          {parts.map(([unit, ids]) => (
            <li key={unit} className="wrap">
              <span className="sub">{unit.slice(1)}：</span>
              {ids.join("、")}
            </li>
          ))}
        </ul>
      </Fold>
    </span>
  );
}
