/**
 * 几页都要读的东西，只在这里读一遍：列表、配置、待处理、这台电脑的状态、电脑和密钥。
 * 页面不自己再读这几样；自己独有的（一条的正文、一次预览）还是自己读。
 *
 * 什么时候重读：库动了、`refresh()`、App 在后台同步完一次。重读期间旧的还在屏幕上。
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
  oneLine,
  patient,
  useAgents,
  useConnection,
  useNames,
  useShell,
  useTitle,
  type Loaded,
} from "../common";
import { useKept } from "../library/reading";
import type { Composition, Entry, Kind, Listing, Row } from "../library/types";
import { isEntry } from "../library/words";
import { stoppedWrite } from "../machine/states";
import type { MachineStatus } from "../machine/types";
import type { DeviceList, HeldList, SecretList } from "../sync/model";
import { configsOf, type Written } from "./configs";
import { todosOf, type Todo } from "./todo";
import { gridOf, type Config, type Grid } from "./who";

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
  written: Written[];
  machine: Loaded<MachineStatus>;
  held: Loaded<HeldList>;
  devices: Loaded<DeviceList>;
  secrets: Loaded<SecretList>;
  composition: Loaded<Composition>;
  /** 有页面要看每份配置读到什么时才读。 */
  compose: () => void;
  /** 读过的正文，按 `kind/id@version` 记着。 */
  texts: Map<string, string | null>;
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
  const texts = useRef(new Map<string, string | null>()).current;
  const id = layout?.id ?? null;

  const plan = useKept(id, when, () =>
    call<Entry>("library.read", { kind: "layout", id }),
  );
  const status = useKept(
    can("local.status") === "ready" ? id : null,
    when,
    () => call<MachineStatus>("local.status"),
  );
  const held = useKept(can("sync.held") === "ready" ? "held" : null, when, () =>
    call<HeldList>("sync.held"),
  );
  const devices = useKept(
    can("device.list") === "ready" ? "devices" : null,
    when,
    () => call<DeviceList>("device.list"),
  );
  const secrets = useKept("secrets", when, () =>
    call<SecretList>("secret.list"),
  );
  const composition = useKept(composing ? id : null, when, () =>
    call<Composition>("compose.preview"),
  );
  // 有写入没收好时，本机服务不说各份配置怎么样，只说停在哪里。
  const machine = useMemo(
    () => ({ ...status, data: status.data ?? stoppedWrite(status.error) }),
    [status],
  );
  const targets = plan.data?.fields?.targets;
  const written = useMemo(
    () => (Array.isArray(targets) ? (targets as Written[]) : []),
    [targets],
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
    composition,
    compose,
    texts,
  };
  return <DataContext.Provider value={data}>{children}</DataContext.Provider>;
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

/**
 * 这台电脑上的每一份配置，和「给谁用」要的格子。`layout` 没有：这台电脑还没选用哪一套，
 * 那时改动只存进库里，不写给 agent。
 */
export function useConfigs() {
  const { written } = useData();
  const { layout, personas } = useAgents();
  const { sets } = useLibrary();
  const titleOf = useCallback(
    (set: string) => oneLine(sets.find((s) => s.id === set)?.title ?? set),
    [sets],
  );
  const common = sets.find((s) => s.common)?.id;
  return useMemo(() => {
    const configs = configsOf(
      layout?.targets ?? [],
      personas,
      written,
      titleOf,
      agentName,
    );
    const grid: Grid | null =
      common && configs.some((c) => !c.off)
        ? gridOf(configs, common, titleOf)
        : null;
    return { configs, grid, titleOf };
  }, [layout, personas, written, titleOf, common]);
}
/** 一份配置叫什么：「Claude Code · 工作」。不在这一套里的用本机服务给的名字。 */
export function useConfigName() {
  const { configs } = useConfigs();
  const title = useTitle();
  return (target: string) =>
    configs.find((c) => c.id === target)?.name ?? title(target);
}

/** `local.status`：每份配置写成什么样了。上次没写完时只有 `interrupted`。 */
export const useMachine = () => useData().machine;
/** `sync.held`：等决定的、自动写过的记录、两边都改了的。 */
export const useHeld = () => useData().held;
export const useDevices = () => useData().devices;
export const useSecrets = () => useData().secrets;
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
  const { layout, loading } = useAgents();
  const { can } = useConnection();
  const entry = useNames();
  const config = useConfigName();
  const { held, machine, devices, secrets } = data;
  const parts = { held, machine, devices, secrets };
  const items = todosOf(
    {
      sync,
      held: held.data,
      machine: machine.data,
      devices: devices.data,
      secrets: secrets.data,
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
    const { data, error } = parts[name];
    if (data !== undefined) return [];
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

/** 一条的全部内容。按版本记着：没变的再打开不用再读。 */
export function useEntry(kind: string, id: string | null) {
  const { when } = useData();
  return useKept(id && `${kind}/${id}`, when, () =>
    call<Entry>("library.read", { kind, id }),
  );
}

/**
 * 正文里有没有某个词。只在真的要搜时逐条读，读过的按版本记着；加密的读不了，当没有。
 * `ready` 以前别说「没找到」。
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
    patient(() => call<Entry>("library.read", { kind: next.kind, id: next.id }))
      .then(
        ({ content }) => content,
        () => null,
      )
      .then((text) => {
        texts.set(key, text);
        if (!gone) paint((n) => n + 1);
      });
    return () => {
      gone = true;
    };
  }, [key, texts]);
  return {
    ready: !missing.length,
    textOf: (row: Item) => texts.get(keyOf(row)) ?? "",
  };
}

/** App 在后台同步完一次就跑一遍。网页里没有后台同步。 */
export function useAfterSync(then: () => void) {
  useEffect(() => onChecked(then), [then]);
}
