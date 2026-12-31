import type { ReactNode } from "react";
import {
  AgentLabel,
  agentName,
  LandingLabel,
  useReopen,
  useTitle,
} from "./agents";
import {
  Bullets,
  Degradations,
  Effects,
  Files,
  Listed,
  type Degradation,
  type Effect,
} from "./changes";
import { Fold } from "./Fold";
import { PathText } from "./PathText";
import { Said } from "./plain";
import { oneLine, visible } from "./visible";

export interface LegacyEntry {
  id: string;
  name: string;
  kind: string;
  state: "manual_only" | "active" | "writing" | "paused" | "unknown";
  /** Whether Continuo stopped it; what a person runs by hand is never stopped or started. */
  disabled_by_continuo: boolean;
  stop_instructions: string;
  note: string;
}
interface LinkChange {
  path: string;
  original_target?: string;
  new_target?: string;
}
/** `local.takeover_preview`. `plan` is what `local.takeover` is bound to. */
export interface TakeoverPreview {
  ready: boolean;
  blockers: {
    kind: string;
    target?: string;
    path?: string;
    detail: string;
    /** The agent that may be left out of this takeover instead, by naming it in `skip`. */
    may_skip?: string;
    /** `unverified_link`: what is written in the link, and why it could not be let go. */
    link?: string;
    behind?: "unread" | "different";
  }[];
  plan: string;
  effects: Effect[];
  targets: {
    id: string;
    agent: string;
    home: string;
    always_notes: string[];
    on_demand_notes: string[];
    skills: string[];
    vendor_skills: string[];
    mcp: string[];
    degradations: Degradation[];
  }[];
  /** Left out: not on this machine, or `chosen` by the person this time. */
  skipped?: {
    agent: string;
    targets: string[];
    detail: string;
    chosen?: boolean;
  }[];
  resources: {
    path: string;
    targets: string[];
    before_sha256: string | null;
    after_sha256: string | null;
    legacy_blocks_replaced: { tool: string }[];
    imported_duplicates_removed: number;
    /** Which texts, and in how many places; no text when the library has it encrypted. */
    imported_duplicates?: { note: string; text?: string; places: number }[];
    diff?: string;
    truncated?: boolean;
  }[];
  links: LinkChange[];
  /** The `replace_links` that are moved away, and those that have nothing to do with it. */
  replaced_links?: LinkChange[];
  kept_links?: LinkChange[];
  legacy_entries: LegacyEntry[];
  manual_steps: string[];
  reload_required: string[];
  unverified_native_capabilities: { agent: string; reason: string }[];
  backup_root?: string;
}
/** The service lists every link it answers for, also those that lead there already. */
const moved = (plan: TakeoverPreview) =>
  plan.links.filter((l) => l.original_target !== l.new_target);
/** The agents have it all: taking over once more would write nothing. */
export const nothingToTake = (plan: TakeoverPreview) =>
  plan.ready &&
  !moved(plan).length &&
  plan.resources.every((r) => r.before_sha256 === r.after_sha256);
/** A file the takeover changes: what happens to it, what it takes the place of, and in
 * `targets` which landings read it. */
export type PlanFile = TakeoverPreview["resources"][number] & {
  change: "create" | "modify" | "remove";
  note: string;
};
/** `local.takeover`. */
export interface TakenOver {
  batch_id: string;
  backup_path: string;
  written_paths: string[];
  reload_required: string[];
  manual_steps: string[];
  unverified_native_capabilities: { agent: string; reason: string }[];
}

const legacy = (takeover: string): Record<LegacyEntry["state"], string> => ({
  manual_only: "要你自己停用",
  active: `${takeover}时会暂停`,
  writing: "正在写，等它结束",
  paused: "已经停了",
  unknown: "看不出停没停",
});

/** The agents the person leaves out of this one takeover, and how to change that. */
export interface Skip {
  agents: string[];
  set: (agents: string[]) => void;
}
/** What `local.takeover_preview` and `local.takeover` take for it. */
export const skipParams = ({ agents }: Skip) =>
  agents.length ? { skip: [...agents].sort() } : {};

