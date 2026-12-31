import { useState } from "react";
import {
  byWaiting,
  diffLines,
  isMove,
  isSameText,
  KeptPackages,
  Said,
  separable,
  ServiceError,
  useItemName,
  Versions,
  visible,
  within,
  type LocalOutcome,
} from "../../common";
import { isFollowing, useConfigName, useHeld, useTodos } from "../../data";
import {
  Button,
  Check,
  Choice,
  Diff,
  Facts,
  Fold,
  PathText,
  Reused,
  TextButton,
} from "../../design";
import { to } from "../../shell/route";
import {
  CHANGES,
  mayBeRead,
  readHeld,
  reasonText,
  UNAVAILABLE,
  type Decision,
  type FileChange,
  type Held,
} from "../../common/sync/model";
import { Actions, Body, type Item, useDesk } from "./desk";

const stamp = (h: Held) =>
  JSON.stringify([h.base, h.candidate, h.commits, h.class, h.version]);
const layout = (h: Held) => h.reasons.some((r) => r.reason === "layout");
const unread = (h: Held) => h.reasons.some((r) => r.reason === "unreadable");
const edited = (h: Held) => h.reasons.some((r) => r.reason === "hand_edit");
const stuck = (h: Held) => h.reasons.some((r) => r.reason === "own" && r.stuck);
const entry = (h: Held) =>
  to(
    h.key.slot === "skill"
      ? "skills"
      : h.key.slot === "mcp"
        ? "connections"
        : "prompts",
    h.key.id,
  );

function consequence(h: Held) {
  const stays = !!h.kept_packages?.length;
  if (unread(h)) return "新版读不出来，先改好库里这一条。本机的文件不动。";
  if (edited(h)) return "先处理本机的手工改动，才能换成新的。";
  if (stuck(h)) return "现在还不能换。按下面的提示处理后，再同步一次。";
  if (h.class === "pause")
    return "现在判断不了影响，先不写，等有了新版本再看。";
  if (isMove(h))
    return `会写到新位置，${isSameText(h) ? "内容没变" : "内容也变了"}。${stays ? "原文件夹留着。" : "原来那里的会移除。"}`;
  if (h.candidate === null)
    return (
      (stays
        ? "不再给这份配置用，整个文件夹留在本机。"
        : "会从这份配置里拿掉。") + (layout(h) ? "库里还有。" : "")
    );
  if (h.reasons.some((r) => r.reason === "own"))
    return "先备份 agent 自己的那份，再换成库里的。";
  if (
    h.reasons.some((r) => r.reason === "order") &&
    h.changes?.every((f) => !f.path.startsWith("notes/"))
  )
    return "同一个文件里的几篇文字要换顺序，内容没变。";
  return h.base === null
    ? "会在本机加上这一条。"
    : "决定以前，这里继续用原来的。";
}

