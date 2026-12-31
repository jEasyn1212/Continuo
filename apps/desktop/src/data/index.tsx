/**
 * 几页都要读的东西，只在这里读一遍：列表、配置、待处理、这台电脑的状态、电脑和密钥。
 * 页面不自己再读这几样；自己独有的（一条的正文、一次预览）还是自己读。
 *
 * 什么时候重读：库动了、`refresh()`、App 在后台同步完一次。重读期间旧的还在屏幕上。
 * 先读列表和打开的那一条，慢的排在后面（order.ts），后到的后补。
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  agentName,
  call,
  onChecked,
  patient,
  useAgents,
  useConnection,
  useNames,
  useShell,
  ConfigNames,
  purposeName,
  useTitle,
  type Loaded,
} from "../common";
import { useKept } from "../common/entry/reading";
import type {
  Composition,
  Entry,
  Kind,
  Listing,
  Row,
} from "../common/entry/types";
import { isEntry } from "../common/entry/words";
import { stoppedWrite } from "../common/machine/states";
import type { MachineStatus } from "../common/machine/types";
import type { DeviceList, HeldList, SecretList } from "../common/sync/model";
import { configsOf, type Written } from "./configs";
import { readFirst, readLater } from "./order";
import { allowedIn, pairOf, todosOf, type Todo } from "./todo";
import { gridOf, sketchOf, type Grid, type Seen } from "./who";

export * from "./configs";
export * from "./todo";
export * from "./who";

export type Item = Row & { kind: Kind };
interface Data {
  /** 变了就该重读。交给 `useKept`、`useImpact` 的 `when`。 */
  when: string;
  refresh: () => void;
  refreshing: boolean;
  list: Loaded<Listing>;
  /** 布局里写的那几行；`null`：还没读到。 */
  written: Written[] | null;
  machine: Loaded<MachineStatus>;
  held: Loaded<HeldList>;
  devices: Loaded<DeviceList>;
  secrets: Loaded<SecretList>;
  /** 哪几份配置的哪几条连接，上次说得准时已经允许用密钥。 */
  allowed: string[];
  composition: Loaded<Composition>;
  /** 有页面要看每份配置读到什么时才读。 */
  compose: () => void;
  /** 读过的条目，按 `kind/id@version` 记着；`null`：没读到。 */
  texts: Map<string, Entry | null>;
}
const DataContext = createContext<Data | null>(null);
function useData(): Data {
  const data = useContext(DataContext);
  if (!data) throw new Error("DataProvider is missing");
  return data;
}

/** 列表由外壳先读好（agent 的名字也要用它），其余的在这里读。 */
export function DataProvider({
  list,
  round,
  children,
}: {
  list: Loaded<Listing>;
  /** 每问到一次库的状态加一：手动刷新、改完东西、后台同步完，都会问。 */
  round: number;
  children: ReactNode;
}) {
  const { sync, refresh, refreshing } = useShell();
  const { layout, loading } = useAgents();
  const { can } = useConnection();
  const when = `${sync?.head ?? ""}#${round}`;
  const [composing, setComposing] = useState(false);
  const texts = useRef(new Map<string, Entry | null>()).current;
  const id = layout?.id ?? null;

  const plan = useKept(id, when, () =>
    readFirst(() => call<Entry>("library.read", { kind: "layout", id })),
  );
  const status = useKept(
    can("local.status") === "ready" ? id : null,
    when,
    () => readLater(() => call<MachineStatus>("local.status")),
  );
  const held = useKept(can("sync.held") === "ready" ? "held" : null, when, () =>
    readLater(() => call<HeldList>("sync.held")),
  );
  const devices = useKept(
    can("device.list") === "ready" ? "devices" : null,
    when,
    () => readLater(() => call<DeviceList>("device.list")),
  );
  const secrets = useKept("secrets", when, () =>
    readLater(() => call<SecretList>("secret.list")),
  );
  const allowed = useKeptAllowed(secrets.data);
  const composition = useKept(composing ? id : null, when, () =>
    readLater(() => call<Composition>("compose.preview")),
  );
  // 有写入没收好时，本机服务不说各份配置怎么样，只说停在哪里。
  const machine = useMemo(
    () => ({ ...status, data: status.data ?? stoppedWrite(status.error) }),
    [status],
  );
  const targets = plan.data?.fields?.targets;
  const written = useMemo(
    () =>
      Array.isArray(targets)
        ? (targets as Written[])
        : plan.data || plan.error
          ? []
          : null,
    [targets, plan.data, plan.error],
  );
  const compose = useCallback(() => setComposing(true), []);
  const busy =
    refreshing ||
    loading ||
    [list, status, held, devices, secrets].some((one) => one.loading);
  const data: Data = {
    when,
    refresh,
    refreshing: busy,
    list,
    written,
    machine,
    held,
    devices,
    secrets,
    allowed,
    composition,
    compose,
    texts,
  };
  return (
    <DataContext.Provider value={data}>
      <KeepSeen />
      <Named>{children}</Named>
    </DataContext.Provider>
  );
}

