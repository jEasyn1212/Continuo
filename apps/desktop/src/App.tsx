import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { call, connect, onChecked, ServiceError } from "./api";
import { AgentRegistry, useAgents } from "./common/agents";
import { LocalConfirmation } from "./common/confirm";
import { ConnectionProvider, useConnection } from "./common/connection";
import { DraftGuard, useLeave } from "./common/drafts";
import { ErrorNotice } from "./common/errors";
import { useLoad } from "./common/requests";
import type { SyncStatus } from "./common/saveStates";
import {
  ShellContext,
  type EntryId,
  type PageId,
  type Part,
  type Shell,
} from "./common/shell";
import { Icon, useTheme } from "./common/ui";
import { LibraryPage } from "./library";
import { MachinePage } from "./machine";
import { Navigation, PAGES } from "./Navigation";
import { Onboarding, unfinishedEntry } from "./onboarding";
import { SyncPage } from "./sync";

const CONTENT: Record<PageId, () => ReactNode> = {
  library: LibraryPage,
  machine: MachinePage,
  sync: SyncPage,
};

export function App() {
  const connection = useLoad("connection", connect);
  const theme = useTheme();
  if (!connection.data)
    return (
      <Frame theme={theme}>
        {connection.error ? (
          <ErrorNotice error={connection.error} retry={connection.reload} />
        ) : (
          <p role="status">正在连接本机服务…</p>
        )}
      </Frame>
    );
  return (
    <ConnectionProvider connection={connection.data}>
      <DraftGuard>
        <LocalConfirmation>
          <Workspace theme={theme} />
        </LocalConfirmation>
      </DraftGuard>
    </ConnectionProvider>
  );
}

type Theme = ReturnType<typeof useTheme>;

/** Reads whether a library exists, then shows the two entries or the three pages. */
function Workspace({ theme }: { theme: Theme }) {
  const status = useLoad("sync", () => call<SyncStatus>("sync.status"));
  const { reload } = status;
  useEffect(() => onChecked(reload), [reload]);
  // Only this answer means there is no library; any other failure is shown by the pages.
  const missing =
    status.error instanceof ServiceError && status.error.code === "not_found";
  if (!status.data && !status.error)
    return (
      <Frame theme={theme}>
        <p role="status">正在读取知识库…</p>
      </Frame>
    );
  return (
    <AgentRegistry library={!missing}>
      <Pages theme={theme} status={status} missing={missing} />
    </AgentRegistry>
  );
}

function Pages({
  theme,
  status,
  missing,
}: {
  theme: Theme;
  status: ReturnType<typeof useLoad<SyncStatus>>;
  missing: boolean;
}) {
  const leave = useLeave();
  const agents = useAgents();
  const [page, setPage] = useState<PageId>("library");
  const [part, setPart] = useState<Part>();
  const [entry, setEntry] = useState<EntryId | null>(() =>
    unfinishedEntry(status.data ?? null),
  );
  const main = useRef<HTMLElement>(null);
  const { data, error, loading, reload } = status;
  const { reload: reloadAgents } = agents;

  const shell = useMemo<Shell>(
    () => ({
      sync: data ?? null,
      syncError: error,
      refreshing: loading,
      refresh() {
        reload();
        reloadAgents();
      },
      part,
      openPage: (next, part) =>
        void leave().then((go) => {
          if (!go) return;
          setEntry(null);
          setPage(next);
          setPart(part);
        }),
      openEntry: (next) => void leave().then((go) => go && setEntry(next)),
    }),
    [data, error, loading, reload, reloadAgents, leave, part],
  );

  // An entry stays open while it creates the library halfway; it says itself when it is done.
  const onboarding = missing || entry !== null;
  const place = onboarding ? `entry:${entry}` : page;
  const first = useRef(place);
  useEffect(() => {
    document.title = `${onboarding ? "开始使用" : PAGES.find((p) => p.id === page)!.title} · Continuo`;
    if (first.current === place) return;
    first.current = place;
    main.current?.scrollTo?.(0, 0);
    main.current?.querySelector<HTMLElement>("h1")?.focus();
  }, [place, onboarding, page]);

  const Content = CONTENT[page];
  return (
    <ShellContext.Provider value={shell}>
      {onboarding ? (
        <Frame theme={theme} mainRef={main}>
          <Onboarding
            entry={entry}
            onEntry={(next) => void leave().then((go) => go && setEntry(next))}
            onDone={() => {
              setEntry(null);
              setPage("library");
              shell.refresh();
            }}
          />
        </Frame>
      ) : (
        <Frame
          theme={theme}
          mainRef={main}
          nav={
            <Navigation
              page={page}
              onPage={(next) => next !== page && shell.openPage(next)}
            />
          }
        >
          <Content />
        </Frame>
      )}
    </ShellContext.Provider>
  );
}

function Frame({
  theme,
  nav,
  mainRef,
  children,
}: {
  theme: Theme;
  nav?: ReactNode;
  mainRef?: React.Ref<HTMLElement>;
  children: ReactNode;
}) {
  return (
    <div className={nav ? "shell" : "shell shell-plain"}>
      <header className="sidebar">
        <span className="brand">
          <Icon name="library" size={20} />
          Continuo
        </span>
        {nav}
        <div className="sidebar-foot">
          {nav && <EntryPoint />}
          <button
            type="button"
            className="icon-button"
            onClick={theme.toggleTheme}
            aria-label={theme.theme === "dark" ? "换成浅色" : "换成深色"}
            title={theme.theme === "dark" ? "换成浅色" : "换成深色"}
          >
            <Icon name={theme.theme === "dark" ? "sun" : "moon"} size={16} />
          </button>
        </div>
      </header>
      <main ref={mainRef}>{children}</main>
    </div>
  );
}

function EntryPoint() {
  const { connection } = useConnection();
  const { write, network, admin } = connection.permissions;
  const off = [
    !write && "保存",
    !network && "联网",
    !admin && "本机配置",
  ].filter(Boolean);
  return (
    <small className="entry-point">
      {connection.mode === "app" ? "App" : "网页"} {connection.version}
      {off.length > 0 && <span>未开启：{off.join("、")}</span>}
    </small>
  );
}
