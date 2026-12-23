import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  type ReactNode,
} from "react";
import { call } from "../api";
import { useLoad } from "./requests";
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
  /** Its folder is named like a copy put away (`backup`) or with a date (`dated`). */
  aside?: "backup" | "dated";
  /** The configuration its skills directory belongs to, when it only has a link to it. */
  skills_home?: string;
  /** Other configurations of the agent that read the same skills directory. */
  skills_with?: string[];
  /** It cannot be imported, and why; the others can. */
  refused?: { path: string; reason: string };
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
  layouts: Layout[];
  /** The layout this machine follows. */
  layout: Layout | undefined;
  /** What the service calls each landing of it, by ID; empty where it may not be asked. */
  titles: ReadonlyMap<string, string>;
  loading: boolean;
  /** Why the layouts, or the search on this machine, could not be read. */
  layoutsError: unknown;
  scanError: unknown;
  reload: () => void;
}
const RegistryContext = createContext<Registry | null>(null);

/**
 * What the service has registered: agents found on this machine and the landings of every
 * layout. Loaded once by the shell; `reload()` after a change that moves it. `library` is false
 * before a library exists, when only the machine can be searched.
 */
export function AgentRegistry({
  library,
  children,
}: {
  library: boolean;
  children: ReactNode;
}) {
  const { can } = useConnection();
  const scan = useLoad(can("local.scan") === "ready" ? "scan" : null, () =>
    call<{ instances: Instance[] }>("local.scan"),
  );
  const list = useLoad(library ? "layouts" : null, () =>
    call<{ layouts: Layout[] }>("layout.list"),
  );
  const names = useLoad(
    library && can("adapter.list") === "ready" ? "titles" : null,
    () =>
      patient(() =>
        call<{ adapters: { landings: { id: string; title: string }[] }[] }>(
          "adapter.list",
        ),
      ),
  );
  const { data: named, reload: nameAgain } = names;
  const { data: found, error: scanError, reload: scanAgain } = scan;
  const { data: listed, error: layoutsError, reload: listAgain } = list;
  const loading = scan.loading || list.loading;
  const reload = useCallback(() => {
    scanAgain();
    listAgain();
    nameAgain();
  }, [scanAgain, listAgain, nameAgain]);
  const titles = useMemo(
    () =>
      new Map(
        named?.adapters.flatMap((a) =>
          a.landings.map((l) => [l.id, l.title] as const),
        ),
      ),
    [named],
  );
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
      layouts,
      layout: layouts.find((l) => l.selected),
      titles,
      loading,
      layoutsError,
      scanError,
      reload,
    };
  }, [found, listed, titles, loading, layoutsError, scanError, reload]);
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

/** Logo and name of one agent, with the landing ID when several share it. */
export function AgentLabel({
  agent,
  landing,
}: {
  agent: string;
  landing?: string;
}) {
  return (
    <span className="agent-label">
      <AgentLogo agent={agent} />
      <span>
        <strong>{agentName(agent)}</strong>
        {landing && landing !== agent && <small>{landing}</small>}
      </span>
    </span>
  );
}

/** What people call a landing: the service's title, or its ID where that is not known. */
export function useTitle() {
  const { titles } = useAgents();
  return (landing: string) => oneLine(titles.get(landing) ?? landing);
}
/** Logo and name of one landing of this machine's layout. */
export function LandingLabel({
  agent,
  landing,
}: {
  agent: string;
  landing: string;
}) {
  const title = useAgents().titles.get(landing);
  return title ? (
    <span className="agent-label">
      <AgentLogo agent={agent} />
      <strong>{oneLine(title)}</strong>
    </span>
  ) : (
    <AgentLabel agent={agent} landing={landing} />
  );
}
