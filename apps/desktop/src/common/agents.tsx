import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  type ReactNode,
} from "react";
import { call } from "../api";
import { useLoad, type Loaded } from "./requests";
import { useConnection } from "./connection";
import { patient } from "./patient";
import { oneLine } from "./visible";
import { Icon } from "./ui";
import claude from "../assets/agent-logos/claude-code.svg?url";
import codex from "../assets/agent-logos/codex.svg?url";
import hermes from "../assets/agent-logos/hermes.png?url";

/** One agent configuration found on this machine (`local.scan`). */
export interface Instance {
  agent: string;
  home: string;
  native_profile?: string;
  version?: string;
  /** Unknown or unsupported version: Continuo reads it but does not write to it. */
  read_only: boolean;
  /** The agent did not say its version this time. Looking again is all it takes. */
  no_answer?: boolean;
  /** Its version is still being asked for; the next reading may have it. */
  asking?: boolean;
  /** Why it may not be one in use, told by names alone: a copy (`backup`, `dated`), the folder of
   * another program, or nothing in it that says the agent ran with it. Not ticked by itself. */
  aside?: "backup" | "dated" | "other_tool" | "unclear";
  /** The configuration its skills directory belongs to, when it only has a link to it. */
  skills_home?: string;
  /** Other configurations of the agent that read the same skills directory. */
  skills_with?: string[];
  /** It cannot be imported, and why; the others can. */
  refused?: { path: string; reason: string };
}
/** A place where nobody could look for agents this time. */
export interface Unseen {
  agent?: string;
  path: string;
  reason: string;
}
/** One landing (落点) of a layout, as `layout.list` describes it. */
export interface Landing {
  id: string;
  agent: string;
  role:
    | { kind: "whole" | "profile_root" }
    | { kind: "profile_increment"; profile: string; root: string };
  status:
    | { state: "ready" | "disabled" }
    | { state: "pending"; missing: string[] }
    | { state: "blocked"; reason: string };
}
export interface Layout {
  id: string;
  title: string | null;
  description: string | null;
  selected: boolean;
  targets: Landing[];
  needs: string[];
  problem: string | null;
}

export interface Registry {
  /** Every agent the service knows here, in the service's order. Never a fixed list. */
  agents: string[];
  instances: Instance[];
  /** Not looked at; the agents elsewhere are all listed. */
  unseen: Unseen[];
  layouts: Layout[];
  /** The layout this machine follows. */
  layout: Layout | undefined;
  /** What the service calls each landing of it, by ID; empty where it may not be asked. */
  titles: ReadonlyMap<string, string>;
  /** Which set each landing reads besides the shared one, as the service resolves it here; `null`:
   * none. Only landings that are ready are in it. */
  personas: ReadonlyMap<string, string | null>;
  /** What the library calls its entries, sets and layouts, by `kind/id`. */
  names: ReadonlyMap<string, string>;
  loading: boolean;
  /** Why the layouts, or the search on this machine, could not be read. */
  layoutsError: unknown;
  scanError: unknown;
  reload: () => void;
}
const RegistryContext = createContext<Registry | null>(null);
interface Bound {
  id: string;
  title: string;
  persona?: string | null;
  status?: Landing["status"];
}
interface Named {
  entries: { kind: string; id: string; title: string }[];
}

/**
 * What the service has registered: agents found on this machine and the landings of every
 * layout. Loaded once by the shell; `reload()` after a change that moves it. `library` is false
 * before a library exists, when only the machine can be searched. `listing`: `library.list`,
 * where the shell reads it anyway.
 */
