import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import {
  agentName,
  ErrorNotice,
  oneLine,
  secretName,
  useAgents,
  useConnection,
  useDraft,
  useNames,
  visible,
} from "../../common";
import { useRefresh, useSecrets } from "../../data";
import {
  Button,
  Check,
  Field,
  Fold,
  Icon,
  Modal,
  Reused,
  Segmented,
  TextButton,
} from "../../design";
import {
  beyond,
  destination,
  redirected,
  refused,
  toFile,
  toForm,
  type Form,
  type Pair,
} from "../../common/entry/connection";
import type { Entry } from "../../common/entry/types";
import { validId } from "../../common/entry/words";
import { Can, Outcome, useChange } from "../../common/sync/change";
import { to } from "../../shell/route";

const blank = toForm({});
/** 表单写回整份文件。改回原样时连注释、换行也恢复，不产生一次无意义的保存。 */
export function useForm(entry?: Entry, dirty = false) {
  const [form, update] = useState(blank);
  const [origin, remember] = useState(blank);
  const mine = useRef("");
  const content = entry?.content ?? "";
  useLayoutEffect(() => {
    if (!entry) return;
    const initial = toForm(entry.fields ?? {});
    // 两边都改时，选「留我写的」只更新保存依据，不覆盖表单。
    if (!dirty && content !== mine.current) update(initial);
    remember(content === mine.current ? form : initial);
    if (!dirty) mine.current = content;
  }, [content, entry?.version]);
  const { comments, own = "" } = beyond(content) ?? {};
  const text = toFile(form, own);
  const set = (next: Form) => {
    update(next);
    const value = toFile(next, own);
    mine.current = entry && value === toFile(origin, own) ? content : value;
    return mine.current;
  };
  return {
    form,
    origin,
    comments,
    own,
    text,
    set,
    reset: () => update(origin),
  };
}

type Values = ReturnType<typeof useForm>;
export function Fields({
  values,
  disabled,
  error,
  change,
  children,
}: {
  values: Values;
  disabled: boolean;
  error?: unknown;
  change: (next: Form) => void;
  children?: ReactNode;
}) {
  const { form, origin, own, comments } = values;
  const set = (patch: Partial<Form>) => change({ ...form, ...patch });
  const http = form.transport === "http";
  const no = refused(error);
  const moved = redirected(origin, form);
  const warning =
    moved.length && destination(form) ? (
      <span className="mark">
        {http ? "网址" : "程序或参数"}换了，密钥没换。保存后{" "}
        {moved.map(oneLine).join("、")} 会交给 {oneLine(destination(form))}
        ，要重新允许。确认可信再保存。
      </span>
    ) : null;
  const agents = [...new Set([...useAgents().agents, ...form.exclude])];
  const input = (
    field: "description" | "url" | "command" | "cwd",
    label: string,
    placeholder: string,
  ) => (
    <input
      className={field === "description" ? "in" : "in mono"}
      spellCheck={false}
      autoCapitalize="off"
      aria-label={label}
      aria-invalid={no?.field === field}
      value={form[field]}
      disabled={disabled}
      placeholder={placeholder}
      onChange={(e) => set({ [field]: e.target.value })}
    />
  );
  const wrong = (field: string) => (no?.field === field ? no.why : undefined);
  return (
    <div className="form mcp-form">
      <Field label="做什么用" wrong={wrong("description")}>
        {input("description", "做什么用", "一句话，给自己看")}
      </Field>
      <Field label="怎么连">
        <Segmented
          label="怎么连"
          value={form.transport}
          disabled={disabled}
          options={[
            { id: "http", text: "连一个网址" },
            { id: "stdio", text: "启动一个程序" },
          ]}
          onChange={(transport) => set({ transport })}
        />
      </Field>
      {http ? (
        <Field label="网址" note={warning} wrong={wrong("url")}>
          {input("url", "网址", "https://example.com/mcp")}
        </Field>
      ) : (
        <>
          <Field label="程序" note={warning} wrong={wrong("command")}>
            {input("command", "程序", "npx")}
          </Field>
          <Field
            label="参数"
            note="每行一个，不用加引号。变量和密钥引用按原文保留。"
            wrong={wrong("args")}
          >
            <textarea
              className="area mono"
              aria-label="参数"
              aria-invalid={!!wrong("args")}
              disabled={disabled}
              rows={Math.min(8, Math.max(3, form.args.length))}
              spellCheck={false}
              value={form.args.join("\n")}
              onChange={(e) =>
                set({ args: e.target.value ? e.target.value.split("\n") : [] })
              }
            />
          </Field>
        </>
      )}
      <Pairs
        key={form.transport}
        http={http}
        pairs={http ? form.headers : form.env}
        disabled={disabled}
        error={error}
        onChange={(list) => set(http ? { headers: list } : { env: list })}
      />
      {!http && (
        <Fold title="在哪个文件夹启动" open={!!form.cwd || !!wrong("cwd")}>
          {input("cwd", "在哪个文件夹启动", "不填就用 agent 当时所在的文件夹")}
          {wrong("cwd") && <p className="mark">{wrong("cwd")}</p>}
        </Fold>
      )}
      {children}
      <Fold
        title={
          form.exclude.length
            ? "不给 " + form.exclude.map(agentName).join("、") + " 用"
            : "不给哪些 agent 用"
        }
        open={!!wrong("targets.exclude")}
      >
        <p className="mid">
          即使上面给了它，勾选以后也不会写给它。已经写进去的会移除。
        </p>
        <div className="line wrap">
          {agents.map((agent) => (
            <Check
              key={agent}
              checked={form.exclude.includes(agent)}
              disabled={disabled}
              onChange={() =>
                set({
                  exclude: form.exclude.includes(agent)
                    ? form.exclude.filter((a) => a !== agent)
                    : [...form.exclude, agent],
                })
              }
            >
              {agentName(agent)}
            </Check>
          ))}
        </div>
        {wrong("targets.exclude") && (
          <p className="mark">{wrong("targets.exclude")}</p>
        )}
      </Fold>
      <Fold title="完整设置">
        {own && (
          <p className="mid">
            只给某一家 agent 的设置在这里看，保存时原样留着。
          </p>
        )}
        <pre className="src scroll" tabIndex={0}>
          {visible(values.text)}
        </pre>
      </Fold>
      {comments && <p className="sub">文件里有注释。从表单保存会去掉注释。</p>}
    </div>
  );
}

