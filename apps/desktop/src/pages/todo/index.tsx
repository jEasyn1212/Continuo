import { useEffect, useRef } from "react";
import { ErrorNotice, useShell } from "../../common";
import {
  findTodo,
  useDevices,
  useHeld,
  useMachine,
  useSecrets,
  useTodos,
  type Todo,
} from "../../data";
import {
  agoText,
  Bones,
  Button,
  Empty,
  Head,
  Icon,
  Reused,
  Split,
  Title,
  type IconName,
} from "../../design";
import { stoppedWrite } from "../../common/machine/states";
import { Outcome as LocalOutcome } from "../../common/machine/parts";
import { to, useGo, useRoute } from "../../shell/route";
import { Outcome } from "../../common/sync/change";
import { Desk, useDecisions } from "./desk";
import { Decide } from "./Decide";
import { Compare } from "./Compare";
import { Edit } from "./Edit";
import { Keys } from "./Keys";
import { Other } from "./Other";
import "./todo.css";

const icon = (t: Todo): IconName => {
  switch (t.kind) {
    case "change":
      return t.about === "connection"
        ? "mcp"
        : t.about === "program"
          ? "run"
          : "file";
    case "edited":
      return "file";
    case "conflict":
      return "prompt";
    case "keys":
      return "key";
    case "join":
    case "roster":
      return "computer";
    case "offline":
      return "offline";
    default:
      return "alert";
  }
};
function Detail({ item }: { item: Todo }) {
  switch (item.kind) {
    case "change":
      return (
        <Decide key={JSON.stringify([item.rows, item.change])} item={item} />
      );
    case "conflict":
      return <Compare item={item} />;
    case "edited":
      return <Edit key={JSON.stringify(item.region)} item={item} />;
    case "keys":
      return <Keys item={item} />;
    default:
      return <Other item={item} />;
  }
}
export function Page() {
  const { items, count, unread } = useTodos();
  const {
    path: [id],
  } = useRoute();
  const go = useGo();
  const selected = id && findTodo(items, id);
  const last = useRef<{ id: string; index: number } | null>(null);
  // 删除一件后留在原位。刷新期间不把尚未读到的地址当成已经处理过。
  const previous = last.current;
  const moved = previous && !items.some((i) => i.id === previous.id);
  const item =
    selected || items[moved ? Math.min(items.length - 1, previous.index) : 0];
  const desk = useDecisions(item);
  const { change, local, refresh } = desk;
  const { syncError } = useShell();
  const old = [useHeld(), useMachine(), useDevices(), useSecrets()].filter(
    (v) => v.error && v.data !== undefined && !stoppedWrite(v.error),
  );
  const stale = !!(old.length || syncError);
  const errors = unread.length || stale;
  const important = items.find(
    (i) =>
      i.kind === "cut" ||
      i.kind === "damaged" ||
      i.kind === "revert" ||
      i.kind === "lost",
  );
  const blocked =
    important &&
    important.id !== item?.id &&
    !(important.kind === "revert" && item?.kind === "copies");
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    list.current
      ?.querySelector("[aria-current]")
      ?.scrollIntoView?.({ block: "nearest" });
  }, [item?.id]);
  useEffect(() => {
    if (count === null || desk.busy || errors) return;
    const next = item?.id;
    if (moved) {
      void go(next ? to("todo", next) : to("todo"), { replace: true });
      document
        .querySelector<HTMLElement>(
          ".list [data-row][aria-current],.todo-empty",
        )
        ?.focus();
    }
    last.current = item ? { id: item.id, index: items.indexOf(item) } : null;
  });
  useEffect(() => {
    if (change.busy) local.clear();
    if (local.busy) change.clear();
  }, [change.busy, local.busy]);
  const message = (change.result || local.result) && (
    <div className="todo-result">
      <Reused>
        <Outcome of={change} />
        <LocalOutcome change={local} />
        <Button
          kind="txt"
          icon="close"
          aria-label="收起结果"
          onClick={() => {
            change.clear();
            local.clear();
          }}
        />
      </Reused>
    </div>
  );
  const problems = !!errors && (
    <div className="todo-errors">
      <Reused>
        {unread.map((u) => (
          <section key={u.what}>
            <p>{u.what}没读到。</p>
            {!!u.error && (
              <ErrorNotice error={u.error} retry={item ? refresh : undefined} />
            )}
          </section>
        ))}
        {stale && (
          <>
            <p>没能刷新，下面是上次读到的内容。</p>
            <ErrorNotice error={syncError || old[0]?.error} retry={refresh} />
          </>
        )}
      </Reused>
    </div>
  );
  if (!item && count !== null)
    return (
      <div className="todo-empty scroll" tabIndex={-1}>
        {message}

        {errors ? (
          <div className="todo-failure">
            <h1>还不能确定有没有待处理的事</h1>
            {problems}
            <div>
              <Button onClick={refresh}>再读一次</Button>
            </div>
          </div>
        ) : (
          <Empty
            title="没有要你处理的事"
            actions={
              <Button onClick={() => go(to("sync"))}>看最近的同步记录</Button>
            }
          >
            普通文字的改动会自己写进
            agent。要运行程序、换地址、删东西，或者两边都改了的时候，才会来这里问你。
          </Empty>
        )}
      </div>
    );
  return (
    <Desk.Provider value={{ ...desk, busy: desk.busy || stale || !!blocked }}>
      <Split
        label="待处理"
        head={<Title count={count ?? undefined}>待处理</Title>}
        list={
          <>
            {problems}
            {!item ? (
              <Bones rows={5} />
            ) : (
              <ul className="todo-list" ref={list}>
                {items.map((t) => (
                  <li key={t.id}>
                    <a
                      className="row two"
                      data-row
                      href={to("todo", t.id)}
                      aria-current={t === item ? "true" : undefined}
                      title={t.from}
                    >
                      <Icon name={icon(t)} />
                      <span className="grow">
                        <span className="t">{t.title}</span>
                        <span className="sub small line">
                          <span className="clip grow">
                            {t.from}
                            {t.kind === "change" && t.follow
                              ? ` · ${t.follow}`
                              : ""}
                          </span>
                          {t.at != null && (
                            <span className="num">{agoText(t.at)}</span>
                          )}
                        </span>
                      </span>
                    </a>
                  </li>
                ))}
              </ul>
            )}
          </>
        }
        flow={item?.kind === "conflict" ? "wide" : true}
        detailLabel="这一件"
        detail={
          <>
            {message}
            {item ? (
              <>
                <Head name={item.title}>
                  <p className="mid">{item.from}</p>
                </Head>
                {blocked && (
                  <div className="todo-errors">
                    先处理{" "}
                    <a className="link" href={to("todo", important.id)}>
                      {important.title}
                    </a>
                  </div>
                )}
                <Detail key={item.id} item={item} />
              </>
            ) : (
              <Bones cols rows={5} />
            )}
          </>
        }
      />
    </Desk.Provider>
  );
}
