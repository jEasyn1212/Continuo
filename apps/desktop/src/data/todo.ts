/*
 * 「待处理」里有哪几件。侧栏的数字、待处理页、别的页上「有 N 件等你」都从这里来，只算一遍。
 * 只有纯计算：读到了什么就算什么，读不到的由外面说明，不猜。
 *
 * 不算进来的：agent 版本不对先不写的、没联网、还没写进去过的配置、推不上去。它们不用人在这里决定，
 * 写在各自的页上。
 */
import {
  byWaiting,
  type Beside,
  type CodeChange,
  cutShort,
  isMove,
  isSameText,
  oneLine,
  type ReleaseRow,
  type SyncStatus,
  type TakeoverStatus,
  together,
} from "../common";
import {
  editsOf,
  givenBack,
  heldOf,
  notStarted,
} from "../common/machine/states";
import type {
  Alert,
  LeftBehind,
  MachineStatus,
  Region,
} from "../common/machine/types";
import type {
  Conflict,
  DeviceList,
  Held,
  HeldList,
  Recipients,
  SecretList,
  Status,
} from "../common/sync/model";

interface Base {
  /** 放进地址里的名字；同一件事再读一遍还是它。 */
  id: string;
  title: string;
  /** 一行说哪来的、影响哪几份。 */
  from: string;
  /** 什么时候来的，秒。不知道就没有。 */
  at?: number;
  /** 影响哪几份配置。 */
  configs: string[];
  /** 它挡着别的事，排最前。 */
  first?: boolean;
}
export type Todo = Base &
  (
    | { kind: "cut"; cut: NonNullable<SyncStatus["interrupted"]> }
    | { kind: "damaged"; damaged: NonNullable<SyncStatus["damaged"]> }
    | {
        kind: "revert";
        revert: NonNullable<TakeoverStatus["revert_incomplete"]>;
      }
    | { kind: "lost" }
    | { kind: "old_tool"; alerts: Alert[] }
    | { kind: "copies"; copies: NonNullable<TakeoverStatus["edited_copies"]> }
    /** 一次同步里两边都改过的，一起选、一起交。`contents` 读不到时没有。 */
    | { kind: "conflict"; entries: string[]; contents?: Conflict[] }
    /**
     * 停下来等你点头的一处改动。`rows` 里每一行交给 `sync.decide` 一次；`change` 有值时是同一处代码，
     * 一次交完。`about`：连接变了、会运行的东西变了、要拿掉、那里已有 agent 自己的、别的。
     */
    | {
        kind: "change";
        about: "connection" | "program" | "remove" | "own" | "other";
        rows: Held[];
        change?: CodeChange;
        /** 只是跟着一起换的连接或条目，放在主标题后面一行说明。 */
        follow?: string;
      }
    /** 写进去以后在外面被改过的一处。几份配置共用一个文件时只算一处。 */
    | { kind: "edited"; target: string; region: Region }
    | { kind: "keys"; rows: KeyRow[] }
    | { kind: "join"; device: NonNullable<DeviceList["pending"]>[number] }
    | { kind: "roster"; review: Recipients }
    | { kind: "offline"; summary: NonNullable<Status["summary"]> }
    | { kind: "outside"; count: number; paths?: string[] }
    | { kind: "apart"; places: Beside[] }
    | { kind: "links"; links: { path: string; reason: string; next: string }[] }
    /** 一份配置搬走以后留下的，搬过几次就有几行；移除是一份计划。 */
    | { kind: "left"; target: string; rows: LeftBehind[] }
  );
export type TodoKind = Todo["kind"];
/**
 * 一条连接在一份配置里要用密钥。`group` 说它在 `secret.list` 的哪一组；`unsure`：库和仓库里的不一样，
 * 本机服务现在说不准，先同步才知道。
 */
export interface KeyRow {
  target: string;
  entry: string;
  ids: string[];
  group: "first" | "again" | "alone" | "pending" | "unsure";
  row?: ReleaseRow;
}

export interface Sources {
  sync: Status | null;
  held?: HeldList;
  machine?: MachineStatus;
  devices?: DeviceList;
  secrets?: SecretList;
  /** 上次说得准时已经允许过的，`allowedIn` 给的那种写法。 */
  allowed?: string[];
}
/** 怎么称呼库里的一条和一份配置。 */
export interface Say {
  entry: (kind: string | null, id: string) => string;
  config: (target: string) => string;
}

