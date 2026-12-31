import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  call,
  Damaged,
  Empty,
  ErrorNotice,
  LandingLabel,
  LinksInTheWay,
  StaysBack,
  Page,
  Panel,
  patient,
  Reload,
  sharersOf,
  SyncAgain,
  useAgents,
  useConnection,
  useLoad,
  useShell,
  useTitle,
} from "../common";
import { Interrupted } from "./Interrupted";
import { LandingDetail, type Waiting } from "./LandingDetail";
import { Layouts } from "./Layouts";
import { Left } from "../common/machine/Left";
import "./machine.css";
import {
  READING,
  stateOf,
  stoppedWrite,
  UNREAD,
} from "../common/machine/states";
import { Takeover } from "./Takeover";
import { Alerts } from "../pages/settings/Alerts";
import type { MachineStatus } from "../common/machine/types";
import { Variables } from "./Variables";

/** 本机应用: what each landing looks like now, and every change to the native files. */
export function MachinePage() {
  const { can } = useConnection();
  const title = useTitle();
  const { sync, refresh, refreshing, openEntry, openPage } = useShell();
  const { layout, layouts, layoutsError, loading } = useAgents();
  const [round, setRound] = useState(0);
  const [picked, setPicked] = useState<string | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const detail = useRef<HTMLDivElement>(null);
  // Counts the requests from a landing to show the takeover plan.
  const [wanted, setWanted] = useState(0);
  const readable = can("local.status");
  // A sync cut short leaves the layouts unread as well, and is settled here all the same.
  const status = useLoad(
    readable === "ready" ? (layout?.id ?? (layoutsError ? "" : null)) : null,
    () => patient(() => call<MachineStatus>("local.status")),
  );
  // While a write is open the service says what stopped, not how the landings are.
  const machine = status.data ?? stoppedWrite(status.error);
  // Then the overview knows which file it is; the errors here would send people to a sync.
  const damaged = machine ? undefined : sync?.damaged;
  const { reload } = status;
  const again = useCallback(() => {
    reload();
    setRound((n) => n + 1);
  }, [reload]);
  const reread = () => {
    refresh();
    again();
  };
  // A sync in the background moved the library: every preview here is out of date.
  const head = useRef(sync?.head);
  useEffect(() => {
    if (sync && head.current !== sync.head) again();
    head.current = sync?.head ?? head.current;
  }, [sync, again]);
  const ids = [...(sync?.held ?? []), ...(status.data?.held_back?.items ?? [])];
  // Why they wait, and which of them are one change.
  const waits = useLoad(
    ids.length && can("sync.held") === "ready"
      ? `${ids.join()}#${round}`
      : null,
    () => patient(() => call<Waiting>("sync.held")),
  );
  // Another landing may share the place that keeps one from being written: only the list says so.
  const unreached = [
    ...(sync?.last_error?.landings ?? []),
    ...sharersOf(waits.data?.held),
  ];
  const rows = (layout?.targets ?? [])
    .map((landing) => ({
      landing,
      state: stateOf(
        landing,
        machine,
        status.loading ? READING : UNREAD,
        sync?.held,
        waits.data,
        sync?.declined,
        unreached,
      ),
    }))
    .sort((a, b) => a.state.rank - b.state.rank);
  // Nothing picked yet: the most urgent one, once the states are known.
  const shown =
    rows.find((r) => r.landing.id === picked) ??
    (status.loading ? undefined : rows[0]);
  // It stays while its state changes, or its receipt would go with it.
  const shownId = shown?.landing.id;
  // Before another one can be clicked.
  useLayoutEffect(() => {
    if (shownId) setPicked(shownId);
  }, [shownId]);

  return (
    <Page
      title="本机应用"
      help="知识库里的内容，写进这台电脑上各个 agent 的原生文件时是什么状态。"
      actions={
        <Reload
          loading={refreshing || loading || status.loading}
          onClick={reread}
        />
      }
    >
      <Interrupted status={machine} round={round} reread={reread} />
      {damaged && (
        <Panel title="读不了的记录">
          <Damaged damaged={damaged} />
        </Panel>
      )}
      {layoutsError ? (
        machine?.interrupted || damaged ? (
          <p className="muted">
            {damaged
              ? "处理好上面这份记录，再同步一次，这里才会列出各个落点。"
              : "处理好上面这次写入，再同步一次，这里才会列出各个落点。"}
          </p>
        ) : (
          <ErrorNotice error={layoutsError} />
        )
      ) : (
        <>
          {status.data?.takeover && <Alerts takeover={status.data.takeover} />}
          <StaysBack back={status.data?.held_back}>
            {!!status.data?.held_back?.items.length && (
              <button
                type="button"
                onClick={() =>
                  openPage("sync", "waiting", status.data!.held_back!.items[0])
                }
              >
                去同步页
              </button>
            )}
          </StaysBack>
          <LinksInTheWay status={status.data} action={<SyncAgain />} />
          {layout && (
            <div className="machine-landings">
              <Panel
                title={`落点 · ${layout.title ?? layout.id}`}
                aside={<span className="muted">{rows.length} 个</span>}
              >
                {readable === "off" && (
                  <p className="muted">
                    网页没有开启读取本机配置，所以看不到写入状态。重启 Continuo
                    Web 并加上 --allow-admin 就能看到。
                  </p>
                )}
                {!machine && !damaged && !!status.error && (
                  <ErrorNotice error={status.error} />
                )}
                <ul className="machine-list" ref={list}>
                  {rows.map(({ landing, state }) => (
                    <li key={landing.id}>
                      <button
                        type="button"
                        className="row"
                        title={title(landing.id)}
                        aria-current={landing === shown?.landing}
                        onClick={() => {
                          setPicked(landing.id);
                          // Stacked in a narrow window: the detail is below the list.
                          if (
                            detail.current!.getBoundingClientRect().top >=
                            list.current!.getBoundingClientRect().bottom
                          )
                            detail.current!.scrollIntoView?.({
                              block: "start",
                            });
                        }}
                      >
                        <LandingLabel
                          agent={landing.agent}
                          landing={landing.id}
                        />
                        <span className={state.rank <= 10 ? "tag warn" : "tag"}>
                          <span aria-hidden="true">{state.mark}</span>
                          {state.text}
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              </Panel>
              <div className="split-detail" ref={detail}>
                {shown && readable === "ready" && (
                  <LandingDetail
                    key={shown.landing.id}
                    landing={shown.landing}
                    state={shown.state}
                    status={machine}
                    waits={waits.data}
                    unread={waits.loading}
                    round={round}
                    reread={reread}
                    takeOver={() => setWanted((n) => n + 1)}
                  />
                )}
              </div>
            </div>
          )}
          {layout && readable === "ready" && (
            <Left
              status={status.data}
              present={layout.targets.map((t) => t.id)}
              round={round}
              reread={reread}
            />
          )}
          <Variables round={round} reread={reread} />
          {layouts.length > 0 ? (
            <Layouts round={round} reread={reread} />
          ) : (
            !loading && (
              <Empty title="知识库里还没有布局">
                <p>从这台电脑导入后，会自动生成第一组布局。</p>
                <button
                  type="button"
                  className="primary"
                  onClick={() => openEntry("import")}
                >
                  从这台电脑导入
                </button>
              </Empty>
            )
          )}
          {layout && readable === "ready" && (
            <Takeover
              status={status.data}
              round={round}
              reread={reread}
              wanted={wanted}
            />
          )}
        </>
      )}
    </Page>
  );
}
