import type { ReactNode } from "react";
import { PathText } from "./PathText";
import { agentName, useAgentOf, useAgents, useNames, useTitle } from "./agents";
import { changesOf, type CodeChange, type Declined } from "./decisions";
import { Said } from "./plain";
import { useShell } from "./shell";
import { rightNow, SyncAgain, type Sorted } from "./stopped";
import type { LocalStatus } from "./saveStates";
import { oneLine, visible } from "./visible";

/** What both pages that name waiting entries read of `sync.held`. */
export interface HeldEntry {
  /** `target:slot:id`, what `sync.decide` takes. */
  item: string;
  /** The version in use here; `null`: not installed yet. */
  base: string | null;
  /** The version that would replace it; `null`: it would be removed here. */
  candidate: string | null;
  reasons: { reason: string; kind?: string; stuck?: boolean }[];
  kept_packages?: KeptPackage[];
  /**
   * It waits for this place to be put right, not for a decision. `target` is the landing the place
   * is of, which may be another one that shares it.
   */
  unreachable?: Unreached;
}
/** A skill folder that stays as a whole, because these files in it are not Continuo's to remove. */
export interface KeptPackage {
  path: string;
  entry: string;
  targets: string[];
  /** `foreign`: Continuo did not write it; `edited`: changed by hand since. */
  files: { path: string; reason: "foreign" | "edited" }[];
}

/** The landing got another folder: the same entry is written there and removed here. */
export const isMove = ({ base, candidate, reasons }: HeldEntry) =>
  base !== null &&
  candidate !== null &&
  reasons.some((r) => r.reason === "effect" && r.kind === "layout_change");
export const isSameText = (h: HeldEntry) => h.base === h.candidate;

const SLOTS: Record<string, string> = {
  always: "常驻内容",
  on_demand: "按需内容",
  skill: "技能",
  mcp: "MCP",
};
/** `target:slot:id` or `slot:id` as people read it. */
export function useItemName() {
  const nameOf = useNames();
  return (item: string): { name: string; slot: string; target?: string } => {
    const parts = item.split(":");
    const at = SLOTS[parts[0]] && parts.length < 3 ? 0 : 1;
    const id = parts.slice(at + 1).join(":");
    return {
      target: at ? parts[0] : undefined,
      slot: SLOTS[parts[at]] ?? "",
      name: id ? nameOf(parts[at], id) : visible(item),
    };
  };
}

const KEPT = { foreign: "不是 Continuo 写的", edited: "被手改过" };
/** Which folders stay on this machine, and the files that are the reason. */
export function KeptPackages({ items }: { items?: KeptPackage[] }) {
  return items?.map((kept) => (
    <div key={kept.path} className="inset">
      <strong>整个文件夹都会留下</strong>
      <p>
        <PathText path={kept.path} />
      </p>
      <p>里面有这些文件，Continuo 不会删。先把它们移走，才能一起移除。</p>
      <ul className="bullets">
        {kept.files.map((file) => (
          <li key={file.path}>
            <PathText path={file.path} />{" "}
            <small>{KEPT[file.reason] ?? "现在不能删"}</small>
          </li>
        ))}
      </ul>
    </div>
  ));
}

/** A landing that was not written because of one place on this machine; `reason` says what helps. */
export interface Unreached {
  target: string;
  agent: string;
  path: string;
  reason: string;
  /** The library of this machine waits for this place as well. */
  library?: boolean;
}
/** What else there is to say of a round that left such places out. */
export const besides = (items: Unreached[]) =>
  items.some((i) => i.library)
    ? "知识库也先停在这台电脑确认过的版本"
    : "别的都正常";
/** Landings that stand still only because they share the place of another one. */
type Standing = Pick<HeldEntry, "item" | "unreachable">;
export const sharersOf = (entries: Standing[] = []): Unreached[] =>
  entries.flatMap(({ item, unreachable }) => {
    const target = item.split(":")[0];
    return unreachable && unreachable.target !== target
      ? [{ ...unreachable, target }]
      : [];
  });
