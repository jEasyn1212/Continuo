import { PathText } from "./PathText";
import { useNames, useTitle } from "./agents";
import { visible } from "./visible";

/** What both pages that name waiting entries read of `sync.held`. */
export interface HeldEntry {
  /** `target:slot:id`, what `sync.decide` takes. */
  item: string;
  /** The version in use here; `null`: not installed yet. */
  base: string | null;
  /** The version that would replace it; `null`: it would be removed here. */
  candidate: string | null;
  reasons: { reason: string; kind?: string }[];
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
}
/** One landing may be listed for several places. */
export const landingsOf = (items: { target: string }[] = []) =>
  new Set(items.map((i) => i.target)).size;

/** Entries somebody can decide now, and those that stand still because of a place. */
export function byPlace<T extends { unreachable?: Unreached }>(
  entries: T[] = [],
) {
  return {
    decide: entries.filter((e) => !e.unreachable),
    parked: entries.filter((e) => e.unreachable),
  };
}
/** Landings that stand still only because they share the place of another one. */
export const sharersOf = (entries: HeldEntry[] = []): Unreached[] =>
  entries.flatMap(({ item, unreachable }) => {
    const target = item.split(":")[0];
    return unreachable && unreachable.target !== target
      ? [{ ...unreachable, target }]
      : [];
  });

/**
 * Only these stand still. Nothing has to be clicked once the place is right again. `held`: what
 * waits, for the landings that share such a place.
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
  const sharers = new Set(sharersOf(held).map((s) => s.target));
  for (const { target } of items) sharers.delete(target);
  return (
    <div className="notice warn">
      <strong>
        {landingsOf(items) + sharers.size} 个落点这次没有更新，别的都正常
      </strong>
      <ul className="bullets">
        {items.map(({ target, path, reason }) => (
          <li key={`${target} ${path}`}>
            {title(target)}：
            <PathText path={path} /> {visible(reason)}。
          </li>
        ))}
        {[...sharers].map((target) => (
          <li key={target}>{title(target)}：用的是同一个位置，一起停着。</li>
        ))}
      </ul>
      <p>处理好以后不用点什么，下一次同步会接着写。</p>
    </div>
  );
}