/** `when` 变了就重读；`refresh()` 把这里的都重读一遍，`busy` 时正在读。 */
export function useRefresh() {
  const { when, refresh, refreshing } = useData();
  return { when, refresh, busy: refreshing };
}

/** 库里的条目，按类型分好。没读到以前 `ready` 是假的，别把它当成空的。 */
export function useLibrary() {
  const { list } = useData();
  const { data, error, loading, reload } = list;
  const sorted = useMemo(() => {
    const rows = data?.entries ?? [];
    const of = (kind: Kind) =>
      rows.filter((r): r is Item => isEntry(r) && r.kind === kind);
    return {
      entries: rows.filter(isEntry) as Item[],
      notes: of("note"),
      skills: of("skill"),
      connections: of("mcp"),
      sets: rows.filter((r) => r.kind === "set"),
    };
  }, [data]);
  return { ...sorted, ready: data !== undefined, error, loading, reload };
}

function kept<T>(key: string): T[] {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(list) ? (list as T[]) : [];
  } catch {
    return [];
  }
}
/** 改了东西还没同步时，服务说不准哪些连接已经允许过：用上次说得准的。只记配置和连接的名字。 */
const ALLOWED = "continuo.allowed";
function useKeptAllowed(secrets: SecretList | undefined) {
  const last = useRef<string[] | undefined>(undefined);
  last.current ??= kept<string>(ALLOWED);
  const now = secrets && allowedIn(secrets);
  if (now) last.current = now;
  const text = now && JSON.stringify(now);
  useEffect(() => {
    try {
      if (text) localStorage.setItem(ALLOWED, text);
    } catch {
      /* 记不住就算了，最多说一句「还说不准」。 */
    }
  }, [text]);
  return last.current;
}

const SEEN = "continuo.seen";
/** 记住有哪几格，下次打开时列表先照它画，配置读到以后组和列都不动。 */
function KeepSeen() {
  const { grid } = useConfigs();
  const seen =
    grid &&
    JSON.stringify(
      grid.cells.map(({ agent, set }) => ({ agent, set })) satisfies Seen,
    );
  useEffect(() => {
    try {
      if (seen) localStorage.setItem(SEEN, seen);
    } catch {
      /* 记不住就算了，下次先画灰条。 */
    }
  }, [seen]);
  return null;
}

/**
 * 这台电脑上的每一份配置，和「给谁用」要的格子。`known` 以前还没读到，别当成没有；`known` 以后
 * `grid` 还是 `null`：这台电脑没选用哪一套，改动只存进库里，不写给 agent。
 * `outline` 给列表分组用：`known` 以前先照列表自己说的分，读到了多半一样，行不会跳；`undefined`：
 * 还不知道怎么排，列表先画灰条。
 */
export function useConfigs() {
  const { written } = useData();
  const { layout, layouts, layoutsError, loading, personas } = useAgents();
  const { sets } = useLibrary();
  const titleOf = useCallback(
    (set: string) => purposeName(set, sets.find((s) => s.id === set)?.title),
    [sets],
  );
  const common = sets.find((s) => s.common)?.id;
  return useMemo(() => {
    const configs = configsOf(
      layout?.targets ?? [],
      personas,
      written ?? [],
      titleOf,
      agentName,
    );
    const grid: Grid | null =
      common && configs.some((c) => !c.off)
        ? gridOf(configs, common, titleOf)
        : null;
    const known = layout
      ? written !== null || personas.size > 0
      : layouts.length > 0 || !!layoutsError || !loading;
    return known
      ? { configs, grid, titleOf, known, outline: grid }
      : {
          ...{ configs: [], grid: null, titleOf, known },
          outline: sketchOf(sets, titleOf, kept<Seen[number]>(SEEN)),
        };
  }, [
    ...[layout, layouts, layoutsError, loading, personas],
    ...[written, titleOf, common, sets],
  ]);
}
/** 公用组件里也照这里的叫法称呼每份配置，不会一处「工作」一处「work」。 */
function Named({ children }: { children: ReactNode }) {
  const { configs } = useConfigs();
  const names = useMemo(
    () => new Map(configs.map((c) => [c.id, c.name])),
    [configs],
  );
  return <ConfigNames.Provider value={names}>{children}</ConfigNames.Provider>;
}
/** 一份配置叫什么：「Claude Code · 工作」。不在这一套里的用本机服务给的名字。 */
export const useConfigName = useTitle;

