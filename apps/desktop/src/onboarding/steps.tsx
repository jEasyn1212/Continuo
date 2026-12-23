import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import {
  describeError,
  desktopAvailable,
  ErrorNotice,
  NotYet,
  Panel,
  patient,
  ServiceError,
  SYNCS_ITSELF,
  useConnection,
  useLoad,
  useLocalAction,
  useShell,
  type LocalOutcome,
  type Method,
} from "../common";
import "./onboarding.css";

export interface Step {
  title: string;
  done: boolean;
  /** One line about how it ended. */
  summary?: ReactNode;
  body: () => ReactNode;
}

/** The steps in order; the first one that is not done is open. */
export function Steps({ steps }: { steps: Step[] }) {
  const found = steps.findIndex((step) => !step.done);
  const now = found < 0 ? steps.length - 1 : found;
  return (
    <ol className="ob-steps">
      {steps.map((step, index) => {
        const done = step.done && index !== now;
        return (
          <li
            key={step.title}
            className={done ? "ob-done" : index === now ? "ob-now" : "ob-todo"}
            aria-current={index === now ? "step" : undefined}
          >
            <span className="ob-mark" aria-hidden="true">
              {done ? "✓" : index + 1}
            </span>
            <div>
              <h2>
                {step.title}
                {done && <span className="ob-hidden">（已完成）</span>}
              </h2>
              {done && step.summary && (
                <div className="muted">{step.summary}</div>
              )}
              {index === now && <div className="ob-body">{step.body()}</div>}
            </div>
          </li>
        );
      })}
    </ol>
  );
}

/**
 * Most reads of a wizard take the local lock for a moment. So they run one after another, wait
 * for another program to finish, and a change starts after them.
 */
let queue: Promise<unknown> = Promise.resolve();
function inTurn<T>(load: () => Promise<T>): Promise<T> {
  const turn = queue.then(() => patient(load));
  queue = turn.catch(() => {});
  return turn;
}

/**
 * `useLoad` that also reads again after every refresh of the shell: what was done in a terminal
 * need not have moved the library, so its commit alone cannot tell.
 */
export function useFresh<T>(key: string | null, load: () => Promise<T>) {
  const { sync } = useShell();
  const loaded = useLoad(key, () => inTurn(load));
  const { reload } = loaded;
  const seen = useRef(sync);
  useEffect(() => {
    if (seen.current === sync) return;
    seen.current = sync;
    reload();
  }, [sync, reload]);
  return loaded;
}
/** The last answer, so that a step does not close and reopen while it is read again. */
export function useKept<T>(value: T | undefined): T | undefined {
  const last = useRef(value);
  if (value !== undefined) last.current = value;
  return last.current;
}

type End = "cancelled" | "elsewhere" | "stale" | "failed";
export interface Change {
  /** Something is being changed, or what it changed is being read again. */
  busy: boolean;
  end: End | null;
  error: unknown;
  go: <T>(
    act: () => Promise<LocalOutcome<T>>,
    done?: (data: T) => void,
  ) => Promise<LocalOutcome<T>>;
}

/** Runs one change of a step, remembers how it ended and reads everything again after it. */
export function useChange(): Change {
  const { refresh, refreshing } = useShell();
  const [state, setState] = useState<{
    running: boolean;
    end: End | null;
    error?: unknown;
  }>({ running: false, end: null });
  return {
    busy: state.running || refreshing,
    end: state.end,
    error: state.error,
    async go(act, done) {
      setState({ running: true, end: null });
      await queue;
      const outcome = await act();
      setState({
        running: false,
        end: outcome.status === "done" ? null : outcome.status,
        error: outcome.status === "failed" ? outcome.error : undefined,
      });
      if (outcome.status === "done") done?.(outcome.data);
      if (["done", "failed", "stale"].includes(outcome.status)) refresh();
      return outcome;
    },
  };
}

/** The answer was lost on the way: the change may have happened. */
export const isUnknown = (error: unknown) =>
  error instanceof ServiceError &&
  ["connection_lost", "web_unavailable", "service_unavailable"].includes(
    error.code,
  );

/** How the last change of a step ended, where things stand now, and what to do next. */
export function Ended({
  change,
  now,
  retry,
}: {
  change: Change;
  /** Where things stand, from what was just read. */
  now: ReactNode;
  retry?: () => void;
}) {
  const { refreshing } = useShell();
  if (!change.end) return null;
  const standing = (
    <p className="ob-now-line">
      <strong>现在：</strong>
      {refreshing ? "正在重新读取…" : now}
    </p>
  );
  if (change.end === "failed")
    return (
      <div className="ob-ended">
        <ErrorNotice error={change.error} retry={retry} />
        {isUnknown(change.error) && (
          <p className="warn-text">
            不知道刚才那一步有没有做成。先看下面重新读到的状态，再决定要不要重做。
          </p>
        )}
        {standing}
      </div>
    );
  return (
    <div className="notice ob-ended" role="status">
      <strong>
        {change.end === "cancelled"
          ? "没有确认，这一步还没做"
          : change.end === "stale"
            ? "内容变了，请重新看一遍"
            : "这一步要到别处做完"}
      </strong>
      {change.end === "elsewhere" && (
        <p>
          {desktopAvailable
            ? "在终端里做完后，回到这里点「做完了，重新检查」。"
            : "在 Continuo App 或终端里做完后，回到这里点「做完了，重新检查」。"}
        </p>
      )}
      {standing}
      {change.end === "elsewhere" && <Recheck />}
    </div>
  );
}