/** Agents the takeover leaves out, why, and how to add them. */
export function Skipped({ plan, skip }: { plan: TakeoverPreview; skip: Skip }) {
  if (!plan.skipped?.length) return null;
  return (
    <ul className="rows" aria-label="跳过的 agent">
      {plan.skipped.map(({ agent, detail, chosen }) => (
        <li key={agent}>
          <span>
            <AgentLabel agent={agent} />
            <small>
              <Said text={detail} />
            </small>
          </span>
          {chosen ? (
            <button
              type="button"
              aria-label={`不跳过 ${agentName(agent)}`}
              onClick={() => skip.set(skip.agents.filter((a) => a !== agent))}
            >
              不跳过
            </button>
          ) : (
            <span className="tag">跳过</span>
          )}
        </li>
      ))}
    </ul>
  );
}

/** Which old content of a file the managed text takes the place of. */
const replacedIn = (
  r: TakeoverPreview["resources"][number],
  imported: string,
) =>
  [
    ...r.legacy_blocks_replaced.map((b) => `${oneLine(b.tool)} 写的一段`),
    ...(r.imported_duplicates_removed
      ? [`${r.imported_duplicates_removed} 处${imported}的原文`]
      : []),
  ].join("、");

/**
 * The whole plan of a takeover, the same in the first-start wizard and on 本机应用: why not
 * yet, or what every agent gets, each file, the backup, and what is left to the person. The
 * button that takes over belongs to the page.
 */
/** Why the whole takeover waits, said for this page; core's sentence stays under 「详细」. */
const BLOCKED: Record<string, string> = {
  revert_incomplete: "上次整批退回没有做完，先把它做完",
  pending_transaction: "上一次写入没有做完，先恢复它",
  legacy_writer_unverified: "看不出旧的同步工具停没停，先确认它停了",
  unreviewed_worktree: "知识库文件夹里有还没存好的改动，先处理它们",
  invalid_library: "知识库的内容没有通过检查，先修好它",
  incomplete_snapshot: "有第三方技能还没有导入完整，先把它补全",
  merge_driver_mismatch: "布局里用到的合并程序没有通过检查",
  auto_memory_forbidden: "这里是 agent 自己的记忆，Continuo 不能写",
  render_failed: "算不出要写给这个 agent 的内容",
  blocked_plan: "有一处现在不能写",
  unknown_effect: "有一处改动看不出会带来什么影响，先不写",
  planner_conflict: "两处内容要写到同一个地方",
};
function Blocker({ of }: { of: TakeoverPreview["blockers"][number] }) {
  const title = useTitle();
  const words = BLOCKED[of.kind];
  return (
    <>
      {of.target && `${title(of.target)}：`}
      {words ?? <Said text={of.detail} />}
      {words && <Fold title="详细">{oneLine(of.detail)}</Fold>}
    </>
  );
}