/** What becomes of entries that wait for a place on this machine, once it is right again. */
export const GOES_ON =
  "按提示处理好以后，下一次同步会接着写，带命令或脚本这类的会先问你。";
/** Every landing that stands still, once, however many of its places are the reason. */
export const standStill = (items: Unreached[] = [], entries?: Standing[]) =>
  new Set([...items, ...sharersOf(entries)].map((i) => i.target));

/**
 * Only these stand still. Nothing has to be clicked once the place is right again. `held`: what
 * waits, for the landings that share such a place; how many there are is only said with it.
 */
export function UnreachedLandings({
  items,
  held,
}: {
  items?: Unreached[];
  held?: HeldEntry[];
}) {
  const title = useTitle();
  if (!items?.length) return null;
  const all = standStill(items, held);
  const own = standStill(items);
  return (
    <div className="notice warn">
      <strong>
        {held ? `${all.size} 个` : "有"}落点这次没有更新，{besides(items)}
      </strong>
      <ul className="bullets">
        {items.map(({ target, path, reason }) => (
          <li key={`${target} ${path}`}>
            {title(target)}：
            <PathText path={path} /> {visible(reason).replace(/。$/, "")}。
          </li>
        ))}
        {[...all]
          .filter((target) => !own.has(target))
          .map((target) => (
            <li key={target}>{title(target)}：用的是同一个位置，一起停着。</li>
          ))}
      </ul>
      <p>{GOES_ON}</p>
    </div>
  );
}

/** A link into the library that Continuo can neither move nor point at a copy. */
export interface LinkInTheWay {
  path: string;
  reason: string;
  next: string;
}
/**
 * The library's folder stays at the version this machine agreed to: what lets it go on. Links are
 * told one by one below ([`LinksInTheWay`]).
 */
export function StaysBack({
  back,
  children,
}: {
  back?: LocalStatus["held_back"];
  children?: ReactNode;
}) {
  if (!back?.next || (back.links?.length && !back.items.length)) return null;
  return (
    <section className="notice" aria-label="知识库文件夹停在旧的一版">
      <strong>知识库文件夹还停在这台电脑同意过的那一版</strong>
      <p>
        <Said text={back.next} />。
      </p>
      {children}
    </section>
  );
}

/** Nothing waits for a decision because of these, so nothing else says why there is no update. */
export function LinksInTheWay({
  status,
  action,
}: {
  status?: Pick<LocalStatus, "held_back" | "left"> & {
    targets: Pick<
      LocalStatus["targets"][number],
      "target" | "agent" | "regions"
    >[];
  };
  /** Where the page has no button of its own to sync with. */
  action?: ReactNode;
}) {
  const { layout } = useAgents();
  const title = useTitle();
  const links = status?.held_back?.links;
  if (!links?.length) return null;
  const { left = [], targets } = status!;
  const ownerOf = (path: string) => {
    const row =
      [...left, ...targets].find((r) =>
        r.regions.some(({ region }) => region.path === path),
      ) ?? left.find((r) => path.startsWith(`${r.home}/`));
    if (!row) return "";
    const { target, agent } = row;
    // The layout no longer names one that left it.
    return layout?.targets.some((t) => t.id === target) || target === agent
      ? title(target)
      : `${agentName(agent)}（${oneLine(target)}）`;
  };
  return (
    <section className="notice warn" aria-label="挡着更新的链接">
      <strong>知识库的更新还没有在这台电脑上生效</strong>
      <p>要先处理{links.length > 1 && `这 ${links.length} 处`}：</p>
      <ul className="bullets">
        {links.map(({ path, reason, next }) => {
          const owner = ownerOf(path);
          return (
            <li key={path}>
              {owner && `${owner} 的 `}
              <PathText path={path} />
              <br />
              为什么停着：这里直接读知识库文件夹里的内容，一更新就会跟着变。本来可以先替它留一份现在的内容，但{" "}
              <Said text={reason} />。
              <br />
              怎么处理：
              <Said text={next} />。
            </li>
          );
        })}
      </ul>
      <p>处理好以后，再同步一次就会更新。</p>
      {action}
    </section>
  );
}

/**
 * What holds up entries that are not decided now, each place or agent once.
 */
