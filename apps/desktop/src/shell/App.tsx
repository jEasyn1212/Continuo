/*
 * 新的外壳：侧栏 7 个入口，右边一页。连接、确认、没保存就离开、读 agent 这几层照用旧的
 * （`src/common`），顺序也一样；这里只管换页和把读来的东西交下去。
 */
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { call, connect, ServiceError } from "../api";
import { Frame } from "../App";
import { desktopAvailable } from "../api";
import { AgentRegistry, useAgents } from "../common/agents";
import { LocalConfirmation } from "../common/confirm";
import { ConnectionProvider, useConnection } from "../common/connection";
import { DraftGuard } from "../common/drafts";
import { ErrorNotice } from "../common/errors";
import { useLoad, type Loaded } from "../common/requests";
import type { SyncStatus } from "../common/saveStates";
import { ShellContext, useShell, type EntryId } from "../common/shell";
import { useTheme } from "../common/ui";
import { DataProvider, useAfterSync } from "../data";
import { readFirst, readLater } from "../data/order";
import { Logo, Reused, ToastPlace, Toasts } from "../design";
import { useKept } from "../common/entry/reading";
import type { Listing } from "../common/entry/types";
import { Onboarding, unfinishedEntry } from "../onboarding";
import { OldPages, useOldPart } from "./Old";
import { Palette } from "./Palette";
import { addressOf, MAIN, Start, startReady, type MainPage } from "./pages";
import { canGoBack, Router, to, useGo, useRoute } from "./route";
import { Side } from "./Side";
import { ThemeContext, type Theme } from "./theme";

export function App() {
  const connection = useLoad("connection", connect);
  const theme = useTheme();
  if (!connection.data)
    return (
      <Alone>
        {connection.error ? (
          <Reused>
            <ErrorNotice error={connection.error} retry={connection.reload} />
          </Reused>
        ) : (
          <p role="status">正在连接本机服务…</p>
        )}
      </Alone>
    );
  return (
    <ThemeContext.Provider value={theme}>
      <ConnectionProvider connection={connection.data}>
        <DraftGuard>
          <LocalConfirmation>
            <Toasts>
              <Router>
                <Workspace theme={theme} />
              </Router>
            </Toasts>
          </LocalConfirmation>
        </DraftGuard>
      </ConnectionProvider>
    </ThemeContext.Provider>
  );
}

/** 还没有侧栏可放的时候：正在连接、连不上。 */
const Alone = ({ children }: { children: ReactNode }) => (
  <div className="ui">
    <div className="start">
      <header className="start-top">
        <span className="brand">
          <Logo />
          Continuo
        </span>
      </header>
      <div className="mid-col">{children}</div>
    </div>
  </div>
);

/** 先问有没有库：没有就只有「开始」，有才读列表和 agent。 */
function Workspace({ theme }: { theme: Theme }) {
  const status = useLoad("sync", () => call<SyncStatus>("sync.status"));
  const known = !!status.data || !!status.error;
  // 只有这个回答才是「没有库」；别的错由页面写出来。
  const missing =
    status.error instanceof ServiceError && status.error.code === "not_found";
  const round = useAnswers(status);
  const list = useKept(
    known && !missing ? "list" : null,
    `${status.data?.head ?? ""}#${round}`,
    () => readFirst(() => call<Listing>("library.list")),
  );
  const listing = useMemo(
    () => ({ data: list.data, reload: () => {} }),
    [list.data],
  );
  if (!known)
    return (
      <Alone>
        <p role="status">正在读取…</p>
      </Alone>
    );
  return (
    <AgentRegistry library={!missing} listing={listing} later={readLater}>
      <Pages
        theme={theme}
        status={status}
        round={round}
        list={list}
        missing={missing}
      />
    </AgentRegistry>
  );
}

/**
 * 「库现在怎样」答过几次。重读就是先问它，答了再读别的：库动没动都只读一遍，不会先读一遍旧的、
 * 等知道库动了又读一遍。
 */
function useAnswers({ data, error, loading }: Loaded<unknown>): number {
  const seen = useRef({ data, error, count: 0 });
  const { current } = seen;
  if (!loading && (current.data !== data || current.error !== error))
    seen.current = { data, error, count: current.count + 1 };
  return seen.current.count;
}

const ENTRIES: readonly string[] = [
  "import",
  "import_more",
  "restore",
] satisfies EntryId[];

