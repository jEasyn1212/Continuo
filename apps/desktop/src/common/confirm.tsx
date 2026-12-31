import {
  createContext,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  call,
  confirmLocally,
  desktopAvailable,
  NeedsLocalConfirmation,
  ServiceError,
  type ConfirmationRequest,
} from "../api";
import { OPERATIONS, terminalCommand, type Method } from "../operations";
import { CopyLine } from "./CopyLine";
import type { FileSummary } from "./changes";
import { Effects, effectWords } from "./EffectGroups";
import { describeError } from "./errors";
import { FileList } from "./FileTree";
import { Modal } from "./Modal";

type Params = Record<string, unknown>;

/** How a change ended. `cancelled`, `stale` and `elsewhere` changed nothing. */
export type LocalOutcome<T> =
  | { status: "done"; data: T }
  /** Closed before confirming, or refused in the native dialog or by macOS. Already told. */
  | { status: "cancelled" }
  /** The plan changed: load the preview again and let the person look at it. Already told. */
  | { status: "stale" }
  /** Has to be done in the App or a terminal. Already told. */
  | { status: "elsewhere" }
  /** Show it with `ErrorNotice` and read again: a step before the failure may have been kept. */
  | { status: "failed"; error: unknown };

type RunLocal = <T>(
  method: Method,
  params?: Params,
) => Promise<LocalOutcome<T>>;
const ConfirmContext = createContext<RunLocal | null>(null);

/**
 * Parameters that say which preview or version the person looked at. Sending the same one again
 * can only fail again: the page has to read anew.
 */
const SEEN = ["plan", "preview", "version", "expected", "items"];

/**
 * Operations core asks a value for after the confirmation, in the App's own native window: a
 * secret or a passphrase never goes through this page.
 */
const TYPED: Partial<Record<Method, string>> = {
  "secret.set": "密钥的值",
  "recovery.create": "恢复口令",
};

type View = { step: number } & (
  | { kind: "review"; request: ConfirmationRequest }
  | { kind: "waiting"; request: ConfirmationRequest }
  | { kind: "elsewhere"; request: ConfirmationRequest; params: Params }
  | { kind: "refused"; method: Method; error: unknown }
  | { kind: "stale"; method: Method; error: unknown }
);

/**
 * The only way a page makes a change. It calls the operation; when core wants a local
 * confirmation it shows core's own summary, effects and code, and in the App hands over to the
 * native dialog (and macOS for the device owner). A browser can never confirm: it shows the same
 * request and where to do it instead. Several confirmations in a row (`repo.join`) are followed.
 */
export function useLocalAction(): RunLocal {
  const run = useContext(ConfirmContext);
  if (!run) throw new Error("LocalConfirmation is missing");
  return run;
}

/** Owns the confirmation dialog. Part of the shell. */
export function LocalConfirmation({ children }: { children: ReactNode }) {
  const [view, setView] = useState<View | null>(null);
  const answer = useRef<((go: boolean) => void) | null>(null);
  const running = useRef(false);

  const run = useMemo<RunLocal>(() => {
    const ask = (next: View) => {
      setView(next);
      return new Promise<boolean>((resolve) => (answer.current = resolve));
    };
    async function steps<T>(
      method: Method,
      params: Params,
    ): Promise<LocalOutcome<T>> {
      let step = 1;
      let send = () => call<T>(method, params);
      for (;;) {
        try {
          return { status: "done", data: await send() };
        } catch (error) {
          if (error instanceof NeedsLocalConfirmation) {
            const { request } = error;
            if (!desktopAvailable || !request.binding) {
              await ask({ kind: "elsewhere", step, request, params });
              return { status: "elsewhere" };
            }
            if (!(await ask({ kind: "review", step, request })))
              return { status: "cancelled" };
            setView({ kind: "waiting", step, request });
            step++;
            send = () => confirmLocally<T>(request, params);
            continue;
          }
          const code = error instanceof ServiceError ? error.code : "";
          if (
            ["confirmation_declined", "needs_local_confirmation"].includes(code)
          ) {
            if (!(await ask({ kind: "refused", step, method, error })))
              return { status: "cancelled" };
          } else if (
            ["confirmation_stale", "plan_changed", "probe_failed"].includes(
              code,
            )
          ) {
            const again = await ask({ kind: "stale", step, method, error });
            if (!again || SEEN.some((key) => params[key]))
              return { status: "stale" };
          } else return { status: "failed", error };
          setView(null);
          step = 1;
          send = () => call<T>(method, params);
        }
      }
    }
    return async (method, params = {}) => {
      if (running.current)
        return {
          status: "failed",
          error: new ServiceError("busy", "another change is waiting"),
        };
      running.current = true;
      try {
        return await steps(method, params);
      } finally {
        running.current = false;
        answer.current = null;
        setView(null);
      }
    };
  }, []);

  return (
    <ConfirmContext.Provider value={run}>
      {children}
      {view && (
        <div className="ui asking">
          <ConfirmDialog
            key={`${view.kind}-${view.step}`}
            view={view}
            answer={(go) => answer.current?.(go)}
          />
        </div>
      )}
    </ConfirmContext.Provider>
  );
}