export function AgentRegistry({
  library,
  listing,
  later = (load) => load(),
  children,
}: {
  library: boolean;
  listing?: Pick<Loaded<Named>, "data" | "reload">;
  /** Holds back the slow questions, to agents, until what is on screen has been read. */
  later?: <T>(load: () => Promise<T>) => Promise<T>;
  children: ReactNode;
}) {
  const { can } = useConnection();
  const scan = useLoad(can("local.scan") === "ready" ? "scan" : null, () =>
    later(() =>
      call<{ instances: Instance[]; unreachable?: Unseen[] }>("local.scan"),
    ),
  );
  const list = useLoad(library ? "layouts" : null, () =>
    call<{ layouts: Layout[] }>("layout.list"),
  );
  const names = useLoad(
    library && can("adapter.list") === "ready" ? "titles" : null,
    () =>
      later(() =>
        patient(() =>
          call<{ adapters: { landings: Bound[] }[] }>("adapter.list"),
        ),
      ),
  );
  const own = useLoad(library && !listing ? "entries" : null, () =>
    patient(() => call<Named>("library.list")),
  );
  const entries = listing ?? own;
  const { data: named, reload: nameAgain } = names;
  const { data: kept, reload: listEntries } = entries;
  const { data: found, error: scanError, reload: scanAgain } = scan;
  const { data: listed, error: layoutsError, reload: listAgain } = list;
  const loading = scan.loading || list.loading;
  const reload = useCallback(() => {
    scanAgain();
    listAgain();
    nameAgain();
    listEntries();
  }, [scanAgain, listAgain, nameAgain, listEntries]);
  const titles = useMemo(
    () =>
      new Map(
        named?.adapters.flatMap((a) =>
          a.landings.map((l) => [l.id, l.title] as const),
        ),
      ),
    [named],
  );
  const personas = useMemo(
    () =>
      new Map(
        named?.adapters.flatMap((a) =>
          a.landings
            .filter((l) => l.status?.state === "ready")
            .map((l) => [l.id, l.persona ?? null] as const),
        ),
      ),
    [named],
  );
  const known = useMemo(() => namesOf(kept?.entries ?? []), [kept]);
  const value = useMemo<Registry>(() => {
    const instances = found?.instances ?? [];
    const layouts = listed?.layouts ?? [];
    return {
      agents: [
        ...new Set([
          ...instances.map((i) => i.agent),
          ...layouts.flatMap((l) => l.targets.map((t) => t.agent)),
        ]),
      ],
      instances,
      unseen: found?.unreachable ?? [],
      layouts,
      layout: layouts.find((l) => l.selected),
      titles,
      personas,
      names: known,
      loading,
      layoutsError,
      scanError,
      reload,
    };
  }, [
    found,
    listed,
    titles,
    personas,
    known,
    loading,
    layoutsError,
    scanError,
    reload,
  ]);
  return (
    <RegistryContext.Provider value={value}>
      {children}
    </RegistryContext.Provider>
  );
}
export function useAgents(): Registry {
  const registry = useContext(RegistryContext);
  if (!registry) throw new Error("AgentRegistry is missing");
  return registry;
}

/** What the pages call each landing, by ID: 「Claude Code · 工作」. They know which set it reads. */
export const ConfigNames = createContext<ReadonlyMap<string, string>>(
  new Map(),
);
const PURPOSES: Record<string, string> = {
  work: "工作",
  personal: "个人",
  default: "默认",
};
/** What a set is for. It has a title of its own only where somebody wrote one; an ID that is not
 * known stays as it is. */
export const purposeName = (set: string, title?: string) =>
  oneLine(title && title !== set ? title : (PURPOSES[set] ?? set));

/** The service only gives IDs, so the name is the ID spelled for people: `my-agent` → My Agent. */
export function agentName(id: string): string {
  return id.replace(
    /(^|-)([a-z])/g,
    (_, dash, letter) => `${dash && " "}${letter.toUpperCase()}`,
  );
}

// Looks only. An agent without a picture here gets the generic one and works the same.
const logos: Record<string, string> = { "claude-code": claude, codex, hermes };
export function AgentLogo({
  agent,
  size = 20,
}: {
  agent: string;
  size?: number;
}) {
  return logos[agent] ? (
    <img
      className={`agent-logo agent-logo-${agent}`}
      src={logos[agent]}
      width={size}
      height={size}
      alt=""
    />
  ) : (
    <Icon name="agents" size={size} />
  );
}