function Pairs({
  pairs,
  http,
  disabled,
  error,
  onChange,
}: {
  pairs: Pair[];
  http: boolean;
  disabled: boolean;
  error: unknown;
  onChange: (list: Pair[]) => void;
}) {
  const field = http ? "headers" : "env",
    label = http ? "请求头" : "环境变量";
  const [adding, setAdding] = useState<number | null>(null);
  const { data: list, error: failure, reload } = useSecrets();
  const { refresh } = useRefresh();
  const { can } = useConnection();
  const nameOf = useNames();
  const action = useChange(refresh, list);
  const keys = [
    ...new Set([...(list?.published ?? []), ...(list?.local_only ?? [])]),
  ].sort();
  const drafts = (list?.drafts ?? []).filter((id) => !keys.includes(id));
  const named = (id: string) => {
    const shown = secretName(id, list?.uses, nameOf).replace(
      "收进来的密钥 · 用在 ",
      "",
    );
    return shown === oneLine(id)
      ? shown
      : shown + "（末尾 " + id.slice(-4) + "）";
  };
  const no = refused(error);
  const busy = disabled || action.busy;
  const canChange = !busy && !!list && !failure && !list.paused;
  const change = (i: number, p: Partial<Pair>) =>
    onChange(pairs.map((v, j) => (i === j ? { ...v, ...p } : v)));
  const choice = (i: number, id: string) => {
    const pair = pairs[i];
    if (id === "+new") return setAdding(i);
    if (id === "+text") return change(i, { secret: null, bearer: false });
    change(i, {
      secret: id,
      value: "",
      bearer:
        pair.secret !== null
          ? pair.bearer
          : http && pair.name.trim().toLowerCase() === "authorization",
    });
  };
  return (
    <Field label={label} wrong={no?.field === field ? no.why : undefined}>
      {pairs.map(({ name, secret, value, bearer }, i) => {
        const title = name.trim() || "第 " + (i + 1) + " 个" + label;
        const invalid = no?.field === field + "." + name.trim();
        return (
          <div key={i} className="mcp-pair">
            <div className="pair">
              <input
                className="in mono"
                spellCheck={false}
                aria-label={`第 ${i + 1} 个${label}的名字`}
                aria-invalid={invalid}
                value={name}
                disabled={busy}
                placeholder={http ? "Authorization" : "API_TOKEN"}
                onChange={(e) => {
                  const next = e.target.value;
                  change(i, {
                    name: next,
                    ...(http &&
                      secret === "" && {
                        bearer: next.trim().toLowerCase() === "authorization",
                      }),
                  });
                }}
              />
              {secret === null ? (
                <input
                  className="in"
                  aria-label={title + "的内容"}
                  aria-invalid={invalid}
                  disabled={busy}
                  value={value}
                  placeholder="内容"
                  spellCheck={false}
                  onChange={(e) => change(i, { value: e.target.value })}
                />
              ) : (
                <select
                  className="pick"
                  value={secret}
                  aria-label={title + "用哪个密钥"}
                  aria-invalid={invalid}
                  disabled={busy}
                  onChange={(e) => choice(i, e.target.value)}
                >
                  <option value="">选一个密钥</option>
                  {secret && ![...keys, ...drafts].includes(secret) && (
                    <option value={secret}>
                      {named(secret)}（
                      {list && !failure ? "还没填" : "还没读到"}）
                    </option>
                  )}
                  {keys.map((id) => (
                    <option key={id} value={id}>
                      密钥 {named(id)}
                    </option>
                  ))}
                  {drafts.map((id) => (
                    <option key={id} value={id} disabled>
                      {named(id)}（还没发布）
                    </option>
                  ))}
                  {can("secret.set") === "ready" && (
                    <option value="+new" disabled={!canChange}>
                      填一个新密钥…
                    </option>
                  )}
                  <option value="+text">不是密钥，直接写内容</option>
                </select>
              )}
              <Button
                kind="txt"
                icon="close"
                aria-label={"去掉" + title}
                disabled={busy}
                onClick={() => onChange(pairs.filter((_, j) => i !== j))}
              />
            </div>
            {invalid && (
              <p role="alert" className="mark">
                {no.why}
              </p>
            )}
            {secret === null ? (
              <TextButton disabled={busy} onClick={() => choice(i, "")}>
                改用密钥
              </TextButton>
            ) : (
              <div className="line small wrap">
                {http && (
                  <Check
                    checked={bearer}
                    disabled={busy}
                    onChange={() => change(i, { bearer: !bearer })}
                  >
                    密钥前面加 Bearer
                  </Check>
                )}
                {secret && can("secret.set") === "ready" && (
                  <TextButton
                    disabled={!canChange}
                    onClick={() =>
                      void action.change(
                        () => action.run("secret.set", { id: secret }),
                        "填好了。检查下方有没有待发布的密钥。",
                      )
                    }
                  >
                    {keys.includes(secret) ? "换新值…" : "填写密钥…"}
                  </TextButton>
                )}
              </div>
            )}
          </div>
        );
      })}
      <TextButton
        disabled={busy}
        className="line"
        onClick={() =>
          onChange([
            ...pairs,
            { name: "", secret: "", value: "", bearer: false },
          ])
        }
      >
        <Icon name="plus" />
        加一个{label}
      </TextButton>
      {!!failure && (
        <Reused>
          <ErrorNotice error={failure} retry={reload} />
        </Reused>
      )}
      {list?.paused && (
        <a className="link" href={to("settings", "computers")}>
          密钥暂时不能改，去核对电脑名单
        </a>
      )}
      {action.result && (
        <Reused>
          <Outcome of={action} />
        </Reused>
      )}
      {!!list?.drafts.length && (
        <p className="mid">
          {list.drafts.map(named).join("、")}{" "}
          填好了，还没发布。发布会把这些密钥一起加密推到私有仓库。
          <Can method="secret.publish">
            <TextButton
              disabled={!canChange}
              onClick={() =>
                void action.change(
                  () => action.run("secret.publish"),
                  "发布好了，别的电脑同步后也能用。",
                )
              }
            >
              发布
            </TextButton>
          </Can>
        </p>
      )}
      {adding !== null && (
        <NewKey
          close={() => setAdding(null)}
          taken={[...keys, ...drafts]}
          disabled={!canChange}
          onDone={(id) => {
            setAdding(null);
            choice(adding, id);
          }}
        />
      )}
    </Field>
  );
}
function NewKey({
  taken,
  disabled,
  onDone,
  close,
}: {
  taken: string[];
  disabled: boolean;
  onDone: (id: string) => void;
  close: () => void;
}) {
  const [id, setId] = useState("");
  const { refresh } = useRefresh();
  const action = useChange(refresh, taken);
  useDraft(!!id, "新密钥的名字");
  const problem = taken.includes(id)
    ? "已经有这个名字，直接在列表里选。"
    : id && !validId(id)
      ? "用小写字母开头，只用小写字母、数字和短横线，最多 64 个字。"
      : "";
  return (
    <Modal
      title="填一个新密钥"
      onCancel={() => {
        if (!action.busy) close();
      }}
      actions={
        <>
          <Button kind="txt" disabled={action.busy} onClick={close}>
            取消
          </Button>
          <Button
            kind="pri"
            disabled={disabled || !id || !!problem || action.busy}
            onClick={async () => {
              const result = await action.change(
                () => action.run("secret.set", { id }),
                "已填写",
              );
              if (result?.status === "done") onDone(id);
            }}
          >
            下一步
          </Button>
        </>
      }
    >
      <Field label="名字" wrong={problem}>
        <input
          data-autofocus
          className="in mono"
          aria-label="新密钥的名字"
          disabled={action.busy}
          autoComplete="off"
          value={id}
          onChange={(e) => setId(e.target.value.trim())}
        />
      </Field>
      <p className="mid">
        只填名字。密钥在下一步的安全窗口里输入，不经过页面。填好以后先存在这台电脑，要同步再单独确认发布。
      </p>
      <Reused>
        <Outcome of={action} />
      </Reused>
    </Modal>
  );
}