function Marked({ a, b }: { a: string; b: string }) {
  let start = 0,
    end = 0;
  while (start < a.length && a[start] === b[start]) start++;
  while (
    end < Math.min(a.length, b.length) - start &&
    a.at(-end - 1) === b.at(-end - 1)
  )
    end++;
  return (
    <span className="mono">
      {a.slice(0, start)}
      <b className="todo-diff">{a.slice(start, a.length - end)}</b>
      {a.slice(a.length - end)}
    </span>
  );
}
function FileDiff({
  file,
  connection,
}: {
  file: FileChange;
  connection: boolean;
}) {
  const diff = file.diff && visible(file.diff);
  const lines = connection && diff ? diffLines(diff) : [];
  const removed = lines.filter((l) => l.kind === "removed"),
    added = lines.filter((l) => l.kind === "added");
  const pair = added.length === 1 && removed.length === 1;
  const a = removed[0]?.line.slice(1),
    b = added[0]?.line.slice(1);
  const shown = diff && <Diff diff={diff} code />;
  return (
    <section className="todo-stack">
      <p className="small sub">
        {CHANGES[file.change]} <PathText path={file.path} />
      </p>
      {pair ? (
        <>
          <Facts
            items={[
              ["现在", <Marked a={a} b={b} />],
              ["换成", <Marked a={b} b={a} />],
            ]}
          />
          <Fold title="看上下文">{shown}</Fold>
        </>
      ) : (
        shown
      )}
      {file.unavailable ? (
        <p>{UNAVAILABLE[file.unavailable]}</p>
      ) : (
        !diff && <p>这里看不到这个文件的内容。</p>
      )}
    </section>
  );
}
function Details({ rows, paths }: { rows: Held[]; paths?: string[] }) {
  const unique = <T,>(list: T[]) => [
    ...new Map(list.map((r) => [JSON.stringify(r), r])).values(),
  ];
  const effects = unique(rows.flatMap((r) => r.effects));
  const reasons = [
    ...new Set(
      rows.flatMap((h) =>
        h.reasons
          .filter(
            (r) =>
              !(h.kept_packages?.length && r.kind === "deletion") &&
              !(
                r.reason === "effect" &&
                r.kind === "mcp_connection" &&
                effects.some((e) => e.kind === r.kind)
              ) &&
              r.reason !== "unreadable",
          )
          .map((r) =>
            r.reason === "layout" || r.kind === "layout_change"
              ? "配置的位置或内容变了。"
              : r.reason === "not_granted"
                ? "还没允许这条连接用密钥。"
                : reasonText(r),
          ),
      ),
    ),
  ];
  const script = (p: string) =>
    paths?.includes(p) || /\.(sh|py|[cm]?js|ts|rb|exe|command)$/.test(p);
  // 库里还有的，只是不再给这份配置：库里一个文件都不删，不照「删除」列出来。
  const shown = rows.filter((h) => !(layout(h) && h.candidate === null));
  const files = unique(shown.flatMap((h) => h.changes ?? [])).sort(
    (a, b) => Number(script(b.path)) - Number(script(a.path)),
  );
  const connection = rows.some((h) => h.key.slot === "mcp");
  const destination =
    effects.some((e) => e.kind === "secret_destination") ||
    rows.some((h) => h.reasons.some((r) => r.kind === "secret_destination"));
  return (
    <>
      <section className="block">
        {[...new Set(rows.map(consequence))].map((text) => (
          <p key={text}>{text}</p>
        ))}
        {mayBeRead(rows) && (
          <p className="mark">
            即使这里不写，也可能已有其他 agent 读到这些内容。
          </p>
        )}
        {connection && rows.some((h) => h.candidate !== null) && (
          <p>
            {destination
              ? "密钥的去处变了，还要单独允许。"
              : "如果密钥要交给新去处，还会单独问你。"}
          </p>
        )}
        {rows.some((h) => h.kept_packages?.length) && (
          <Reused>
            <KeptPackages items={rows.flatMap((h) => h.kept_packages ?? [])} />
          </Reused>
        )}
        {rows.filter(unread).map((h) => (
          <Reused key={h.item}>
            <Versions
              kind={h.key.slot === "skill" ? "skill" : "note"}
              id={h.key.id}
              broken={h.broken}
              kept={h.kept}
            />
          </Reused>
        ))}
      </section>
      {files.length > 0 ? (
        <section className="block">
          {files.map((file, i) => (
            <FileDiff key={i} file={file} connection={connection} />
          ))}
        </section>
      ) : (
        shown.some((h) => !isSameText(h)) && (
          <p className="mid">这里看不到改了哪些字。请先打开库里的内容核对。</p>
        )
      )}
      {(reasons.length > 0 || effects.length > 0) && (
        <section className="block">
          <h2>具体影响</h2>
          {reasons.map((text) => (
            <p key={text}>{text}</p>
          ))}
          {effects.map((e, i) => {
            const suffix = e.path ?? e.entry;
            const sub =
              e.path && e.entry && e.path.startsWith(`${e.entry}/`)
                ? e.path.slice(e.entry.length + 1)
                : "";
            const shown =
              !suffix ||
              e.detail.includes(suffix) ||
              (sub !== "" && e.detail.includes(sub)) ||
              (!!e.entry && !e.path && e.detail.includes(`「${e.entry}」`));
            return (
              <p key={i}>
                <Said text={e.detail} />
                {!shown && suffix && (
                  <>
                    {" "}
                    <PathText path={suffix} />
                  </>
                )}
              </p>
            );
          })}
        </section>
      )}
    </>
  );
}
interface Decided {
  applied?: unknown[];
  with?: string[];
}
export function Decide({ item }: { item: Item<"change"> }) {
  const { rows, change: code, about } = item;
  const config = useConfigName(),
    label = useItemName();
  const { busy, change } = useDesk();
  const { data: list } = useHeld();
  const { items } = useTodos();
  const [single, setSingle] = useState(rows[0]);
  const [apart, setApart] = useState(false),
    [selected, pick] = useState<string[]>([]);
  const group =
    code &&
    within(
      code,
      rows.map((h) => h.item),
    );
  const groups = group ? separable(group) : [];
  const chosen = group
    ? group.items.filter((i) => !apart || selected.includes(i.item))
    : [single];
  const ids = chosen.map((i) => i.item);
  const current = group ? rows.filter((h) => ids.includes(h.item)) : [single];
  const available = byWaiting(list?.held, list?.code_changes).decide;
  const along = [
    ...new Set(
      current.flatMap(
        (r) =>
          r.with ??
          (!group && layout(r)
            ? available
                .filter((h) => layout(h) && r.key.target === h.key.target)
                .map((h) => h.item)
            : []),
      ),
    ),
  ].filter((i) => !ids.includes(i));
  const display = (i: string) => {
    const { name, target } = label(i);
    return target ? `${name} · ${config(target)}` : name;
  };
  const subject = group
    ? rows
    : [single, ...available.filter((h) => along.includes(h.item))];
  const changed = subject.filter((h) => !isFollowing(h));
  const following = changed.length ? subject.filter(isFollowing) : [];
  const primary = changed.length ? changed : subject;
  const followKeys = new Set(following.map((h) => h.item));
  const followEffects = [
    ...new Map(
      following.flatMap((r) => r.effects).map((e) => [JSON.stringify(e), e]),
    ).values(),
  ];
  const blocked = [
    ...current,
    ...available.filter((h) => along.includes(h.item)),
  ].some((h) => h.class === "pause" || unread(h) || stuck(h) || edited(h));
  const decide = (decision: Decision) =>
    change.change(
      async (): Promise<LocalOutcome<Decided | null>> => {
        if (!chosen.length) return { status: "cancelled" };
        if (!group && !single.version) {
          try {
            const latest = (await readHeld()).held.find(
              (h) => h.item === single.item,
            );
            if (!latest || stamp(latest) !== stamp(single))
              return { status: "stale" };
          } catch (error) {
            return { status: "failed", error };
          }
        }
        const result = await change.run<Decided | null>(
          "sync.decide",
          group
            ? {
                items: chosen.map(({ item, version }) => ({ item, version })),
                decision,
              }
            : {
                item: single.item,
                decision,
                ...(single.version && { version: single.version }),
              },
        );
        if (
          group &&
          result.status === "failed" &&
          result.error instanceof ServiceError &&
          [result.error.details.items, result.error.details.missing].some(
            Array.isArray,
          )
        )
          return { status: "stale" };
        return result;
      },
      (done) => {
        if (decision === "defer")
          return "先放着，本机不动。这件事还会留在这里。";
        if (decision === "revoke")
          return "这次不换，本机不动。想重选时，在同步记录里重新决定。";
        const withOthers = done?.with?.length
          ? `一起换的还有 ${done.with.map(display).join("、")}。`
          : "";
        const rest = group
          ? group.items.length - chosen.length - (done?.with?.length ?? 0)
          : 0;
        return (
          (group
            ? "已同意换成新代码。"
            : done?.applied?.length
              ? "已经写到本机，重开对话后生效。"
              : "已同意，本机文件不用改。") +
          withOthers +
          (rest > 0 ? `还有 ${rest} 项继续用旧代码，等你决定。` : "")
        );
      },
    );
  const edit = items.find(
    (t) =>
      t.kind === "edited" &&
      current.some(
        (h) =>
          t.configs.includes(h.key.target) &&
          t.region.candidates?.some((c) => c.id === h.key.id),
      ),
  );
  const disabled = busy || !chosen.length;
  return (
    <>
      <Body>
        {!group && rows.length > 1 && (
          <section className="block">
            <h2>一份一份确认</h2>
            {rows.map((h) => (
              <Choice
                key={h.item}
                name="config"
                checked={h === single || h.item === single.item}
                title={display(h.item)}
                disabled={busy}
                onChange={() => setSingle(h)}
              />
            ))}
          </section>
        )}
        {group && (
          <section className="block">
            {following.length > 0 ? (
              <>
                {primary.length > 1 && (
                  <>
                    <h2>涉及 {primary.length} 项改动</h2>
                    {group.items
                      .filter((i) => !followKeys.has(i.item))
                      .map((i) => (
                        <p key={i.item}>
                          {display(i.item)}
                          {i.more && "，还有别的改动"}
                        </p>
                      ))}
                  </>
                )}
                <Fold
                  title={
                    item.follow ??
                    `另有 ${following.length} 项也从库里取代码，会一起换`
                  }
                >
                  {group.items
                    .filter((i) => followKeys.has(i.item))
                    .map((i) => (
                      <p key={i.item}>
                        {display(i.item)}
                        {i.more && "，还有别的改动"}
                      </p>
                    ))}
                  {followEffects.map((e, i) => (
                    <p key={i} className="sub small">
                      <Said text={e.detail} />
                    </p>
                  ))}
                  <div className="todo-links">
                    {[
                      ...new Map(following.map((h) => [entry(h), h])).entries(),
                    ].map(([href, h]) => (
                      <a key={href} className="link" href={href}>
                        打开 {label(h.item).name}
                      </a>
                    ))}
                  </div>
                </Fold>
              </>
            ) : (
              <>
                <h2>同一处代码，影响 {group.items.length} 项</h2>
                {group.items.map((i) => (
                  <p key={i.item}>
                    {display(i.item)}
                    {i.more && "，还有别的改动"}
                  </p>
                ))}
              </>
            )}
            {code && code.items.length > group.items.length && (
              <p>还有其他配置先停着，不在这次决定里。</p>
            )}
            <Fold title={`涉及 ${group.files.total} 个文件`}>
              {group.files.paths.map((p) => (
                <p key={p}>
                  <PathText path={p} />
                </p>
              ))}
              {group.files.total > group.files.paths.length && (
                <p>只列出其中 {group.files.paths.length} 个。</p>
              )}
            </Fold>
          </section>
        )}
        <Details rows={primary} paths={group?.files.paths} />
        <div className="todo-links">
          {[...new Map(primary.map((h) => [entry(h), h])).entries()].map(
            ([href, h]) => (
              <a key={href} className="link" href={href}>
                打开 {label(h.item).name}
              </a>
            ),
          )}
        </div>
        {edit && (
          <a className="link" href={to("todo", edit.id)}>
            先处理本机的改动
          </a>
        )}
        {groups.length > 1 && (
          <section className="block">
            <TextButton
              aria-expanded={apart}
              disabled={busy}
              onClick={() => setApart(!apart)}
            >
              {apart ? "还是一起决定" : "分开处理"}
            </TextButton>
            {apart && (
              <>
                <p>共用同一份代码的要一起选。没选的继续用旧代码。</p>
                <Check
                  checked={
                    !!selected.length && selected.length === group?.items.length
                  }
                  disabled={busy}
                  onChange={() =>
                    pick(
                      selected.length === group?.items.length
                        ? []
                        : groups.flat(),
                    )
                  }
                >
                  全选
                </Check>
                {groups.map((g) => {
                  const on = selected.includes(g[0]);
                  return (
                    <Check
                      key={g[0]}
                      checked={on}
                      disabled={busy}
                      onChange={() =>
                        pick(
                          on
                            ? selected.filter((i) => !g.includes(i))
                            : [...selected, ...g],
                        )
                      }
                    >
                      {g.map(display).join("、")}
                    </Check>
                  );
                })}
              </>
            )}
          </section>
        )}
        {!!along.length && (
          <p className="mark">
            {about === "remove"
              ? "拿掉它还会一起拿掉 "
              : "换成新的还会一起换掉 "}
            {along.map(display).join("、")}，因为它们写在同一处。
          </p>
        )}
      </Body>
      <Actions
        method="sync.decide"
        note={apart ? `已选 ${chosen.length} 项` : null}
      >
        <Button kind="txt" disabled={disabled} onClick={() => decide("revoke")}>
          {about === "remove"
            ? "留着"
            : about === "own"
              ? "留它的"
              : "不要这次改动"}
        </Button>
        <Button disabled={disabled} onClick={() => decide("defer")}>
          先放着
        </Button>
        {!blocked && (
          <Button
            kind="pri"
            icon={
              about === "connection" || about === "program"
                ? "finger"
                : undefined
            }
            disabled={disabled}
            onClick={() => decide("accept")}
          >
            {about === "remove"
              ? "拿掉"
              : about === "own"
                ? "换成这份"
                : "换成新的"}
          </Button>
        )}
      </Actions>
    </>
  );
}