/** Logo and name of one agent. */
export function AgentLabel({ agent }: { agent: string }) {
  return (
    <span className="agent-label">
      <AgentLogo agent={agent} />
      <strong>{agentName(agent)}</strong>
    </span>
  );
}

/**
 * What people call a landing: the name the pages give it, the service's title, or its agent and
 * ID. The first two are only of this machine's layout.
 */
export function useTitle() {
  const { layout } = useContext(RegistryContext) ?? {};
  const title = useTitleIn();
  return (landing: string) => title(landing, layout);
}
/** The same for a landing of any layout. */
export function useTitleIn() {
  const registry = useContext(RegistryContext);
  const names = useContext(ConfigNames);
  return (landing: string, of: Layout | undefined) => {
    const find = (layout?: Layout) =>
      layout?.targets.find((t) => t.id === landing);
    // One that left the layout may still be in another.
    const found =
      find(of) ?? registry?.layouts.map(find).find((t) => t !== undefined);
    const title = names.get(landing) ?? registry?.titles.get(landing);
    if (title && (!found || find(registry?.layout)?.agent === found.agent))
      return oneLine(title);
    if (!found) return oneLine(landing);
    const agent = agentName(found.agent);
    return found.id === found.agent ? agent : `${agent}（${oneLine(landing)}）`;
  };
}
/** The agent of a landing, for what is the same in all of its landings, like its version. */
export function useAgentOf() {
  const { layout } = useContext(RegistryContext) ?? {};
  const title = useTitle();
  return (landing: string) => {
    const agent = layout?.targets.find((t) => t.id === landing)?.agent;
    return agent ? agentName(agent) : title(landing);
  };
}

/** What to do with a landing whose agent has not read the new content yet. Core names it with its
 * agent: `work（claude-code）`. */
export function useReopen() {
  const title = useTitle();
  return (who: string) => {
    const landing = /^(.+)（[^（）]+）$/.exec(who)?.[1] ?? who;
    return `重新打开 ${title(landing)}，让它读到新内容`;
  };
}
/** Entries of one kind may share a title; those keep the ID next to it. */
function namesOf(entries: { kind: string; id: string; title: string }[]) {
  const names = new Map<string, string>();
  for (const { kind, id, title } of entries) {
    if (kind === "set") {
      names.set(`set/${id}`, purposeName(id, title));
      continue;
    }
    const shared = entries.some(
      (e) => e.kind === kind && e.id !== id && e.title === title,
    );
    names.set(`${kind}/${id}`, shared ? `${title}（${id}）` : title);
  }
  return names;
}
/** Kinds as slots and as folders of the library name them. */
const KIND_OF: Record<string, string> = {
  always: "note",
  on_demand: "note",
  notes: "note",
  skills: "skill",
  "skills.d": "skill",
  vendor: "skill",
  sets: "set",
  layouts: "layout",
};
/**
 * What people call something in the library: its title, or its ID where it has none. Without a
 * kind only an ID that a single entry has is clear.
 */
export function useNames() {
  const names = useContext(RegistryContext)?.names;
  return (kind: string | null, id: string) => {
    const found = (kind ? [KIND_OF[kind] ?? kind] : ["note", "skill", "mcp"])
      .map((k) => names?.get(`${k}/${id}`))
      .filter((name) => name !== undefined);
    return oneLine(found.length === 1 ? found[0] : id);
  };
}
/** Logo and name of one landing. */
export function LandingLabel({
  agent,
  landing,
}: {
  agent: string;
  landing: string;
}) {
  const title = useTitle();
  return (
    <span className="agent-label">
      <AgentLogo agent={agent} />
      <strong>{title(landing)}</strong>
    </span>
  );
}
