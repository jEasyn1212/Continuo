import { PathText } from "./PathText";
import { useNames } from "./agents";
import { changesOf, type CodeChange, type Declined } from "./decisions";
import { useShell } from "./shell";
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
export function StillOld({ changes }: { changes?: DeclinedHere[] }) {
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
        </p>
        <button type="button" onClick={() => openPage("sync", "waiting", item)}>
          重新决定
        </button>
      </div>
    );
  });
}