export function StandsStill({
  rows,
  stopped,
}: {
  rows: Sorted<HeldEntry>[];
  /** As `sync.held` has it: landings whose agent is not right now. */
  stopped?: { target: string }[];
}) {
  const title = useTitle();
  const agentOf = useAgentOf();
  const lines = new Map<string, { names: Set<string>; why: ReactNode }>();
  for (const { item, unreachable } of rows.map((r) => r.tied ?? r)) {
    const right = !unreachable && rightNow(item, stopped);
    const key = unreachable
      ? `${unreachable.path} ${unreachable.reason}`
      : String(right);
    const line = lines.get(key) ?? {
      names: new Set(),
      why: unreachable ? (
        <>
          ：
          <PathText path={unreachable.path} /> {visible(unreachable.reason)}。
        </>
      ) : right ? (
        " 的版本已经可以用了，还差再同步一次。"
      ) : (
        " 的版本现在不能用，所以先不写它。"
      ),
    };
    // A place is of a landing, a version of the whole agent.
    line.names.add(
      unreachable ? title(unreachable.target) : agentOf(item.split(":")[0]),
    );
    lines.set(key, line);
  }
  return (
    <ul className="bullets">
      {[...lines].map(([key, { names, why }]) => (
        <li key={key}>
          {[...names].join("、")}
          {why}
        </li>
      ))}
    </ul>
  );
}
/** The agents are right again, and nothing goes on before the next round. */
export function RightAgain({ targets }: { targets: string[] }) {
  const agents = new Set(targets.map(useAgentOf()));
  return (
    <div className="notice">
      <strong>{[...agents].join("、")} 的版本已经可以用了，还没再同步</strong>
      <p>再同步一次，能自动写入的就会接着写，带命令或引用这类的会先问你。</p>
      <SyncAgain />
    </div>
  );
}
export const SAME_COPY =
  "它们用的是同一份代码，只能一起换，所以有一处停着，别处也先用旧的。处理好以后，下一次同步会先问你。";

/**
 * Where what stops a landing is decided: each change of library code has a button that leads
 * right to it, the rest one to the list.
 */
export function ToDecide({
  items,
  changes,
}: {
  /** `target:slot:id`, as `details.items` of a refusal names them. */
  items: string[];
  changes?: CodeChange[] | null;
}) {
  const { openPage } = useShell();
  const groups = changesOf(changes, items);
  const rest = items.filter(
    (item) => !groups.some((g) => g.items.some((i) => i.item === item)),
  );
  const go = (item: string, text: string) => (
    <button
      key={item}
      type="button"
      onClick={() => openPage("sync", "waiting", item)}
    >
      {text}
    </button>
  );
  return (
    <>
      {groups.map((g) => go(g.items[0].item, "去处理这一处代码变化"))}
      {rest.length > 0 && go(rest[0], "去同步页决定")}
    </>
  );
}

/** As `sync.status` has it. */
export type DeclinedHere = Omit<Declined, "files">;
export const declinedText = ({ by }: Pick<Declined, "by">) =>
  by === "undo"
    ? "这处代码你撤回了，还在用旧的"
    : "这处代码你选了不要，还在用旧的";
/** Stays for as long as the old code is in use. Nobody has to do anything about it. */
export function StillOld({
  changes,
  together,
}: {
  changes?: DeclinedHere[];
  /** Where the other entries follow again one by one: why these do not. */
  together?: boolean;
}) {
  const { openPage } = useShell();
  const nameOf = useNames();
  return changes?.map((change) => {
    const names = [
      ...change.connections.map((id) => nameOf("mcp", id)),
      ...change.skills.map((id) => nameOf("skill", id)),
    ];
    const { item } = change.items[0];
    return (
      <div key={item} className="notice" role="note">
        <p>
          {declinedText(change)}：{names.join("、")}。
          {together &&
            change.items.length > 1 &&
            "这几项不能单独恢复，要一起重新决定。"}
        </p>
        <button type="button" onClick={() => openPage("sync", "waiting", item)}>
          重新决定
        </button>
      </div>
    );
  });
}