function ConfirmDialog({
  view,
  answer,
}: {
  view: View;
  answer: (go: boolean) => void;
}) {
  const close = (label: string) => (
    <button type="button" data-autofocus onClick={() => answer(false)}>
      {label}
    </button>
  );
  if (view.kind === "refused" || view.kind === "stale") {
    const { title, next } = describeError(view.error);
    return (
      <Modal
        title={OPERATIONS[view.method]}
        role="alertdialog"
        onCancel={() => answer(false)}
        actions={
          <>
            {close("关闭")}
            <button
              type="button"
              className="primary"
              onClick={() => answer(true)}
            >
              {view.kind === "stale" ? "重新预览" : "再试一次"}
            </button>
          </>
        }
      >
        <p>
          <strong>{title}。</strong>
          {next}
        </p>
      </Modal>
    );
  }
  const { request } = view;
  const name = OPERATIONS[request.method];
  const typed = TYPED[request.method];
  if (view.kind === "waiting")
    return (
      <Modal
        title={`等你确认「${name}」`}
        // The native dialog is in front; its own cancel button is the way out.
        onCancel={() => {}}
        actions={<span className="muted">确认或取消后，这里会自动关闭</span>}
      >
        <p role="status">
          请看 Continuo 弹出的系统对话框，核对确认码 <Code request={request} />
          ，一致再点「确认」。
          {request.assurance === "owner" &&
            "随后 macOS 会要求 Touch ID 或登录密码，那里也应显示同一个确认码。"}
          {typed && `最后在 Continuo 弹出的小窗口里输入${typed}。`}
        </p>
      </Modal>
    );
  if (view.kind === "elsewhere") {
    const command = terminalCommand(request.method, view.params);
    return (
      <Modal
        title={
          desktopAvailable
            ? `「${name}」要在终端里做`
            : `「${name}」不能在浏览器里确认`
        }
        onCancel={() => answer(false)}
        actions={close("知道了")}
      >
        <Request request={request} />
        <p>
          <strong>还没有做任何改动。</strong>
          {desktopAvailable
            ? "这一步现在只能在终端里做。请把下面这行粘贴到终端运行。"
            : command
              ? "请打开 Continuo App 做同样的操作，或者把下面这行粘贴到终端运行，在那里核对确认。"
              : "请打开 Continuo App 做同样的操作。"}
        </p>
        {command && <CopyLine text={command} />}
      </Modal>
    );
  }
  return (
    <Modal
      title={view.step > 1 ? `「${name}」还有第 ${view.step} 步要确认` : name}
      onCancel={() => answer(false)}
      actions={
        <>
          {close("取消")}
          <button
            type="button"
            className="primary"
            onClick={() => answer(true)}
          >
            去确认
          </button>
        </>
      }
    >
      <Request request={request} />
      <p className="muted">
        点「去确认」后会弹出系统对话框，在那里点「确认」才会执行。
        {request.assurance === "owner" &&
          "这次改动风险较高，还需要 Touch ID 或这台 Mac 的登录密码。"}
        {typed &&
          `确认之后会再弹出一个小窗口，在那里输入${typed}。输入的内容不经过这个页面，也不显示出来。`}
      </p>
    </Modal>
  );
}

function Code({ request }: { request: ConfirmationRequest }) {
  return <code className="confirm-code">{request.code}</code>;
}

/**
 * Core's own request, as text: summary, effects, details and code. A long one starts with core's
 * overview (totals, high-risk effects first, how many are left); the details hold all of it.
 */
function Request({ request }: { request: ConfirmationRequest }) {
  if (!request.binding) return null;
  const { overview } = request;
  const original = overview?.summary ?? request.summary;
  const summary = original.map((line) =>
    /^(把知识库的内容写进落点 |接管落点 |把落点 |落点 )/.test(line)
      ? effectWords(line)
      : line,
  );
  const effects = (overview?.effects ?? request.effects).map((effect) =>
    "text" in effect ? { kind: effect.kind, detail: effect.text } : effect,
  );
  return (
    <>
      <Lines lines={summary} more={overview?.summary_more} />
      {effects.length > 0 && (
        <section aria-label="影响">
          <h3>影响</h3>
          {overview?.totals && <p>{effectWords(overview.totals)}</p>}
          <Effects effects={effects} />
          {overview?.effects_more && (
            <p className="muted">{overview.effects_more}</p>
          )}
        </section>
      )}
      <details className="confirm-details">
        <summary>详情</summary>
        {(overview ||
          parts(summary).some((part, i) => part !== original[i])) && (
          <Lines lines={request.summary} label="全部要做的事" plain />
        )}
        {overview && (
          <>
            <section aria-label="全部影响">
              <h3>全部影响</h3>
              <Effects effects={request.effects} />
            </section>
          </>
        )}
        <ul>
          {request.details.map((line, index) => (
            <li key={index}>{line}</li>
          ))}
          <li>绑定摘要 {request.binding}</li>
        </ul>
      </details>
      <p>
        确认码 <Code request={request} />
      </p>
    </>
  );
}

const VERBS = { 新建: "create", 修改: "modify", 删除: "remove" } as const;
/** Core names one file a line; what stands together becomes one tree. Any other line stays. */
function parts(lines: string[]): (string | FileSummary[])[] {
  const all: (string | FileSummary[])[] = [];
  for (const line of lines) {
    const [, verb, path] = /^(新建|修改|删除) (.*\/.*)$/.exec(line) ?? [];
    const last = all.at(-1);
    if (!verb) all.push(line);
    else {
      const file = { path, change: VERBS[verb as keyof typeof VERBS] };
      if (Array.isArray(last)) last.push(file);
      else all.push([file]);
    }
  }
  return all;
}

function Lines({
  lines,
  more,
  label = "要做的事",
  plain,
}: {
  lines: string[];
  more?: string | null;
  label?: string;
  /** Core's words as they are, whole paths included. */
  plain?: boolean;
}) {
  if (lines.length === 0) return null;
  return (
    <ul className="confirm-summary" aria-label={label}>
      {(plain ? lines : parts(lines)).map((part, index) => (
        <li key={index}>
          {typeof part === "string" ? part : <FileList files={part} brief />}
        </li>
      ))}
      {more && <li className="muted">{more}</li>}
    </ul>
  );
}
