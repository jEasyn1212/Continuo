import {
  desktopAvailable,
  oneLine,
  outcomeUnknown,
  PathText,
  useLocalAction,
} from "../../common";
import { Button, Fold, Icon, Segmented } from "../../design";
import type { Pick } from "../../onboarding/progress";
import { useChange } from "../../onboarding/steps";
import type { Destination, Item } from "../../onboarding/types";
import {
  byItem,
  type Doubt,
  fieldsText,
  fieldText,
  insideOf,
  type Kept,
  plainOf,
} from "./model";
import { Recheck, saidOf, useMissing } from "./parts";

/** 认不出是不是密钥的，放在最上面，一处一处当场定。没说完不能收。 */
export function Doubts({
  doubts,
  busy,
  answer,
  drop,
  all,
  rest,
}: {
  doubts: Doubt[];
  busy: boolean;
  answer: (doubt: Doubt, to: "encrypted" | "plain") => void;
  /** 这条连接先不收。 */
  drop: (item: Item) => void;
  /** 能加密的都当成密钥。 */
  all: () => void;
  /** 这条连接里还没答的，都不是密钥。 */
  rest: (doubts: Doubt[]) => void;
}) {
  if (!doubts.length) return null;
  const open = doubts.filter((d) => d.answer === null).length;
  const yes = doubts.filter((d) => d.answer === "yes").length;
  const lockable = doubts.filter((d) => !d.plainOnly && d.answer === null);
  // 说成密钥也没地方放的几处，办法只说一次。
  const fixed = doubts.filter((d) => d.plainOnly).flatMap((d) => d.fields);
  const ways = ["环境变量", "请求头"].filter((way) =>
    fixed.some(
      (f) => (f.notice?.includes("请求头") ? "请求头" : "环境变量") === way,
    ),
  );
  return (
    <section
      id="start-doubts"
      className={open ? "first-ask" : "first-ask done"}
      aria-label="要你先说一下的"
    >
      <h2 className={open ? "mark" : undefined}>
        {open
          ? `有 ${open} 处认不出是不是密钥，先说一下`
          : `认不出的都说好了：${[yes && `${yes} 处当成密钥，加密收`, doubts.length - yes && `${doubts.length - yes} 处照原样收`].filter(Boolean).join("，")}`}
      </h2>
      <div className="line apart">
        <p className="mid grow">
          说成不是，它会原样写进仓库，能打开仓库的人都看得到。拿不准的，这条就先不收。
        </p>
        {lockable.length > 1 && (
          <Button disabled={busy} onClick={all}>
            能加密的 {lockable.length} 处都当密钥
          </Button>
        )}
      </div>
      <p className="sub small">
        {fixed.length > 0 && (
          <>
            {fixed.some((f) => /参数/.test(f.field)) && "参数"}
            {fixed.some((f) => /参数/.test(f.field)) &&
              fixed.some((f) => !/参数/.test(f.field)) &&
              "和网址这类地方"}
            {!fixed.some((f) => /参数/.test(f.field)) && "网址这类地方"}
            没法加密：真是密钥的话先别收，把它挪到
            {ways.join("或")}里再来。
          </>
        )}
        原文可能是密钥，所以不显示，照每条写的文件去对。
      </p>
      <ul>
        {byItem(doubts).map(({ item, doubts: mine }) => {
          const left = mine.filter((d) => d.answer === null);
          const at = item.sources[0].source;
          const inside = insideOf(at.locator);
          return (
            <li key={item.key} className="tight" aria-label={item.id}>
              <div className="line apart">
                <span className="grow wrap">
                  <span className="firm">{item.id}</span>{" "}
                  <span className="sub small">
                    在 <PathText path={at.path} />
                    {inside && ` 的 ${inside} 里`}
                  </span>
                </span>
                {left.length > 1 && (
                  <Button
                    kind="txt"
                    disabled={busy}
                    aria-label={`${item.id} 剩下的都不是密钥`}
                    onClick={() => rest(left)}
                  >
                    剩下的都不是
                  </Button>
                )}
                <Button
                  kind="txt"
                  disabled={busy}
                  aria-label={`${item.id} 这条不收`}
                  onClick={() => drop(item)}
                >
                  这条不收
                </Button>
              </div>
              <div className="line apart">
                {mine.map((doubt) => {
                  const names = fieldsText(doubt.fields);
                  return (
                    <span key={doubt.key} className="line">
                      <span className="wrap">{names}</span>
                      <Segmented
                        label={`${item.id} 的${names}是密钥吗`}
                        value={doubt.answer}
                        disabled={busy}
                        options={
                          doubt.plainOnly
                            ? [{ id: "no" as const, text: "不是密钥" }]
                            : [
                                { id: "yes" as const, text: "是密钥" },
                                { id: "no" as const, text: "不是" },
                              ]
                        }
                        onChange={(to) =>
                          answer(doubt, to === "yes" ? "encrypted" : "plain")
                        }
                      />
                    </span>
                  );
                })}
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

const TO: Record<Destination, string> = {
  encrypted: "加密后同步",
  local_only: "只留这台电脑",
  discard: "不要",
  plain: "不是密钥，照原样写进仓库",
};
const MEANS: Record<string, string> = {
  encrypted: "加密后放进私有仓库，别的电脑也能用",
  local_only: "不进仓库。每台电脑都要重新填",
  discard: "连接照收，密钥以后自己填",
};

/** 勾上的连接里的密钥：先给一个一起的去处，要分开的再一个一个选。 */
export function Secrets({
  kept,
  plain,
  remote,
  busy,
  sendAll,
  set,
}: {
  kept: Kept[];
  plain: ReturnType<typeof plainOf>;
  /** 连着私有仓库。 */
  remote: boolean;
  busy: boolean;
  sendAll: (to: Destination) => void;
  set: (item: Item, patch: Partial<Pick>, secret: string) => void;
}) {
  if (!kept.length && !plain.length) return null;
  const where = new Set(kept.map((k) => k.to));
  const same = where.size === 1 ? [...where][0] : null;
  const offered = (["encrypted", "local_only", "discard"] as const).filter(
    (to) => kept.some((k) => k.secret.options.includes(to)),
  );
  return (
    <section className="block" aria-label="密钥怎么处理">
      {kept.length > 0 && (
        <>
          <h2>{kept.length} 个密钥怎么处理</h2>
          <div className="line apart">
            {offered.length > 1 && (
              <Segmented
                label="密钥怎么处理"
                value={same}
                disabled={busy}
                options={offered.map((id) => ({ id, text: TO[id] }))}
                onChange={sendAll}
              />
            )}
            <span className="sub grow">
              {!same
                ? "有几个去处不一样，看下面。点一下就都改成同一个"
                : !remote && same !== "discard"
                  ? "没连私有仓库，密钥现在还收不进来，看下面"
                  : MEANS[same]}
            </span>
          </div>
          {(kept.length > 1 || kept[0].secret.uncertain) && (
            <Fold title={`一个一个选，一共 ${kept.length} 个`} open={!same}>
              <ul className="rows">
                {kept.map(({ item, secret, to }) => (
                  <li key={`${item.key}/${secret.key}`}>
                    <span className="mono secret clip" title={item.id}>
                      {item.id}
                    </span>
                    <span className="sub grow wrap">
                      {fieldText(secret.field)}
                    </span>
                    <select
                      className="pick auto"
                      value={to}
                      disabled={busy}
                      aria-label={`${item.id} 的密钥 ${secret.field}`}
                      onChange={(event) =>
                        set(
                          item,
                          {
                            secrets: {
                              [secret.key]: event.target.value as Destination,
                            },
                          },
                          secret.key,
                        )
                      }
                    >
                      {secret.options.map((option) => (
                        <option key={option} value={option}>
                          {TO[option] ?? option}
                        </option>
                      ))}
                    </select>
                  </li>
                ))}
              </ul>
            </Fold>
          )}
        </>
      )}
      {plain.length > 0 && (
        <div className="tight" role="group" aria-label="会原样写进仓库的">
          <p className="mark">这些会原样写进仓库，能打开仓库的人都看得到：</p>
          <ul className="tight dots">
            {plain.map(({ item, fields }) => (
              <li key={item.key}>
                {item.id} 的{fieldsText(fields)}
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}

/** 没连仓库时还收不了的几条，和各自的办法。 */
export function NeedsRemote({
  waiting,
  busy,
  noSecrets,
  drop,
}: {
  waiting: { why: string; items: Item[] }[];
  busy: boolean;
  noSecrets: (item: Item) => void;
  drop: (item: Item) => void;
}) {
  return (
    <>
      {waiting.map(({ why, items }) => (
        <section key={why} className="tight" aria-label={why}>
          <p>{why}：</p>
          <ul className="rows">
            {items.map((item) => (
              <li key={item.key}>
                <span className="mono grow clip">{oneLine(item.id)}</span>
                {item.secrets.length > 0 &&
                  item.secrets.every((s) => s.options.includes("discard")) && (
                    <Button
                      kind="txt"
                      disabled={busy}
                      aria-label={`收 ${item.id}，不要密钥`}
                      onClick={() => noSecrets(item)}
                    >
                      不要密钥
                    </Button>
                  )}
                <Button
                  kind="txt"
                  disabled={busy}
                  aria-label={`这次不收 ${item.id}`}
                  onClick={() => drop(item)}
                >
                  这次不收
                </Button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}

/**
 * 建恢复口令，或者用它打开密钥。口令只在 App 自己的小窗口或终端里显示和输入，不经过这个页面。
 */
export function usePassphrase(first: boolean) {
  const run = useLocalAction();
  const change = useChange();
  const missing = useMissing(["recovery.create", "device.setup"]);
  const now = !outcomeUnknown(change.error)
    ? first
      ? "还没有恢复口令，内容也还没有收进来。"
      : "这台电脑还打不开密钥，其他内容都在。口令不对也不会弄坏什么，可以再试。"
    : first
      ? "还看不出恢复口令有没有建好。如果已经显示过口令，先把它留着，到同步页同步一次再看。"
      : "还看不出这台电脑有没有加进去。到同步页同步一次再看。";
  return {
    missing,
    busy: change.busy,
    said: saidOf(change, now),
    start: () => void change.go(() => run("recovery.create")),
    how: desktopAvailable
      ? "点了以后会弹出一个小窗口，口令在那里输入，不经过这个页面。"
      : "口令要在 Continuo App 或终端里输入，不经过浏览器。点了会给出要运行的那一行。",
    file: !missing && (
      <Fold title="说这台电脑的钥匙串不能用？" open={change.end === "failed"}>
        <div className="block">
          <p className="mid">
            可以改把这台电脑的钥匙存成一个只有你能读的文件，再重新做上面那一步。钥匙串能用时不要改。改了以后，密钥就不能选「只留这台电脑」了。
          </p>
          <div className="line">
            <Button
              disabled={change.busy}
              onClick={() =>
                void change.go(() => run("device.setup", { backend: "file" }))
              }
            >
              改存成文件
            </Button>
            {change.end && <Recheck />}
          </div>
        </div>
      </Fold>
    ),
  };
}

export function Passphrase({
  of,
  done,
  names,
}: {
  of: ReturnType<typeof usePassphrase>;
  /** 已经有了。 */
  done: boolean;
  /** 哪几条要用到加密。 */
  names: string[];
}) {
  if (done)
    return (
      <p className="line">
        <Icon name="check" />
        恢复口令设好了
      </p>
    );
  return (
    <section id="start-pass" className="block" aria-label="先设恢复口令">
      <h2 className="mark">先设一个恢复口令</h2>
      <div className="line apart">
        <div className="grow tight">
          <p className="mid">
            电脑都丢了时，靠它找回密钥；它也丢了，加密的内容就再也打不开。只显示一次，抄下来再输一遍，别和电脑放一起。
          </p>
          <p className="sub">
            要用到加密的：{names.slice(0, 6).join("、")}
            {names.length > 6 && ` 等 ${names.length} 条`}。{of.how}
          </p>
        </div>
        {!of.missing && (
          <Button icon="finger" disabled={of.busy} onClick={of.start}>
            设口令…
          </Button>
        )}
      </div>
      {of.missing}
      {of.file}
    </section>
  );
}