export function TakeoverPlan({
  plan,
  skip,
  retry,
  why,
  renderEffects = (effects) => <Effects effects={effects} />,
  renderFiles = (files) => (
    // Dozens of skills are hundreds of files; the button below stays within reach.
    <div className="plan-files">
      <Files files={files} />
    </div>
  ),
  handover = false,
}: {
  plan: TakeoverPreview;
  skip: Skip;
  /** Shown with the blockers. */
  retry: ReactNode;
  /** More about the blockers. */
  why?: ReactNode;
  /** Draws the effects that are left in their place, e.g. grouped by landing. */
  renderEffects?: (effects: Effect[]) => ReactNode;
  /** Draws the files that change, e.g. grouped by the configurations in `targets`. */
  renderFiles?: (files: PlanFile[]) => ReactNode;
  /** Says it in the words of the new pages: 交接, and 收进来. */
  handover?: boolean;
}) {
  const takeover = handover ? "交接" : "接管";
  const reopen = useReopen();
  const replaced = plan.replaced_links ?? [];
  const kept = plan.kept_links ?? [];
  const chosen = new Set(replaced.map((link) => link.path));
  const files: PlanFile[] = plan.resources
    .filter((r) => r.before_sha256 !== r.after_sha256 && !chosen.has(r.path))
    .map((r) => ({
      ...r,
      change: !r.before_sha256
        ? ("create" as const)
        : !r.after_sha256
          ? ("remove" as const)
          : ("modify" as const),
      note: replacedIn(r, handover ? "已经收进来" : "已经导入知识库"),
    }));
  const repeats = plan.resources.flatMap((r) =>
    (r.imported_duplicates ?? []).map((d) => ({ ...d, path: r.path })),
  );
  const links = moved(plan).filter((link) => !chosen.has(link.path));
  // The same instructions come again among the steps; they belong to the tool.
  const steps = plan.manual_steps.filter(
    (step) =>
      !plan.legacy_entries.some((e) => step.includes(e.stop_instructions)),
  );
  const skippable = [
    ...new Set(plan.blockers.flatMap((b) => (b.may_skip ? [b.may_skip] : []))),
  ];
  // Those released before are written together with the rest, and have no entry here.
  const unreleased = plan.effects.filter(
    (e) => e.kind === "secret_destination" && e.entry,
  );
  const waiting = [...new Set(unreleased.map((e) => oneLine(e.entry!)))];
  const without = [...new Set(unreleased.flatMap((e) => e.path ?? []))];
  // The links are asked about by `OldLinks`, above the plan.
  const blockers = plan.blockers.filter((b) => b.kind !== "unverified_link");
  // Said once, for all of them: these are links that go, not the agent's files. Nor does a secret
  // go anywhere before it is released, which `waiting` says.
  const effects = plan.effects.filter(
    (e) =>
      !unreleased.includes(e) &&
      (e.kind !== "deletion" || !e.path || !chosen.has(e.path)),
  );
  return (
    <section className="plan" aria-label={`${takeover}计划`}>
      {!plan.ready && (blockers.length > 0 || !plan.blockers.length) && (
        <div className="notice error" role="alert">
          <strong>
            还不能{takeover}，先解决这 {blockers.length} 处
          </strong>
          <Bullets
            items={blockers.map((blocker) => (
              <>
                <Blocker of={blocker} />
                {blocker.path && !blocker.detail.includes(blocker.path) && (
                  <div>
                    <PathText path={blocker.path} />
                  </div>
                )}
              </>
            ))}
          />
          {skippable.length > 0 && (
            <>
              <p>
                也可以这次先跳过它：它的文件一个字不动，知识库也不写它，其他的照常
                {takeover}。以后能用了，再{takeover}一次。
              </p>
              <div className="actions">
                {skippable.map((agent) => (
                  <button
                    key={agent}
                    type="button"
                    onClick={() =>
                      skip.set([...new Set([...skip.agents, agent])])
                    }
                  >
                    这次先跳过 {agentName(agent)}
                  </button>
                ))}
              </div>
            </>
          )}
          {why}
          {retry}
        </div>
      )}
      <h3>
        {handover
          ? `一起交接 ${plan.targets.length} 份配置`
          : `一起接管 ${plan.targets.length} 个`}
      </h3>
      <ul className="rows">
        {plan.targets.map((target) => (
          <li key={target.id}>
            <span>
              <LandingLabel agent={target.agent} landing={target.id} />
              <small>
                <PathText path={target.home} />
              </small>
            </span>
            <Contents target={target} />
          </li>
        ))}
      </ul>
      <Skipped plan={plan} skip={skip} />
      <h3>会改这些文件</h3>
      {plan.ready || files.length > 0 ? (
        renderFiles(files)
      ) : (
        <p className="muted">上面的都解决以后，才能列出会改哪些文件。</p>
      )}
      {repeats.length > 0 && (
        <Fold
          title={`会删掉 ${repeats.reduce((n, r) => n + r.places, 0)} 处重复的原文`}
        >
          <p className="muted">
            它们和知识库里的文字一模一样，或者是它以前的版本。留着的话 agent
            会读两遍。备份里有原来的文件。
          </p>
          <ul className="files" aria-label="会删掉的原文">
            {repeats.map((r, index) => (
              <li key={index}>
                <PathText path={r.path} />
                <small>
                  {r.places} 处，笔记「{r.note}」
                </small>
                {r.text ? (
                  <pre>{visible(r.text)}</pre>
                ) : (
                  <small>它在知识库里是加密的，这里不显示原文。</small>
                )}
              </li>
            ))}
          </ul>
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
          <ul className="files">
            {kept.map((link) => (
              <li key={link.path}>
                <PathText path={link.path} />
                {link.original_target && (
                  <small>
                    指向 <PathText path={link.original_target} />
                  </small>
                )}
              </li>
            ))}
          </ul>
        </Fold>
      )}
      {links.length > 0 && (
        <Fold title={`${links.length} 个链接会改指向`}>
          <ul className="files">
            {links.map((link) => (
              <li key={link.path}>
                <PathText path={link.path} />
                <small>
                  {link.original_target ? (
                    <>
                      原来指向 <PathText path={link.original_target} />
                    </>
                  ) : (
                    "原来没有"
                  )}
                  {link.new_target ? (
                    <>
                      ，以后指向 <PathText path={link.new_target} />
                    </>
                  ) : (
                    "，以后是普通文件"
                  )}
                </small>
              </li>
            ))}
          </ul>
        </Fold>
      )}
      <p className="muted">
        文件里不归 Continuo 管的设置原样保留。
        {handover ? "已经收进来" : "已经导入"}
        的原文会换成受管的那一份，不会出现两遍。
      </p>
      {plan.ready &&
        (effects.length > 0 || !plan.effects.length) &&
        renderEffects(effects)}
      {waiting.length > 0 && (
        <>
          <p className="warn-text">
            {takeover}后，{waiting.join("、")} 会先断开：这些文件里先不写密钥，
            {takeover}以后放行了才能再用。
          </p>
          <ul className="files">
            {without.map((path) => (
              <li key={path}>
                <PathText path={path} />
              </li>
            ))}
          </ul>
        </>
      )}
      <Degradations items={plan.targets.flatMap((t) => t.degradations)} />
      <h3>备份在哪</h3>
      <p>
        {plan.backup_root ? (
          <>
            原来的文件会先备份到 <PathText path={plan.backup_root} />
          </>
        ) : (
          "原来的文件会先备份，确认后显示具体位置。"
        )}
      </p>
      {plan.legacy_entries.length > 0 && (
        <>
          <h3>哪些旧工具要停用</h3>
          <p className="muted">
            Continuo 不会动旧工具的仓库和服务。它们再写回来时，这里会报警。
          </p>
          <ul className="rows">
            {plan.legacy_entries.map((entry) => (
              <li key={entry.id}>
                <span>
                  <strong>{oneLine(entry.name)}</strong>
                  <small>
                    <Said text={entry.stop_instructions} />
                  </small>
                </span>
                <span
                  className={entry.state === "paused" ? "tag done" : "tag warn"}
                >
                  {legacy(takeover)[entry.state]}
                </span>
              </li>
            ))}
          </ul>
        </>
      )}
      <Listed title="要你自己做的" items={steps} />
      <Listed
        title={`${takeover}后要重新加载`}
        items={plan.reload_required.map(reopen)}
      />
      {plan.unverified_native_capabilities.length > 0 && (
        <Fold title="还没有在真实 agent 上验证过的地方">
          <Bullets
            items={plan.unverified_native_capabilities.map((u) => (
              <Said text={u.reason} />
            ))}
          />
        </Fold>
      )}
    </section>
  );
}

/** What one agent gets: how much, and on request which. */
function Contents({ target }: { target: TakeoverPreview["targets"][number] }) {
  const parts = (
    [
      ["条常驻", target.always_notes],
      ["条按需", target.on_demand_notes],
      ["个技能", [...target.skills, ...target.vendor_skills]],
      ["个 MCP 连接", target.mcp],
    ] as const
  ).filter(([, ids]) => ids.length);
  if (!parts.length) return <span className="muted">没有内容</span>;
  return (
    <Fold
      title={parts.map(([unit, ids]) => `${ids.length} ${unit}`).join(" · ")}
    >
      <Bullets
        items={parts.map(
          ([unit, ids]) => `${unit.slice(1).trim()}：${ids.join("、")}`,
        )}
      />
    </Fold>
  );
}
