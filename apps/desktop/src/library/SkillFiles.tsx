import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
} from "react";
import {
  call,
  ErrorNotice,
  Icon,
  MarkdownEditor,
  oneLine,
  Panel,
  ServiceError,
  useDraft,
  visible,
} from "../common";
import { Receipt, Unfinished, type Done } from "./acting";
import { useActing } from "../common/entry/acting";
import { Conflict } from "./Editor";
import { useText } from "../common/entry/text";
import { LiveImpact, impactLine } from "./Impact";
import { Proposal } from "./Proposal";
import { useImpact, useKept } from "../common/entry/reading";
import type { Entry, Written } from "../common/entry/types";

const HEAD = "SKILL.md";
/** Open instead of a file: one that is not in the library yet. */
const NEW = "+";
const isMarkdown = (path: string) => /\.(md|markdown)$/i.test(path);

/**
 * Everything a skill consists of. In a skill of one's own the files besides `SKILL.md`, which
 * has the editor above, are added, changed, renamed and removed here, one at a time.
 */
export function SkillFiles({
  entry,
  when,
  editable,
  reread,
  onDraft,
}: {
  entry: Entry;
  when: string;
  editable: boolean;
  reread: () => void;
  /** Whether something is typed here that is not saved. */
  onDraft: (dirty: boolean) => void;
}) {
  const mine = editable && !entry.vendor;
  const files = entry.files ?? [];
  const [open, setOpen] = useState<string | null>(null);
  const [done, setDone] = useState<Done | null>(null);
  const [dirty, setDirty] = useState(false);
  const add = useRef<HTMLButtonElement>(null);
  // Asks about what is typed here only: the editor above stays on screen.
  const leave = useRef<() => Promise<boolean>>(async () => true);
  async function show(next: string | null) {
    if (!(await leave.current())) return;
    setDone(null);
    setOpen(next);
  }
  function draft(now: boolean) {
    setDirty(now);
    if (now) setDone(null);
    onDraft(now);
  }
  // Removed or renamed somewhere else meanwhile: what is typed stays on screen.
  const lost =
    dirty &&
    open !== null &&
    open !== NEW &&
    !files.some((f) => f.path === open);
  const rows = lost
    ? [...files.map((f) => f.path), open]
    : files.map((f) => f.path);
  const editor = (path: string | null) => (
    <FileEditor
      entry={entry}
      path={path}
      when={when}
      reread={reread}
      leave={leave}
      onDraft={draft}
      onClose={() => {
        setOpen(null);
        if (path === null) add.current?.focus();
      }}
      onDone={(receipt, next) => {
        setDone(receipt);
        setOpen(next);
      }}
    />
  );
  return (
    <Panel
      title="技能里的文件"
      aside={
        mine && (
          <button
            ref={add}
            type="button"
            aria-expanded={open === NEW}
            onClick={() => open !== NEW && void show(NEW)}
          >
            <Icon name="plus" size={14} />
            新增文件
          </button>
        )
      }
    >
      <p className="muted">
        {mine
          ? "技能除了说明，还可以带脚本和参考资料。agent 会照技能说明（SKILL.md）里写的去用它们，所以加了文件，要在说明里写上什么时候用。"
          : entry.vendor
            ? "第三方技能要和来源一致，这些文件只能看。"
            : "网页没有开启保存和本机配置权限，这些文件只能看。"}
      </p>
      {done && <Receipt done={done} onClose={() => setDone(null)} />}
      {open === NEW && <div className="inset">{editor(null)}</div>}
      <ul className="rows library-files" aria-label="技能里的文件">
        {rows.map((path) => {
          const here = path === open;
          const words = here ? "收起" : mine ? "打开" : "看内容";
          return (
            <li key={path}>
              <code>{oneLine(path)}</code>
              <span className="library-row-end">
                {files.some((f) => f.path === path && f.executable) && (
                  <span className="tag warn">可执行</span>
                )}
                {mine && path === HEAD ? (
                  <small>在上面改</small>
                ) : (
                  <button
                    type="button"
                    aria-expanded={here}
                    aria-label={`${words === "看内容" ? "看" : words} ${path}`}
                    onClick={() => void show(here ? null : path)}
                  >
                    {words}
                  </button>
                )}
              </span>
              {here && (
                <div className="library-wide">
                  {mine ? (
                    editor(path)
                  ) : (
                    <FileText id={entry.id} path={path} when={when} />
                  )}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </Panel>
  );
}

function useFile(id: string, path: string | null, when: string) {
  return useKept<Entry>(path && `file ${id}/${path}`, when, () =>
    call<Entry>("library.read", { kind: "skill", id, path }),
  );
}

function FileText({
  id,
  path,
  when,
}: {
  id: string;
  path: string;
  when: string;
}) {
  const read = useFile(id, path, when);
  if (read.error !== undefined)
    return <ErrorNotice error={read.error} retry={read.reload} />;
  if (!read.data) return <p role="status">正在读取…</p>;
  if (read.data.content === null)
    return <p className="muted">这不是文字，或者太长，这里不显示。</p>;
  return (
    <pre className="library-source" tabIndex={0}>
      {visible(read.data.content)}
    </pre>
  );
}

/** One file: its name, its text and whether it can be run are saved together. */
function FileEditor({
  entry,
  path,
  when,
  reread,
  leave,
  onDraft,
  onClose,
  onDone,
}: {
  /** The skill as it is in the library now. */
  entry: Entry;
  /** `null`: a new one. */
  path: string | null;
  when: string;
  reread: () => void;
  leave: MutableRefObject<() => Promise<boolean>>;
  onDraft: (dirty: boolean) => void;
  onClose: () => void;
  /** `next`: the file to show now; `null` when it is gone. */
  onDone: (done: Done, next: string | null) => void;
}) {
  const { id } = entry;
  const title = oneLine(entry.title);
  const read = useFile(id, path, when);
  const blank = useMemo(() => ({ ...entry, content: "" }), [entry]);
  const draft = useText(path === null ? blank : read.data);
  const { base, text, theirs } = draft;
  const [name, setName] = useState(path ?? "");
  /** What was chosen; `undefined` as long as it stays as it is in the library. */
  const [run, setRun] = useState<boolean>();
  const [removing, setRemoving] = useState(false);
  const hint = useId();

  const was = !!base?.files?.find((f) => f.path === path)?.executable;
  const executable = run ?? was;
  const wanted = name.trim().normalize("NFC");
  const moved = wanted !== (path ?? "");
  const dirty = draft.dirty || moved || executable !== was;
  const acting = useActing(reread, [dirty, theirs?.version, entry.files]);
  const gone =
    read.error instanceof ServiceError && read.error.code === "not_found";
  const problem = !wanted
    ? "先写上文件名。"
    : moved && entry.files?.some((f) => f.path === wanted)
      ? path === null
        ? "技能里已经有这个文件了。要改它，在下面打开；要另加一个，换个名字。"
        : "技能里已经有这个文件了，换个名字。"
      : "";
  const ask = useDraft(
    dirty,
    path === null ? `「${title}」的新文件` : `「${title}」的 ${oneLine(path)}`,
  );
  useEffect(() => {
    leave.current = ask;
    return () => {
      leave.current = async () => true;
    };
  }, [leave, ask]);
  const tell = useRef(onDraft);
  tell.current = onDraft;
  useEffect(() => {
    tell.current(dirty);
    return () => tell.current(false);
  }, [dirty]);

  const edit =
    dirty && base && !theirs && !gone && !problem
      ? {
          kind: "skill",
          id,
          path: wanted,
          ...(path !== null && moved && { from: path }),
          content: text,
          ...(executable !== was && { executable }),
          expected: base.version,
        }
      : null;
  const impact = useImpact(edit && { action: "write", ...edit }, when, 500);
  const ready = impact.fresh && !acting.busy && !impact.data?.unchanged;
  const refused =
    impact.error instanceof ServiceError &&
    impact.error.details.reason === "skill_file"
      ? `${impact.error.message}。${String(impact.error.details.next)}。`
      : "";
  /** What has to be put right before anything can be worked out. */
  const wrong = dirty && !theirs && !gone && wanted ? problem || refused : "";

  async function save() {
    if (!ready || !edit || !impact.data) return;
    const preview = impact.data;
    const outcome = await acting.run<Written>("library.write", {
      ...edit,
      plan: preview.plan,
    });
    if (outcome.status !== "done") return;
    draft.saved(outcome.data.version, {
      files: base?.files?.map((f) =>
        f.path === path ? { ...f, executable } : f,
      ),
    });
    setRun(undefined);
    onDone(
      {
        what:
          path === null
            ? `${wanted} 加进「${title}」了`
            : moved
              ? `${path} 改名为 ${wanted} 了`
              : `${wanted} 改好了`,
        written: outcome.data,
        preview,
      },
      wanted,
    );
  }
  async function giveUp() {
    if (!(await ask())) return;
    if (path === null || gone) return onClose();
    draft.reset();
    setName(path);
    setRun(undefined);
  }

  if (path !== null && removing)
    return (
      <Proposal
        edit={{
          action: "delete",
          kind: "skill",
          id,
          path,
          expected: entry.version,
        }}
        when={when}
        acting={acting}
        confirm={`删除 ${oneLine(path)}`}
        danger
        onCancel={() => {
          setRemoving(false);
          acting.clear();
        }}
        onConfirm={async (preview) => {
          const outcome = await acting.run<Written>("library.delete", {
            kind: "skill",
            id,
            path,
            expected: entry.version,
            plan: preview.plan,
          });
          if (outcome.status === "done")
            onDone(
              {
                what: `${oneLine(path)} 已经从「${title}」里删掉`,
                written: outcome.data,
                preview,
              },
              null,
            );
        }}
      >
        <p>
          <strong>
            从技能「{title}」里删掉 {oneLine(path)}，技能的其他内容不动。
          </strong>
        </p>
        <p className="muted">
          技能说明和 MCP
          连接里提到它的地方不会跟着改，记得一起改。以前的内容还留在 Git
          历史里，这里没有恢复的入口。
        </p>
      </Proposal>
    );
  const remove = (
    <button type="button" className="danger" onClick={() => setRemoving(true)}>
      删除这个文件
    </button>
  );
  if (path !== null && !base)
    return read.error !== undefined ? (
      <ErrorNotice error={read.error} retry={read.reload} />
    ) : !read.data ? (
      <p role="status">正在读取…</p>
    ) : (
      <div className="library-editor">
        <p className="muted">
          {read.data.unavailable === "too_large"
            ? "这个文件太大，这里不显示，也不能改，只能删掉。"
            : "这不是文字文件，这里不显示，也不能改，只能删掉。"}
          要换内容，请直接改知识库文件夹里的这个文件。
        </p>
        <div className="actions">{remove}</div>
      </div>
    );
  const label = path === null ? "新文件的内容" : `${path} 的内容`;
  return (
    <div
      className="library-editor"
      onKeyDown={(event) => {
        if (!(event.metaKey || event.ctrlKey) || event.key !== "s") return;
        event.preventDefault();
        event.stopPropagation();
        void save();
      }}
    >
      <label className="library-field">
        <span>文件名</span>
        <input
          aria-label="文件名"
          aria-describedby={hint}
          aria-invalid={!!wrong}
          value={name}
          disabled={acting.busy}
          autoFocus={path === null}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          placeholder="scripts/run.sh"
          onChange={(event) => setName(event.target.value)}
        />
        <small id={hint}>
          要放进文件夹，就连文件夹一起写，例如 scripts/run.sh。
        </small>
      </label>
      {wrong && (
        <p className="warn-text" role="alert">
          {wrong}
        </p>
      )}
      {path !== null && moved && (
        <p className="muted">
          技能说明和 MCP 连接里写着旧名字的地方不会跟着改，记得一起改。
        </p>
      )}
      {isMarkdown(wanted || (path ?? "")) ? (
        <MarkdownEditor
          label={label}
          value={text}
          disabled={acting.busy}
          onChange={draft.edit}
        />
      ) : (
        <div className="editor">
          <textarea
            aria-label={label}
            className="library-code"
            value={text}
            disabled={acting.busy}
            spellCheck={false}
            rows={12}
            onChange={(event) => draft.edit(event.target.value)}
          />
        </div>
      )}
      <label className="library-check">
        <input
          type="checkbox"
          checked={executable}
          disabled={acting.busy}
          onChange={(event) => setRun(event.target.checked)}
        />
        <span>
          可执行
          <small>
            要 agent
            直接运行的脚本才勾。参考资料、模板这些只是给它读的，不用勾。
          </small>
        </span>
      </label>
      {gone && (
        <div className="notice error" role="alert">
          <strong>这个文件已经在别处删掉或改名了</strong>
          <p>
            你写的内容还在上面，但不能存回去。需要的话先复制出来，再新增一个文件。
          </p>
        </div>
      )}
      {theirs && !gone && (
        <Conflict
          what="这个文件"
          mine={text}
          theirs={theirs.content ?? ""}
          onMine={draft.keepMine}
          onTheirs={draft.reset}
        />
      )}
      <Unfinished acting={acting} />
      {edit && !refused && (
        <section className="library-live" aria-label="保存后的影响">
          <h3>保存后的影响</h3>
          <LiveImpact impact={impact} />
        </section>
      )}
      {dirty ? (
        <div className="library-bar">
          <span role="status">
            {acting.busy
              ? "正在保存…"
              : gone
                ? "不能保存：这个文件已经不在库里了"
                : theirs
                  ? "先在上面选好留哪一份"
                  : problem || wrong
                    ? wrong
                      ? "还没填好，现在不能保存"
                      : problem
                    : impact.error
                      ? "影响算不出来，现在不能保存"
                      : !impact.fresh
                        ? "还没保存 · 正在算影响，算好就能保存"
                        : impact.data?.unchanged
                          ? "和现在一样，没有要存的"
                          : `还没保存 · ${impactLine(impact.data!)}`}
          </span>
          <button
            type="button"
            disabled={acting.busy}
            onClick={() => void giveUp()}
          >
            {path === null ? "不加了" : "放弃修改"}
          </button>
          <button
            type="button"
            className="primary"
            disabled={!ready}
            onClick={() => void save()}
          >
            保存
          </button>
        </div>
      ) : (
        <div className="actions">
          {path === null ? (
            <button type="button" onClick={onClose}>
              取消
            </button>
          ) : (
            remove
          )}
        </div>
      )}
    </div>
  );
}