/** Reads everything again after something was done in the App or a terminal. */
export function Recheck() {
  const { refresh, refreshing } = useShell();
  return (
    <button
      type="button"
      aria-disabled={refreshing}
      onClick={() => !refreshing && refresh()}
    >
      {refreshing ? "正在检查…" : "做完了，重新检查"}
    </button>
  );
}

/** Shows `children` only where every operation can be called; otherwise says what is missing. */
export function Needs({
  methods,
  children,
}: {
  methods: Method[];
  children: ReactNode;
}) {
  const { can } = useConnection();
  const states = methods.map(can);
  if (states.includes("not_provided"))
    return <NotYet>这一步要等后续版本，现在不用处理。</NotYet>;
  if (states.includes("off")) {
    const { next } = describeError(
      new ServiceError("permission_denied", "off"),
    );
    return (
      <div className="inset">
        <strong>网页没有开启这一步需要的权限</strong>
        <p className="muted">{next}</p>
        <p className="muted">也可以改用 Continuo App，进度以知识库为准。</p>
      </div>
    );
  }
  return children;
}

/**
 * In front of a button that syncs: what is applied without asking from then on, read once. The
 * wizard shows it where the person is, because leaving for the sync page would break it off.
 */
export function ReadFirst({ children }: { children: ReactNode }) {
  const { sync } = useShell();
  const { can, connection } = useConnection();
  const run = useLocalAction();
  const change = useChange();
  const lines = sync?.disclosure;
  if (!lines?.length) return children;
  // Only the App syncs by itself and has to know that this was read.
  const asks = connection.mode === "app" && can("sync.acknowledge") === "ready";
  return (
    <>
      <div className="inset">
        <strong>同步之前先看一下</strong>
        <ul className="bullets">
          {lines.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
        {asks && <p className="muted">{SYNCS_ITSELF}</p>}
        <Ended change={change} now="还没有同步。" />
        {asks && (
          <div className="actions">
            <button
              type="button"
              className="primary"
              disabled={change.busy}
              onClick={() =>
                void change.go(() =>
                  run("sync.acknowledge", { kind: "disclosure" }),
                )
              }
            >
              知道了
            </button>
          </div>
        )}
      </div>
      {!asks && children}
    </>
  );
}

/** A labelled input that says what is wrong once it was left. */
export function Field({
  label,
  hint,
  value,
  onChange,
  problem,
  placeholder,
  disabled,
}: {
  label: string;
  hint?: ReactNode;
  value: string;
  onChange: (value: string) => void;
  problem: string | null;
  placeholder?: string;
  disabled?: boolean;
}) {
  const id = useId();
  const [left, setLeft] = useState(!!value);
  const wrong = left ? problem : null;
  return (
    <div className="ob-field">
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        value={value}
        placeholder={placeholder}
        disabled={disabled}
        spellCheck={false}
        autoCapitalize="off"
        autoComplete="off"
        aria-invalid={!!wrong}
        aria-describedby={`${id}-hint`}
        onChange={(event) => onChange(event.target.value)}
        onBlur={() => {
          setLeft(true);
          onChange(value.trim());
        }}
      />
      <small id={`${id}-hint`} className={wrong ? "warn-text" : undefined}>
        {wrong ?? hint}
      </small>
    </div>
  );
}

/** Said apart from the steps: what Continuo cannot do, and what is left to the person. */
export function LeftOver({
  missing,
  unverified = [],
  manual,
}: {
  missing: ReactNode[];
  /** Written, but nobody saw the agent use it. */
  unverified?: ReactNode[];
  manual: ReactNode[];
}) {
  return (
    <Panel title="另外要知道的">
      <section aria-label="Continuo 现在做不到的">
        <h3>Continuo 现在做不到的</h3>
        {missing.map((text, index) => (
          <NotYet key={index}>{text}</NotYet>
        ))}
      </section>
      <Listed title="要你自己做的" items={manual} />
      <Listed title="还没有在真实环境里验证过的" items={unverified} />
    </Panel>
  );
}
function Listed({ title, items }: { title: string; items: ReactNode[] }) {
  if (!items.length) return null;
  return (
    <section aria-label={title}>
      <h3>{title}</h3>
      <ul className="ob-list">
        {items.map((text, index) => (
          <li key={index}>{text}</li>
        ))}
      </ul>
    </section>
  );
}
