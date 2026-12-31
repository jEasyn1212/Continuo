import { useEffect, useRef, useState } from "react";
import { ErrorNotice, oneLine, useConnection, useShell } from "../../common";
import {
  groupsOf,
  useConfigs,
  useLibrary,
  useRefresh,
  useTexts,
  type Item,
} from "../../data";
import {
  Bones,
  Button,
  Empty,
  Group,
  Icon,
  More,
  Page,
  ReachHead,
  Reused,
  Search,
  Segmented,
  Table,
  TextButton,
  Title,
} from "../../design";
import { to, useGo } from "../../shell/route";
import { Marks } from "../entry";
import { hasNew, lookAll, lookOf, repoName, stop, useUpdates } from "./updates";

type Which = "all" | "mine" | "others" | "fresh";
/** 从一个技能回来时，还是刚才找到的那些，停在刚才那一行。 */
const kept: { query: string; which: Which; last?: string } = {
  query: "",
  which: "all",
};

/** 搜到的那几个字标出来。 */
function Lit({ text, words }: { text: string; words: string }) {
  const at = words ? text.toLowerCase().indexOf(words) : -1;
  if (at < 0) return text;
  const end = at + words.length;
  return (
    <>
      {text.slice(0, at)}
      <span className="hit">{text.slice(at, end)}</span>
      {text.slice(end)}
    </>
  );
}

export function List({
  editable,
  add,
  onMake,
}: {
  editable: boolean;
  /** 「从 GitHub 添加」的地址。 */
  add: string;
  onMake: () => void;
}) {
  const go = useGo();
  const { can } = useConnection();
  const { openEntry } = useShell();
  const { refresh } = useRefresh();
  const { skills, ready, error, reload } = useLibrary();
  const { grid, outline } = useConfigs();
  const updates = useUpdates();
  const [query, setQuery] = useState(kept.query);
  const [which, setWhich] = useState(kept.which);
  Object.assign(kept, { query, which });

  const others = skills.filter((s) => s.vendor);
  const sources = useTexts(others, true);
  const from = (row: Item) => {
    if (!row.vendor) return "";
    const [pin] = sources.pinsOf(row);
    return pin ? oneLine(repoName(pin.repo)) : "别人写的";
  };
  const newer = (row: Item) => hasNew(lookOf(updates, row));
  const looked = others.filter((row) => lookOf(updates, row));
  const failed = looked.filter((row) => lookOf(updates, row)!.error);
  /** 还没看过，或者上次没看成的。 */
  const rest = others.filter(
    (row) => !looked.includes(row) || failed.includes(row),
  );
  const is: Record<Which, (row: Item) => boolean> = {
    all: () => true,
    mine: (row) => !row.vendor,
    others: (row) => row.vendor,
    fresh: newer,
  };
  const count = (one: Which) => skills.filter(is[one]).length;
  const words = query.trim().toLowerCase();
  const hit = skills
    .filter(is[which])
    .filter(
      (row) =>
        !words ||
        [row.title, row.id, row.description ?? "", from(row)].some((text) =>
          text.toLowerCase().includes(words),
        ),
    )
    .sort((a, b) => a.title.localeCompare(b.title, "zh"));
  const drawn = ready && outline !== undefined;
  const lookable = can("vendor.preview_update") === "ready";

  const table = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!drawn || !kept.last) return;
    const row = table.current?.querySelector(`[data-id="${kept.last}"]`);
    row?.scrollIntoView?.({ block: "center" });
    kept.last = undefined;
  }, [drawn]);

  const bring = () => openEntry("import_more");
  return (
    <Page
      bar={
        <>
          <Title
            count={ready ? skills.length : undefined}
            end={
              <>
                {editable && <Button onClick={onMake}>自己写一个</Button>}
                {editable && (
                  <Button kind="pri" onClick={() => void go(add)}>
                    从 GitHub 添加
                  </Button>
                )}
                <More
                  items={[
                    lookable &&
                      others.length > 0 && {
                        text: "看看别人写的有没有新版本",
                        disabled: !!updates.run,
                        onSelect: () => {
                          setWhich("fresh");
                          void lookAll(others);
                        },
                      },
                    { text: "从这台电脑收进来…", onSelect: bring },
                    { text: "重新读一遍", onSelect: refresh },
                  ]}
                />
              </>
            }
          >
            技能
          </Title>
          {(!ready || skills.length > 0) && (
            <div className="line find-skills">
              <Search
                value={query}
                onChange={setQuery}
                label="找名字、用途或作者"
              />
              <Segmented
                label="看哪些"
                value={which}
                onChange={setWhich}
                disabled={!ready}
                options={[
                  ...(["all", "mine", "others"] as const).map((id) => ({
                    id,
                    text: { all: "全部", mine: "自己写的", others: "别人写的" }[
                      id
                    ],
                    count: ready ? count(id) : undefined,
                  })),
                  // 没去看过时不写 0：那不是「没有新版本」。
                  {
                    id: "fresh" as const,
                    text: "有新版本",
                    count: looked.length ? count("fresh") : undefined,
                  },
                ]}
              />
              {ready && (words || which !== "all") && (
                <span className="sub num" role="status">
                  {hit.length} 个
                </span>
              )}
              {updates.run && (
                <span className="sub num" role="status">
                  正在看第 {updates.run.at} 个，共 {updates.run.all} 个{" "}
                  <TextButton onClick={stop}>停下</TextButton>
                </span>
              )}
            </div>
          )}
          {ready && error !== undefined && (
            <p className="sub small" role="status">
              没读到最新的，下面是上次读到的。
            </p>
          )}
        </>
      }
    >
      {!ready && error !== undefined ? (
        <div className="form-wide">
          <Reused>
            <ErrorNotice error={error} retry={reload} />
          </Reused>
        </div>
      ) : !drawn ? (
        <Bones cols rows={16} label="正在读技能" />
      ) : !skills.length ? (
        <Empty
          title="还没有技能"
          actions={<Button onClick={bring}>从这台电脑收进来</Button>}
        >
          技能是一件事的做法：一份说明，加上要用的脚本。agent
          碰到这件事时自己会翻开看。
        </Empty>
      ) : (
        <div ref={table}>
          <Table
            className="skills"
            head={
              <>
                <span>名字</span>
                <span>什么时候用</span>
                <span className="clip" title="空着的是自己写的">
                  来自
                </span>
                {outline && <ReachHead agents={(grid ?? outline).agents} />}
              </>
            }
          >
            {groupsOf(outline, hit).map(({ id, title, rows }) => (
              <Group key={id} title={title} count={rows.length}>
                {rows.map((row) => (
                  <a
                    key={row.id}
                    className="tr"
                    data-row
                    data-id={row.id}
                    href={to("skills", row.id)}
                    onClick={() => (kept.last = row.id)}
                  >
                    <span className="line">
                      <span className="clip firm" title={oneLine(row.title)}>
                        <Lit text={oneLine(row.title)} words={words} />
                      </span>
                      {row.encrypted && (
                        <>
                          <Icon name="lock" />
                          <span className="vh">加密过</span>
                        </>
                      )}
                      {newer(row) && (
                        <span className="small fixed">有新版本</span>
                      )}
                    </span>
                    {row.unreadable ? (
                      <span className="mark clip">
                        开头写坏了，先不写进 agent
                      </span>
                    ) : (
                      <span
                        className="mid clip"
                        title={oneLine(row.description ?? "")}
                      >
                        <Lit
                          text={oneLine(row.description ?? "")}
                          words={words}
                        />
                      </span>
                    )}
                    <span className="sub clip">
                      <Lit text={from(row)} words={words} />
                    </span>
                    <Marks grid={grid} outline={outline} row={row} always />
                  </a>
                ))}
              </Group>
            ))}
          </Table>
          {which === "fresh" && !words ? (
            <Looked
              none={!hit.length}
              all={others.length}
              rest={rest.length}
              failed={failed}
              running={!!updates.run}
              lookable={lookable}
              onLook={() => void lookAll(rest)}
            />
          ) : (
            !hit.length && (
              <div className="none-found" role="status">
                <p>
                  {words
                    ? `没有找到「${query.trim()}」。`
                    : which === "mine"
                      ? "还没有自己写的。"
                      : "还没有别人写的。"}
                </p>
                {words && (
                  <p className="sub">换个说法试试，比如写它是做什么的。</p>
                )}
              </div>
            )
          )}
        </div>
      )}
    </Page>
  );
}