const unique = <T>(list: T[]) => [...new Set(list)];
const fileName = (path: string) => path.split("/").pop() || path;
const some = (names: string[]) =>
  names.length > 2
    ? `${names.slice(0, 2).join("、")} 等 ${names.length} 份配置`
    : names.join("、");

export function todosOf(sources: Sources, say: Say): Todo[] {
  const { sync, held, machine, devices, secrets, allowed } = sources;
  const out: Todo[] = [];
  const where = (targets: string[]) => some(targets.map(say.config));

  const cut = sync?.interrupted ?? machine?.interrupted;
  const takeover = machine?.takeover;
  // 停在半路的交接和还原，服务两处都答，只有接着还原那一处走得下去：算一件。
  if (cut && !takeover?.revert_incomplete)
    out.push({
      id: "cut",
      kind: "cut",
      title: "上次没写完，先收好它",
      from: `${cutShort(cut.method)}，${cut.changed} 个文件可能只写了一部分`,
      configs: [],
      first: true,
      cut,
    });
  if (sync?.damaged)
    out.push({
      id: "damaged",
      kind: "damaged",
      title: "有一份记录读不了",
      from: "修好之前，什么都不写",
      configs: [],
      first: true,
      damaged: sync.damaged,
    });

  if (takeover?.revert_incomplete)
    out.push({
      id: "revert",
      kind: "revert",
      title: `上次${cut?.method === "local.takeover" ? "交接" : "还原"}没有做完`,
      from: `还剩 ${takeover.revert_incomplete.paths.length} 个文件`,
      at: takeover.revert_incomplete.recorded_at,
      configs: [],
      first: true,
      revert: takeover.revert_incomplete,
    });
  if (takeover?.lost)
    out.push({
      id: "lost",
      kind: "lost",
      title: "交接的记录不见了",
      from: "处理好之前，什么都不写",
      configs: [],
      first: true,
    });
  const tools = new Map<string, Alert[]>();
  for (const alert of takeover?.alerts ?? []) {
    const tool = alert.tool ?? alert.marker;
    tools.set(tool, [...(tools.get(tool) ?? []), alert]);
  }
  for (const [tool, alerts] of tools) {
    const configs = unique(alerts.flatMap((a) => a.targets));
    out.push({
      id: `old:${tool}`,
      kind: "old_tool",
      title: alerts[0].tool
        ? `${oneLine(tool)} 又写回来了`
        : "旧工具又写回来了",
      from: `${where(configs)}，先不写它们`,
      configs,
      first: true,
      alerts,
    });
  }

  if (sync?.conflicts.length) {
    const [entry] = sync.conflicts;
    const [layer, ...rest] = entry.split("/");
    out.push({
      id: "conflict",
      kind: "conflict",
      title:
        sync.conflicts.length > 1
          ? `两台电脑都改了 ${sync.conflicts.length} 处`
          : `两台电脑都改了「${say.entry(layer, rest.join("/"))}」`,
      from: "选好之前，先不同步",
      configs: [],
      entries: sync.conflicts,
      contents: held?.conflicts,
    });
  }

  const keys = keysOf(secrets, machine, allowed);
  const edits = editedPlaces(machine, sync?.held);
  // 现在不由这里写的那份，服务不收对它的决定。已经不在这一套里的不算：拿掉它写过的，正要人点头。
  const closed = (machine?.targets ?? [])
    .map((t) => t.target)
    .filter((id) => idle(machine, id));
  const decidable = held && {
    ...held,
    held: held.held.filter((h) => !closed.includes(h.key.target)),
  };
  out.push(...changesOf(decidable, keys, edits, say, where));
  for (const { region, targets } of edits) {
    const { path, locator } = region.region;
    const file = fileName(path);
    const [only, more] = region.candidates ?? [];
    const what =
      locator && only && !more ? say.entry(only.kind, only.id) : file;
    out.push({
      id: `edited:${path}${locator ? `#${locator}` : ""}`,
      kind: "edited",
      title:
        region.status === "deleted"
          ? `${what} 不见了`
          : region.status === "blocked"
            ? `${what} 现在的样子认不出来`
            : `${what} 在外面被改过`,
      from:
        where(targets) +
        (region.status === "conflict" ? "，库里也有新的一版" : ""),
      configs: targets,
      target: targets[0],
      region,
    });
  }

  if (keys.length) {
    const entries = unique(keys.map((k) => k.entry));
    const configs = unique(keys.map((k) => k.target));
    const unsure = keys.every((k) => k.group === "unsure");
    const how = unsure ? "能不能用密钥还说不准" : "要用密钥";
    out.push({
      id: "keys",
      kind: "keys",
      title:
        entries.length > 1
          ? `${entries.length} 条连接${how}`
          : `${say.entry("mcp", entries[0])} ${how}`,
      from: unsure
        ? secrets?.held_back
          ? "库停在旧的一版，处理好才知道"
          : "先同步一次才知道"
        : where(configs),
      configs,
      rows: keys,
    });
  }
  for (const device of devices?.pending ?? [])
    out.push({
      id: `join:${device.device}`,
      kind: "join",
      title: `${oneLine(device.device)} 想加进来`,
      from: "新电脑",
      configs: [],
      device,
    });
  if (devices?.review)
    out.push({
      id: "roster",
      kind: "roster",
      title: "能看密钥的电脑变了",
      from: "核对过之前，先不发布密钥",
      configs: [],
      review: devices.review,
    });
  if (sync?.summary)
    out.push({
      id: "offline",
      kind: "offline",
      title: `离线这段时间来了 ${sync.summary.entries.length} 处改动`,
      from: "看过以后才会写进去",
      at: sync.summary.at,
      configs: unique(sync.summary.entries.map((item) => item.split(":")[0])),
      summary: sync.summary,
    });
  if (sync?.external_changes)
    out.push({
      id: "outside",
      kind: "outside",
      title: `仓库文件夹里有 ${sync.external_changes} 处改动不是这里存的`,
      from: "它们不会一起备份",
      configs: [],
      count: sync.external_changes,
      paths: sync.external_paths,
    });
  if (takeover?.edited_copies?.length)
    out.push({
      id: "copies",
      kind: "copies",
      title: "还原时留下的副本被改过",
      from: `${takeover.edited_copies.length} 处`,
      configs: [],
      copies: takeover.edited_copies,
    });
  const links = machine?.held_back?.links;
  if (links?.length)
    out.push({
      id: "links",
      kind: "links",
      title: "有链接挡着更新",
      from: `${links.length} 处要先处理`,
      configs: [],
      links,
    });
  // 等决定的那几处已经在上面了，决定完它自己就好。
  const asked = out.flatMap((t) =>
    t.kind === "change" ? t.rows.map((r) => r.item) : [],
  );
  const places = (sync?.disagreeing ?? []).filter(
    (one) => !one.items.length || !one.items.every((i) => asked.includes(i)),
  );
  if (places.length)
    out.push({
      id: "apart",
      kind: "apart",
      title: "共用一个文件的两份配置要的不一样",
      from: `${where(unique(places.map((p) => p.target)))}，先不动这个文件`,
      configs: unique(places.map((p) => p.target)),
      places,
    });
  const behind = machine?.left?.filter((l) => l.state === "left") ?? [];
  for (const target of unique(
    behind.filter((l) => l.removable).map((l) => l.target),
  )) {
    const rows = behind.filter((l) => l.target === target);
    out.push({
      id: `left:${target}`,
      kind: "left",
      title: "搬走以后，旧文件夹里还留着东西",
      from: rows.map((l) => oneLine(l.home)).join("、"),
      configs: [],
      target,
      rows,
    });
  }

  return out.sort(
    (a, b) =>
      Number(!!b.first) - Number(!!a.first) || (a.at ?? 0) - (b.at ?? 0),
  );
}