function Pages({
  theme,
  status,
  round,
  list,
  missing,
}: {
  theme: Theme;
  status: Loaded<SyncStatus>;
  round: number;
  list: Loaded<Listing>;
  missing: boolean;
}) {
  const place = useRoute();
  const go = useGo();
  const { reload: reloadAgents } = useAgents();
  const { data, error, loading, reload: refresh } = status;
  const read = useRef(round);
  useEffect(() => {
    if (read.current === round) return;
    read.current = round;
    reloadAgents();
  }, [round, reloadAgents]);
  useAfterSync(refresh);

  const old = place.page === "old";
  const part = useOldPart(place);
  const shell = useMemo(
    () => ({
      sync: data ?? null,
      syncError: error,
      refresh,
      refreshing: loading,
      part,
      // 在旧界面里点的还留在旧界面；新页面里点的，去已经做好的新页面。
      openPage: (...where: Parameters<typeof addressOf>) => {
        const [page, part, item] = where;
        const stay = to(
          "old",
          ...[page, part, item].filter((x) => x !== undefined),
        );
        void go(old ? stay : addressOf(...where));
      },
      openEntry: (entry: EntryId) => void go(to("start", entry)),
    }),
    [data, error, refresh, loading, part, go, old],
  );

  // 引导做到一半关掉的，下次打开接着做。
  const [unfinished] = useState(() => unfinishedEntry(data ?? null));
  useEffect(() => {
    if (unfinished)
      void go(to("start", unfinished), { replace: true, asked: true });
  }, [unfinished, go]);

  const starting = missing || place.page === "start";
  const entry =
    place.page === "start" && ENTRIES.includes(place.path[0])
      ? (place.path[0] as EntryId)
      : null;
  const done = () => {
    refresh();
    void go(to("prompts"), { replace: true, asked: true });
  };
  return (
    <ShellContext.Provider value={shell}>
      {!starting ? (
        <DataProvider list={list} round={round}>
          <Main />
        </DataProvider>
      ) : startReady ? (
        <div className="ui">
          <Start entry={entry} onDone={done} />
          <ToastPlace />
        </div>
      ) : (
        <OldStart theme={theme} entry={entry} onDone={done} />
      )}
    </ShellContext.Provider>
  );
}

function OldStart({
  theme,
  entry,
  onDone,
}: {
  theme: Theme;
  entry: EntryId | null;
  onDone: () => void;
}) {
  const go = useGo();
  const main = useRef<HTMLElement>(null);
  useEffect(() => {
    document.title = "开始使用 · Continuo";
    main.current?.scrollTo?.(0, 0);
    main.current?.querySelector<HTMLElement>("h1")?.focus();
  }, [entry]);
  return (
    <div className="old">
      <Frame theme={theme} mainRef={main}>
        <Onboarding
          entry={entry}
          onEntry={(next) =>
            // 「再收一批」是从里面打开的，退出来回到里面。
            void go(
              next
                ? to("start", next)
                : entry === "import_more"
                  ? to("prompts")
                  : to("start"),
            )
          }
          onDone={onDone}
        />
      </Frame>
    </div>
  );
}

const typing = () =>
  !!document.activeElement?.matches(
    "input, textarea, select, [contenteditable]",
  );

/** 有库以后的样子：侧栏，和当前这一页。 */
function Main() {
  const { page, path } = useRoute();
  const go = useGo();
  const { refresh } = useShell();
  const [finding, setFinding] = useState(false);
  const old = page === "old";
  const at = old ? null : (page as MainPage);
  const { Page, title } = MAIN.find((p) => p.id === at) ?? MAIN[0];

  useEffect(() => {
    function key(event: KeyboardEvent) {
      const command = event.metaKey || event.ctrlKey;
      // 有弹窗开着时，先答弹窗。
      const asked = document.querySelector("dialog[open]:not(.palette)");
      if (asked || event.altKey) return;
      if (command && event.key === "k") {
        event.preventDefault();
        setFinding((open) => !open);
      } else if (command && /^[1-7]$/.test(event.key)) {
        event.preventDefault();
        setFinding(false);
        void go(to(MAIN[Number(event.key) - 1].id));
      } else if (desktopAvailable && command && event.key === "r") {
        // 网页里 ⌘R 是浏览器自己的，也会重新读。
        event.preventDefault();
        refresh();
      } else if (command && event.key === "[" && canGoBack()) {
        event.preventDefault();
        history.back();
      } else if (command && event.key === "]") {
        event.preventDefault();
        history.forward();
      } else if (event.key === "/" && !command && !typing()) {
        const box = document.querySelector<HTMLElement>("[data-find]");
        if (!box) return;
        event.preventDefault();
        box.focus();
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [go, refresh]);

  // 换了页而焦点没有落处时，放到页名上，读屏的人知道到了哪里。
  const shown = old ? "old" : [page, ...path].join("/");
  const first = useRef(shown);
  useEffect(() => {
    document.title = `${old ? "旧界面" : title} · Continuo`;
    if (first.current === shown) return;
    first.current = shown;
    if (old) return;
    const { activeElement } = document;
    if (!activeElement || activeElement === document.body)
      document
        .querySelector<HTMLElement>(".app-page h1[tabindex]")
        ?.focus({ preventScroll: true });
  }, [shown, old, title]);

  return (
    <div className="app-frame">
      <Side at={at} onFind={() => setFinding(true)} />
      <div className="app-main">
        <NotSyncingYet />
        {old ? (
          <OldPages />
        ) : (
          <main className="ui app-page" key={page}>
            <Page />
          </main>
        )}
        <ToastPlace />
      </div>
      {finding && <Palette onClose={() => setFinding(false)} />}
    </div>
  );
}

/** App 要等人看过「哪些会自动写」，才自己开始同步。 */
function NotSyncingYet() {
  const { sync, openPage } = useShell();
  const { connection } = useConnection();
  if (
    connection.mode !== "app" ||
    !sync?.remote_configured ||
    !sync.disclosure?.length
  )
    return null;
  return (
    <div className="ui" role="status">
      <div className="strip">
        <span className="grow">自动同步还没开始，要先看一下说明。</span>
        <button
          type="button"
          className="btn sec"
          onClick={() => openPage("sync", "disclosure")}
        >
          看说明
        </button>
      </div>
    </div>
  );
}