/** 「有新版本」下面的话：看过没有、看全了没有、哪几个没看成。没看过不说「没有」。 */
function Looked({
  none,
  all,
  rest,
  failed,
  running,
  lookable,
  onLook,
}: {
  none: boolean;
  all: number;
  rest: number;
  failed: Item[];
  running: boolean;
  lookable: boolean;
  onLook: () => void;
}) {
  const skipped = rest - failed.length;
  const say = !all ? (
    "还没有别人写的技能。"
  ) : !lookable ? (
    "看新版本要联网和读这台电脑的配置，这个网页没开。到 App 里看，或者重启 Continuo Web 并加上 --allow-admin --allow-network。"
  ) : running ? (
    "正在挨个去作者那里看，慢的时候要几分钟。现在用的版本不受影响。"
  ) : skipped === all ? (
    `还没去看过。要联网，${all} 个挨个看，要等一会儿。`
  ) : rest ? (
    <>
      {failed.length > 0 &&
        `有 ${failed.length} 个没看成：${failed.map((row) => oneLine(row.title)).join("、")}。点进去能看到为什么。`}
      {skipped > 0 && `还有 ${skipped} 个没看。`}
    </>
  ) : (
    none && "都看过了，没有新版本。"
  );
  return (
    say && (
      <div className="none-found block" role="status">
        <p>{say}</p>
        {all > 0 && rest > 0 && lookable && !running && (
          <div className="line">
            <Button onClick={onLook}>
              {skipped === all ? "现在去看" : "把剩下的看完"}
            </Button>
          </div>
        )}
      </div>
    )
  );
}