/** 这份配置现在根本不由这里写：没写过、退回过、放弃过。它的事不用现在决定。 */
const idle = (machine: MachineStatus | undefined, target: string) =>
  notStarted(machine, target) ||
  givenBack(machine, target) ||
  !!machine?.targets.find((t) => t.target === target)?.abandoned;

/** 库和仓库里的不一样，服务对每一条都答「说不准」，三组名单也是空的：那不是没有。 */
const blind = (secrets: SecretList) =>
  !!(secrets.sync_first || secrets.held_back);
export const pairOf = (target: string, entry: string) => `${target}/${entry}`;
/** 说得准的时候，哪几份配置的哪几条已经允许了，要的密钥一个不缺；说不准时没有。 */
export function allowedIn(secrets: SecretList): string[] | undefined {
  if (blind(secrets) || !secrets.uses) return undefined;
  const all = new Map<string, boolean>();
  for (const { target, entry, status } of secrets.uses) {
    if (!entry) continue;
    const pair = pairOf(target, entry);
    const fine = status === "granted" || status === "recorded";
    all.set(pair, fine && (all.get(pair) ?? true));
  }
  return [...all].filter(([, fine]) => fine).map(([pair]) => pair);
}

function keysOf(
  secrets: SecretList | undefined,
  machine: MachineStatus | undefined,
  allowed: string[] = [],
): KeyRow[] {
  if (!secrets) return [];
  const rows = (["first", "again", "alone"] as const).flatMap((group) =>
    (secrets[group] ?? []).map((row): KeyRow => {
      const { target, entry, ids } = row;
      return { target, entry, ids, group, row };
    }),
  );
  for (const { status, target, entry, id, with: also = [] } of secrets.uses ??
    []) {
    const unsure =
      status === "unknown" &&
      blind(secrets) &&
      !allowed.includes(pairOf(target, entry ?? ""));
    if (!(status === "pending" || unsure) || !entry) continue;
    if (machine && idle(machine, target)) continue;
    const group = unsure ? "unsure" : "pending";
    const known = rows.find(
      (r) => r.entry === entry && [target, ...also].includes(r.target),
    );
    if (!known) rows.push({ target, entry, ids: [id], group });
    else if (known.group === group && !known.ids.includes(id))
      known.ids.push(id);
  }
  return rows;
}

