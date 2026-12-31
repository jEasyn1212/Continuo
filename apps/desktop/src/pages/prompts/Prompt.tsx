import { useState } from "react";
import { ErrorNotice, oneLine, ServiceError, visible } from "../../common";
import { useEntry, type Item } from "../../data";
import {
  Bones,
  Empty,
  Head,
  More,
  Prose,
  Reused,
  useToast,
} from "../../design";
import { useText } from "../../library/Editor";
import { join, split } from "../../library/words";
import {
  charCount,
  Choose,
  EditorBar,
  Encrypt,
  Remove,
  Rename,
  titleIn,
  useEditing,
  useView,
  ViewSwitch,
  Who,
  withTitle,
  type After,
} from "../entry";
import { READ_ONLY } from ".";

/** 一条提示词：看、写、保存、给谁用，和「⋯」里不常用的。 */
export function Prompt({
  row,
  editable,
  first,
  onRenamed,
  onEncrypted,
  onRemoved,
}: {
  row: Item;
  editable: boolean;
  /** 打开时先说的：刚新建、刚改名。 */
  first: After | null;
  onRenamed: (after: After, id: string) => void;
  onEncrypted: (after: After) => void;
  onRemoved: (what: string) => void;
}) {
  const { id } = row;
  const tell = useToast();
  const read = useEntry("note", id);
  const entry = read.data;
  const draft = useText(entry);
  const gone =
    read.error instanceof ServiceError && read.error.code === "not_found";
  const isText = typeof entry?.content === "string";
  const can = editable && isText;
  const [view, setView] = useView(can);
  const [box, setBox] = useState<"name" | "lock" | "remove" | null>(null);
  /** 开头的设置，一行一项的原文。 */
  const [raw, setRaw] = useState(false);
  const text = draft.base ? draft.text : (entry?.content ?? "");
  const { meta, body } = split(text);
  const title = titleIn(meta);
  const editing = useEditing({
    draft,
    edit: { kind: "note", id, content: draft.text },
    before: { content: draft.base?.content ?? "" },
    gone,
    label: `「${oneLine(row.title)}」`,
    problem: title?.trim() || !/^title:/m.test(meta) ? "" : "标题不能空着",
    first,
  });
  const { busy, dirty, torn } = editing;

  if (gone && !dirty)
    return (
      <Empty title="这一条已经不在库里了">
        可能在别处删掉或改名了。在左边选一条接着看。
      </Empty>
    );
  const writing = can && view === "write" && !torn;
  const shown = oneLine(title || row.title);
  const wait = dirty ? "（先保存）" : "…";
  return (
    <>
      <Head
        name={
          writing && title !== null ? (
            <input
              className="name"
              aria-label="标题"
              value={title}
              placeholder={id}
              disabled={busy}
              onChange={(event) =>
                draft.edit(
                  join(text, withTitle(meta, event.target.value), body),
                )
              }
            />
          ) : (
            shown
          )
        }
        end={
          <>
            {can && !torn && <ViewSwitch view={view} onChange={setView} />}
            <More
              items={[
                isText && {
                  text: "复制正文",
                  onSelect: () =>
                    void Promise.resolve(
                      navigator.clipboard?.writeText(body) ?? Promise.reject(),
                    ).then(
                      () => tell("正文复制好了"),
                      () => tell("复制不了，选中以后按 ⌘C"),
                    ),
                },
                can && {
                  text: raw && writing ? "收起开头的设置" : "改开头的设置",
                  onSelect: () => {
                    setRaw(!(raw && writing));
                    setView("write");
                  },
                },
                editable && {
                  text: `改英文名${wait}`,
                  disabled: dirty,
                  onSelect: () => setBox("name"),
                },
                editable && {
                  text: `加密${wait}`,
                  disabled: dirty,
                  onSelect: () => setBox("lock"),
                },
                editable && "-",
                editable && {
                  text: `删掉${wait}`,
                  disabled: dirty,
                  onSelect: () => setBox("remove"),
                },
              ]}
            />
          </>
        }
      >
        <Who
          row={row}
          locked={dirty}
          editable={editable}
          onSaved={editing.say}
        />
      </Head>
      {read.error !== undefined && !gone && (
        <div className="strip">
          <Reused>
            <ErrorNotice error={read.error} retry={read.reload} />
          </Reused>
        </div>
      )}
      {torn ? (
        <Choose draft={draft} />
      ) : (
        <>
          {writing && raw && (
            <label className="strip top">
              <span className="sub">开头的设置</span>
              <span className="grow">
                <textarea
                  className="area mono"
                  aria-label="开头的设置"
                  rows={Math.min(8, meta.split("\n").length + 1)}
                  value={meta}
                  disabled={busy}
                  spellCheck={false}
                  onChange={(event) =>
                    draft.edit(join(text, event.target.value, body))
                  }
                />
                <span className="sub small">
                  每行一项。title 是标题，description 说明什么时候该读它，paths
                  是只在哪些文件里用。
                </span>
              </span>
            </label>
          )}
          <div className="body scroll">
            {!entry ? (
              read.loading && (
                <div className="doc">
                  <Bones rows={6} cols />
                </div>
              )
            ) : !isText ? (
              <p className="doc mid">
                {entry.unavailable === "too_large"
                  ? "内容太长，这里不显示。"
                  : "这不是文字内容，这里不显示。"}
              </p>
            ) : writing ? (
              <textarea
                className="write"
                aria-label="正文"
                placeholder="写给 agent 看的，用大白话就行。"
                value={body}
                disabled={busy}
                spellCheck={false}
                onChange={(event) =>
                  draft.edit(join(text, meta, event.target.value))
                }
              />
            ) : (
              <div className="doc">
                {row.description && (
                  <p className="sub about">{oneLine(row.description)}</p>
                )}
                {body.trim() ? (
                  <Prose text={visible(body)} />
                ) : (
                  <p className="sub">正文还是空的。</p>
                )}
              </div>
            )}
          </div>
        </>
      )}
      <EditorBar
        editing={editing}
        idle={
          isText && (
            <span className="num">
              {charCount(body)} 字，英文名 <span className="mono">{id}</span>
              {editable
                ? view === "read" && "，按 ⌘E 开始写"
                : `。${READ_ONLY}`}
            </span>
          )
        }
      />
      {box === "name" && (
        <Rename row={row} onClose={() => setBox(null)} onDone={onRenamed} />
      )}
      {box === "lock" && (
        <Encrypt
          row={row}
          onClose={() => setBox(null)}
          onDone={(after) => {
            setBox(null);
            onEncrypted(after);
          }}
        />
      )}
      {box === "remove" && (
        <Remove
          row={row}
          onClose={() => setBox(null)}
          onDone={(after) => onRemoved(after.what)}
        />
      )}
    </>
  );
}
