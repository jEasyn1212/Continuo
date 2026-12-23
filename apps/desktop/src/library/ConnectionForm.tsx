import { useLayoutEffect, useRef, useState } from "react";
import {
  AgentLogo,
  agentName,
  call,
  ErrorNotice,
  Fold,
  oneLine,
  patient,
  Said,
  secretName,
  useAgents,
  useConnection,
  useLoad,
  useNames,
} from "../common";
import { Unfinished, useActing } from "./acting";
import {
  beyond,
  destination,
  problems,
  redirected,
  refused,
  toFile,
  toForm,
  type ConnectionFields,
  type Form,
  type Pair,
  type Refused,
} from "./connection";
import type { Entry } from "./types";
import { validId } from "./words";

interface Secrets {
  /** Can be named in a connection. */
  ready: string[];
  /** Typed on this machine; a connection can name them only once they are published. */
  drafts: string[];
  uses?: { id: string; entry?: string }[];
}
const NO_SECRETS: Secrets = { ready: [], drafts: [] };

/**
 * The settings of one connection as a form. The text of the file stays the truth: every change
 * writes it again, and the form follows the text only when that goes back to the library's.
 */
export function ConnectionForm({
  entry,
  text,
  disabled,
  error,
  onChange,
}: {
  entry: Pick<Entry, "content" | "fields">;
  text: string;
  disabled: boolean;
  /** Why the service refused this text, if it did. */
  error: unknown;
  /** `problem`: what has to be put right before this text can be looked at. */
  onChange: (text: string, problem: string) => void;
}) {
  const content = entry.content ?? "";
  const [form, setForm] = useState(() => toForm(entry.fields ?? {}));
  // What the form started from, and the text it stands for now.
  const origin = useRef({ content, form });
  const mine = useRef(content);
  // Before anything can be typed, which this would overwrite.
  useLayoutEffect(() => {
    if (text !== content || text === mine.current) return;
    const next = toForm(entry.fields ?? {});
    origin.current = { content, form: next };
    mine.current = content;
    setForm(next);
  }, [text, content, entry.fields]);
  const { own = "", comments = false } = beyond(content) ?? {};
  const set = (change: Partial<Form>) => {
    const next = { ...form, ...change };
    setForm(next);
    const file = toFile(next, own);
    const { current: start } = origin;
    // Typed back to how it was: the file is the library's again, letter by letter.
    mine.current =
      start.content === content && file === toFile(start.form, own)
        ? content
        : file;
    onChange(mine.current, problems(next)[0] ?? "");
  };
  const { can } = useConnection();
  const list = useLoad(can("secret.list") === "ready" ? "secrets" : null, () =>
    patient(() =>
      call<{
        published: string[];
        local_only: string[];
        drafts: string[];
        uses?: { id: string; entry?: string }[];
      }>("secret.list"),
    ),
  );
  const { data } = list;
  const ready = data
    ? [...new Set([...data.published, ...data.local_only])].sort()
    : [];
  const secrets = data
    ? {
        ready,
        drafts: data.drafts.filter((id) => !ready.includes(id)),
        uses: data.uses,
      }
    : NO_SECRETS;
  const http = form.transport === "http";
  const moved = redirected(origin.current.form, form);
  const wrong = problems(form);
  const no = refused(error);
  const field = (name: keyof Form, label: string, placeholder = "") => (
    <div className="library-field">
      <label className="library-field">
        <span>{label}</span>
        <input
          {...mark(no, name)}
          value={form[name] as string}
          disabled={disabled}
          spellCheck={false}
          autoCapitalize="off"
          placeholder={placeholder}
          onChange={(event) => set({ [name]: event.target.value })}
        />
      </label>
      <Why no={no} at={name} />
    </div>
  );
  return (
    <div className="library-connection">
      {field("description", "说明（选填，写它是做什么的）")}
      <fieldset disabled={disabled}>
        <legend>怎么连</legend>
        <div className="library-choices">
          {(
            [
              ["http", "连一个网址"],
              ["stdio", "在这台电脑上启动程序"],
            ] as const
          ).map(([value, name]) => (
            <label key={value}>
              <input
                type="radio"
                name="transport"
                checked={form.transport === value}
                onChange={() => set({ transport: value })}
              />
              {name}
            </label>
          ))}
        </div>
      </fieldset>
      {http ? (
        <>
          {field("url", "地址", "https://example.com/mcp")}
          <Pairs
            what="请求头"
            field="headers"
            no={no}
            list={form.headers}
            secrets={secrets}
            bearer
            disabled={disabled}
            onChange={(headers) => set({ headers })}
          />
        </>
      ) : (
        <>
          {field("command", "启动命令（只写程序本身）", "npx")}
          <div className="library-field">
            <label className="library-field">
              <span>参数（每行一个，不用加引号）</span>
              <textarea
                {...mark(no, "args")}
                rows={Math.min(8, form.args.length + 1)}
                value={form.args.join("\n")}
                disabled={disabled}
                spellCheck={false}
                onChange={(event) =>
                  set({
                    args: event.target.value
                      ? event.target.value.split("\n")
                      : [],
                  })
                }
              />
            </label>
            <Why no={no} at="args" />
          </div>
          {field("cwd", "在哪个文件夹里启动（选填）")}
          <Pairs
            what="环境变量"
            field="env"
            no={no}
            list={form.env}
            secrets={secrets}
            disabled={disabled}
            onChange={(env) => set({ env })}
          />
        </>
      )}
      {!!list.error && <ErrorNotice error={list.error} retry={list.reload} />}
      {moved.length > 0 && !!destination(form) && (
        <div className="notice error" role="status">
          <strong>
            {http
              ? "地址换了，密钥没换：密钥会交给新的地址"
              : "启动的程序换了，密钥没换：密钥会交给新的程序"}
          </strong>
          <p>
            {moved.map(oneLine).join("、")} 会交给{" "}
            <code>{oneLine(destination(form))}</code>
            。确认它可信再保存；拿不准就先把密钥拿掉。
          </p>
        </div>
      )}
      <Excluded
        excluded={form.exclude}
        disabled={disabled}
        onChange={(exclude) => set({ exclude })}
      />
      <Why no={no} at="targets.exclude" />
      {can("secret.set") !== "not_provided" && (
        <NewSecret
          drafts={secrets.drafts}
          taken={[...secrets.ready, ...secrets.drafts]}
          disabled={disabled}
          reload={list.reload}
        />
      )}
      {own && (
        <Fold title="只给某一家 agent 的设置">
          <p className="muted">这些在这里只能看，保存时原样留着。</p>
          <pre tabIndex={0}>{own.trim()}</pre>
        </Fold>
      )}
      {comments && (
        <p className="muted">这个文件里写了注释。从这里保存，注释会去掉。</p>
      )}
      {wrong.length > 0 && text !== content && (
        <ul className="bullets warn-text" aria-label="还要改的地方">
          {wrong.map((problem) => (
            <li key={problem}>{problem}</li>
          ))}
        </ul>
      )}
    </div>
  );
}