interface Edited {
  region: Region;
  targets: string[];
}
function editedPlaces(
  machine: MachineStatus | undefined,
  waiting: string[] = [],
): Edited[] {
  const places = new Map<string, Edited>();
  for (const { target, regions } of machine?.targets ?? []) {
    if (idle(machine, target)) continue;
    for (const region of editsOf(regions, heldOf(machine, target, waiting))) {
      const key = `${region.region.path}\0${region.region.locator ?? ""}`;
      const known = places.get(key);
      if (known) known.targets.push(target);
      else places.set(key, { region, targets: [target] });
    }
  }
  return [...places.values()];
}

const LOADS_EFFECT = /^连接「[^」]+」会从(?:知识库|库)(?:目录|文件夹)加载代码/;

function ownFileChanged(h: Held): boolean {
  const { slot, id } = h.key;
  return (h.changes ?? []).some(({ path }) => {
    if (slot === "skill")
      return (
        path.startsWith(`skills/${id}/`) ||
        path.startsWith(`vendor/${id}/`) ||
        path === `skills.d/${id}.toml`
      );
    if (slot === "mcp")
      return path === `mcp/${id}.toml` || path === `mcp/${id}.toml.age`;
    return path === `notes/${id}.md` || path === `notes/${id}.md.age`;
  });
}

/** 本身内容没变、只是因为从库里取代码而被带着一起换的条目。 */
export function isFollowing(h: Held): boolean {
  if (h.base === null || h.candidate === null || isMove(h)) return false;
  if (ownFileChanged(h)) return false;
  if (h.loads && h.base === h.candidate) return true;
  if (
    h.key.slot === "mcp" &&
    !h.effects.some((e) => e.kind === "mcp_connection") &&
    h.effects.some((e) => LOADS_EFFECT.test(e.detail))
  )
    return true;
  return h.base === h.candidate && h.key.slot === "mcp" && !h.changes?.length;
}

/** 同一处改动，只是给不同的配置：同一条、同一版旧的和新的、停下来的原因也一样。 */
const sameAs = ({ key, base, candidate, reasons, changes }: Held) =>
  JSON.stringify([key.slot, key.id, base, candidate, reasons, changes]);