/** `local.status`：每份配置写成什么样了。上次没写完时只有 `interrupted`。 */
export const useMachine = () => useData().machine;
/** `sync.held`：等决定的、自动写过的记录、两边都改了的。 */
export const useHeld = () => useData().held;
export const useDevices = () => useData().devices;
export const useSecrets = () => useData().secrets;
/** 这份配置的这条连接允许过用密钥没有。刚改了东西还没同步、服务说不准时，照上次说得准的答。 */
export function useAllowed() {
  const { allowed } = useData();
  return (target: string, entry: string) =>
    allowed.includes(pairOf(target, entry));
}
/** `compose.preview`：每份配置读到哪些。用到的页面才会去读。 */
export function useComposition() {
  const { composition, compose } = useData();
  useEffect(compose, [compose]);
  return composition;
}

export interface Todos {
  items: Todo[];
  /** 还没读全时是 `null`：先不写数字，免得刚写上又变。 */
  count: number | null;
  /** 有几样没读到，数字可能少了。一样说一句。 */
  unread: { what: string; error?: unknown }[];
}
const PARTS = [
  ["held", "等你决定的改动"],
  ["machine", "这台电脑上被改过的文件"],
  ["devices", "新电脑"],
  ["secrets", "要用密钥的连接"],
] as const;
export function useTodos(): Todos {
  const data = useData();
  const { sync } = useShell();
  const { layout, layoutsError, loading } = useAgents();
  const { can } = useConnection();
  const entry = useNames();
  const config = useConfigName();
  const { held, machine, devices, secrets, allowed } = data;
  const parts = { held, machine, devices, secrets };
  const items = todosOf(
    {
      sync,
      held: held.data,
      machine: machine.data,
      devices: devices.data,
      secrets: secrets.data,
      allowed,
    },
    { entry, config },
  );
  // 不知道用的是哪一套，就还不知道有没有别的要读。
  const waiting =
    (loading && !layout) ||
    PARTS.some(([name]) => {
      const { data, error, loading } = parts[name];
      return loading && !data && !error;
    });
  const unread = PARTS.flatMap(([name, what]) => {
    const { data } = parts[name];
    if (data !== undefined) return [];
    // 读不出用的是哪一套，本机状态就没去读：那不是没有事。
    const error =
      parts[name].error ?? (name === "machine" ? layoutsError : null);
    // 还没选用哪一套时，本来就没有写给 agent 的东西。
    const off =
      name === "held"
        ? can("sync.held") === "off"
        : name === "machine"
          ? !!layout && can("local.status") === "off"
          : name === "devices" && can("device.list") === "off";
    return off || error ? [{ what, error }] : [];
  });
  return { items, count: waiting ? null : items.length, unread };
}

/** 一条的全部内容。`path`：技能里的一个文件，不写就是 `SKILL.md`。 */
export function useEntry(kind: string, id: string | null, path?: string) {
  const { when } = useData();
  return useKept(id && [kind, id, path].join("/"), when, () =>
    readFirst(() =>
      call<Entry>("library.read", { kind, id, ...(path && { path }) }),
    ),
  );
}

/**
 * 列表里没有、要逐条读才知道的：正文、别人写的技能来自哪里。`wanted` 时才读，读过的按版本记着；
 * 加密的读不了，当没有。`ready` 以前别说「没找到」。
 */
export function useTexts(rows: Item[], wanted: boolean) {
  const { texts } = useData();
  const [, paint] = useState(0);
  const keyOf = ({ kind, id, version }: Item) => `${kind}/${id}@${version}`;
  const missing = rows.filter((r) => !r.encrypted && !texts.has(keyOf(r)));
  const next = wanted ? missing[0] : undefined;
  const key = next && keyOf(next);
  useEffect(() => {
    if (!next || !key) return;
    let gone = false;
    readLater(() =>
      patient(() =>
        call<Entry>("library.read", { kind: next.kind, id: next.id }),
      ),
    )
      .catch(() => null)
      .then((entry) => {
        texts.set(key, entry);
        if (!gone) paint((n) => n + 1);
      });
    return () => {
      gone = true;
    };
  }, [key, texts]);
  return {
    ready: !missing.length,
    textOf: (row: Item) => texts.get(keyOf(row))?.content ?? "",
    pinsOf: (row: Item) => texts.get(keyOf(row))?.pins ?? [],
  };
}

/** App 在后台同步完一次就跑一遍。网页里没有后台同步。 */
export function useAfterSync(then: () => void) {
  useEffect(() => onChecked(then), [then]);
}