const WHY = "library-why";
/** Marks what the service refused; the reason itself is next to it. */
const mark = (no: Refused | null, at: string) =>
  no?.field === at && { "aria-invalid": true, "aria-describedby": WHY };
/** What the service said about one field, next to it. */
function Why({ no, at }: { no: Refused | null; at: string }) {
  return no?.field === at ? (
    <span id={WHY} className="warn-text library-why">
      <Said text={no.why} />
    </span>
  ) : null;
}

function Pairs({
  what,
  field,
  no,
  list,
  secrets,
  bearer,
  disabled,
  onChange,
}: {
  what: string;
  /** What the file calls the list. */
  field: "headers" | "env";
  no: Refused | null;
  list: Pair[];
  secrets: Secrets;
  /** `Bearer ` in front of a secret can be chosen. */
  bearer?: boolean;
  disabled: boolean;
  onChange: (list: Pair[]) => void;
}) {
  const nameOf = useNames();
  /** Two imported ones of one connection differ only in their number. */
  const named = (id: string) => {
    const name = secretName(id, secrets.uses, nameOf);
    return name === oneLine(id) ? name : `${name}（编号末尾 ${id.slice(-4)}）`;
  };
  const change = (at: number, more: Partial<Pair>) =>
    onChange(list.map((p, index) => (index === at ? { ...p, ...more } : p)));
  return (
    <fieldset disabled={disabled}>
      <legend>{what}</legend>
      {list.map((pair, at) => {
        const name = pair.name.trim() || `第 ${at + 1} 个${what}`;
        const { secret } = pair;
        const path = `${field}.${pair.name.trim()}`;
        return (
          <div key={at} className="library-pair">
            <input
              aria-label={`第 ${at + 1} 个${what}的名字`}
              placeholder={bearer ? "Authorization" : "API_TOKEN"}
              {...mark(no, path)}
              value={pair.name}
              spellCheck={false}
              autoCapitalize="off"
              onChange={(event) => change(at, { name: event.target.value })}
            />
            <select
              aria-label={`${name}用什么`}
              value={secret === null ? "text" : "secret"}
              onChange={(event) =>
                change(
                  at,
                  event.target.value === "text"
                    ? { secret: null, bearer: false }
                    : {
                        secret: "",
                        value: "",
                        bearer:
                          !!bearer &&
                          pair.name.trim().toLowerCase() === "authorization",
                      },
                )
              }
            >
              <option value="text">普通文字</option>
              <option value="secret">密钥</option>
            </select>
            {secret === null ? (
              <input
                aria-label={`${name}的内容`}
                {...mark(no, path)}
                value={pair.value}
                spellCheck={false}
                autoCapitalize="off"
                onChange={(event) => change(at, { value: event.target.value })}
              />
            ) : (
              <select
                aria-label={`${name}用哪个密钥`}
                {...mark(no, path)}
                value={secret}
                onChange={(event) => change(at, { secret: event.target.value })}
              >
                <option value="">选一个密钥</option>
                {secret && !secrets.ready.includes(secret) && (
                  <option value={secret}>{named(secret)}</option>
                )}
                {secrets.ready.map((id) => (
                  <option key={id} value={id}>
                    {named(id)}
                  </option>
                ))}
                {secrets.drafts.map((id) => (
                  <option key={id} value={id} disabled>
                    {named(id)}（还没发布）
                  </option>
                ))}
              </select>
            )}
            <button
              type="button"
              aria-label={`去掉${name}`}
              onClick={() => onChange(list.filter((_, index) => index !== at))}
            >
              去掉
            </button>
            {bearer && secret !== null && (
              <label className="library-bearer">
                <input
                  type="checkbox"
                  checked={pair.bearer}
                  onChange={(event) =>
                    change(at, { bearer: event.target.checked })
                  }
                />
                密钥前面加 Bearer
              </label>
            )}
            <Why no={no} at={path} />
          </div>
        );
      })}
      <Why no={no} at={field} />
      <button
        type="button"
        onClick={() =>
          onChange([
            ...list,
            { name: "", value: "", secret: null, bearer: false },
          ])
        }
      >
        加一个{what}
      </button>
    </fieldset>
  );
}