function changesOf(
  list: HeldList | undefined,
  keys: KeyRow[],
  edits: Edited[],
  say: Say,
  where: (targets: string[]) => string,
): Todo[] {
  if (!list) return [];
  const { decide } = byWaiting(list.held, list.code_changes);
  // 只是在等别的那件事的，不另算一件：先处理被改过的文件，先允许用密钥。
  const covered = ({ key, reasons }: Held) =>
    reasons.length > 0 &&
    reasons.every(({ reason }) =>
      reason === "hand_edit"
        ? edits.some(
            (e) =>
              e.targets.includes(key.target) &&
              e.region.candidates?.some((c) => c.id === key.id),
          )
        : reason === "not_granted" &&
          keys.some((k) => k.target === key.target && k.entry === key.id),
    );
  const rows = decide.filter((h) => !covered(h));
  const at = new Map(rows.map((h) => [h.item, h]));
  const groups = new Map<string, { rows: Held[]; change?: CodeChange }>();
  for (const items of together(rows, list.code_changes)) {
    const found = items.flatMap((item) => at.get(item) ?? []);
    if (!found.length) continue;
    const change = list.code_changes?.find((c) =>
      c.items.some((i) => items.includes(i.item)),
    );
    const key = found.length > 1 || change ? found[0].item : sameAs(found[0]);
    const known = groups.get(key);
    if (known) known.rows.push(...found);
    else groups.set(key, { rows: found, change });
  }
  const used = new Map<string, number>();
  return [...groups.values()].map(({ rows, change }): Todo => {
    const changed = rows.filter((h) => !isFollowing(h));
    const following = changed.length ? rows.filter(isFollowing) : [];
    const primary = changed.length ? changed : rows;
    const ordered = [...primary, ...following];
    const [{ key }] = primary;
    const names = unique(primary.map((h) => say.entry(h.key.slot, h.key.id)));
    const primaryConfigs = unique(primary.map((h) => h.key.target));
    const configs = unique(ordered.map((h) => h.key.target));
    const about = aboutOf(primary);
    const id = `${key.slot}:${key.id}`;
    const n = (used.get(id) ?? 0) + 1;
    used.set(id, n);
    const followIds = unique(following.map((h) => `${h.key.slot}:${h.key.id}`));
    const follow = followIds.length
      ? `另有 ${followIds.length} ${following.every((h) => h.key.slot === "mcp") ? "条连接" : "条"}也从库里取代码，会一起换`
      : undefined;
    return {
      id: n > 1 ? `change:${id}:${n}` : `change:${id}`,
      kind: "change",
      about,
      title: titleOf(
        about,
        names.length > 1 ? `${names[0]} 等 ${names.length} 条` : `${names[0]} `,
        primary.every((h) => h.base === null),
        primary.every((h) => isMove(h) && isSameText(h)),
      ),
      from: `影响 ${where(primaryConfigs)}`,
      ...(follow && { follow }),
      at: Math.min(...ordered.map((h) => h.since)),
      configs,
      rows: ordered,
      ...(change && { change }),
    };
  });
}

type About = Extract<Todo, { kind: "change" }>["about"];
function aboutOf(rows: Held[]): About {
  if (rows.every((h) => h.candidate === null)) return "remove";
  if (rows.some((h) => h.reasons.some((r) => r.reason === "own"))) return "own";
  const kinds = rows.flatMap((h) => h.effects.map((e) => e.kind));
  if (
    kinds.some((k) =>
      ["executable_content", "executable_bit", "dynamic_command"].includes(k),
    )
  )
    return "program";
  return rows.some((h) => h.key.slot === "mcp") ? "connection" : "other";
}
/** `name` 后面要不要空一格，已经写在它自己末尾。 */
function titleOf(
  about: About,
  name: string,
  fresh: boolean,
  moved: boolean,
): string {
  if (moved) return `${name}要换到新位置`;
  switch (about) {
    case "remove":
      return `要拿掉 ${name.trimEnd()}`;
    case "own":
      return `${name}那里已经有 agent 自己的一份`;
    case "program":
      return fresh ? `${name}带着会运行的东西` : `${name}里会运行的东西变了`;
    case "connection":
      return fresh ? `新连接 ${name}等你同意` : `${name}的连接方式变了`;
    default:
      return fresh ? `${name}等你同意再写进去` : `${name}的改动等你看一眼`;
  }
}

/** 从别处带着 `sync.held` 里的一项跳过来时，是哪一件。 */
export const findTodo = (todos: Todo[], id: string) =>
  todos.find((t) => t.id === id) ??
  todos.find((t) => t.kind === "change" && t.rows.some((r) => r.item === id));