function Excluded({
  excluded,
  disabled,
  onChange,
}: {
  excluded: string[];
  disabled: boolean;
  onChange: (excluded: string[]) => void;
}) {
  const agents = [...new Set([...useAgents().agents, ...excluded])];
  if (!agents.length) return null;
  return (
    <fieldset disabled={disabled}>
      <legend>不给哪些 agent 用</legend>
      <div className="library-choices">
        {agents.map((agent) => (
          <label key={agent}>
            <input
              type="checkbox"
              checked={excluded.includes(agent)}
              onChange={(event) =>
                onChange(
                  event.target.checked
                    ? [...excluded, agent]
                    : excluded.filter((other) => other !== agent),
                )
              }
            />
            <AgentLogo agent={agent} /> {agentName(agent)}
          </label>
        ))}
      </div>
      <p className="muted">
        勾上的 agent 不会再装它，已经装上的会移除。没勾的，由组合决定装不装。
      </p>
    </fieldset>
  );
}

/** Only a name is typed here; the value goes into the App's own window or the terminal. */
function NewSecret({
  drafts,
  taken,
  disabled,
  reload,
}: {
  drafts: string[];
  taken: string[];
  disabled: boolean;
  reload: () => void;
}) {
  const { can } = useConnection();
  const [name, setName] = useState("");
  const acting = useActing(reload, [drafts, taken]);
  const off = can("secret.set") === "off";
  const problem = taken.includes(name)
    ? "已经有这个名字了，直接在上面选它。"
    : name && !validId(name)
      ? "名字只能用小写字母、数字和短横线，字母开头，最多 64 个字。"
      : "";
  return (
    <Fold title="要用的密钥还没存过">
      <p>
        这里只填名字。密钥本身在下一步的安全输入里填，不会显示在页面上，也不会写进这个连接。
      </p>
      {off ? (
        <p className="muted">
          这个网页没有开启需要的权限。请到 App 里做，或者重启 Continuo Web
          并加上 --allow-writes --allow-admin。
        </p>
      ) : (
        <div className="library-pair">
          <input
            aria-label="新密钥的名字"
            placeholder="比如 catalog-token"
            value={name}
            disabled={disabled || acting.busy}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => setName(event.target.value.trim())}
          />
          <button
            type="button"
            disabled={!name || !!problem || disabled || acting.busy}
            onClick={async () => {
              const outcome = await acting.run("secret.set", { id: name });
              if (outcome.status === "done") setName("");
            }}
          >
            {acting.busy ? "正在处理…" : "填写新密钥"}
          </button>
        </div>
      )}
      {problem && <p className="warn-text">{problem}</p>}
      <Unfinished acting={acting} />
      {drafts.length > 0 && (
        <div className="notice">
          <p>
            {drafts.map(oneLine).join("、")}{" "}
            填好了，但还没发布。加密后发布到私有仓，连接里才能选它。
          </p>
          {can("secret.publish") === "ready" ? (
            <button
              type="button"
              disabled={disabled || acting.busy}
              onClick={() => void acting.run("secret.publish", {})}
            >
              发布
            </button>
          ) : (
            <p className="muted">请到同步页的「设备与密钥」里发布。</p>
          )}
        </div>
      )}
    </Fold>
  );
}

/** Whether the form can write this connection without losing anything of it. */
export function editable({ content, fields }: Entry) {
  const more = typeof content === "string" && beyond(content);
  const { args, x } = (fields ?? {}) as ConnectionFields;
  return (
    !!more &&
    !args?.some((arg) => arg.includes("\n")) &&
    Object.keys(x ?? {}).every((agent) => more.own.includes(agent))
  );
}
