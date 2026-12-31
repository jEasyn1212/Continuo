import { useId, useState } from "react";
import { agentName, oneLine, useNames, useShell } from "../../common";
import {
  configsIn,
  fieldsAfter,
  givenCells,
  givenText,
  planSets,
  toggled,
  useConfigs,
  useEntry,
  useLibrary,
  useRefresh,
  type Given,
  type Grid,
  type Item,
  type SetChange,
} from "../../data";
import {
  Button,
  Cells,
  Check,
  Choice,
  Fold,
  Icon,
  Popover,
  Reach,
  type Given as Mark,
} from "../../design";
import type { Kind, Use } from "../../common/entry/types";
import type { SetFields } from "../../common/entry/words";
import { useImpact } from "../../common/entry/reading";
import { ImpactOf, ImpactState } from "./Impact";
import { placing, useSaving, type After } from "./saving";
import { Trouble } from "./Trouble";
import { readText } from "./words";

/** 给谁用、怎么读。新建时也用它，那时还没有存着的。 */
export interface Placed {
  given: Given;
  use: Use;
  when: string;
  /** 这台电脑没用到的那几份组合里，放进哪几份。 */
  others: ReadonlySet<string>;
}
type Row = Pick<Item, "kind" | "sets">;

/** 没用到的组合：别的电脑在用，或者谁也没在用。 */
const elsewhere = (grid: Grid | null, id: string) =>
  !grid || (id !== grid.common && !grid.columns.some((c) => c.set === id));

export function placedOf(grid: Grid | null, row: Row): Placed {
  const real = row.sets.filter((s) => s.use !== "manual");
  // 几份组合里读法不一样时，先看这台电脑用到的。
  const first = real.find((s) => !elsewhere(grid, s.id)) ?? real[0];
  return {
    given: grid ? givenCells(grid, row) : new Set(),
    use: first?.use ?? (row.kind === "note" ? "always" : row.kind),
    when: first?.when ?? "",
    others: new Set(
      row.sets.filter((s) => elsewhere(grid, s.id)).map((s) => s.id),
    ),
  };
}
/** 新建的先给全部配置，每次都读。 */
export const placedNew = (grid: Grid | null, kind: Kind): Placed => ({
  ...placedOf(grid, { kind, sets: [] }),
  given: new Set(grid?.cells.map((c) => c.id)),
});
const same = (a: ReadonlySet<string>, b: ReadonlySet<string>) =>
  a.size === b.size && [...a].every((x) => b.has(x));

/** 要改哪几份组合。还没选用哪一套时没有格子，只看勾了哪几份。 */
export function changesOf(
  grid: Grid | null,
  row: Row,
  to: Placed,
): SetChange[] {
  const from = placedOf(grid, row);
  const moved = !same(from.given, to.given);
  const read =
    row.kind === "note" &&
    (from.use !== to.use || (to.use === "on_demand" && from.when !== to.when));
  const others = !same(from.others, to.others);
  if (!moved && !others && !(read && row.sets.length)) return [];
  if (grid)
    return planSets(grid, row, {
      ...to,
      when: to.when.trim(),
      others: others || read ? to.others : undefined,
    });
  return [...new Set([...from.others, ...to.others])].flatMap((set) => {
    const old = row.sets.find((s) => s.id === set);
    const place = to.others.has(set)
      ? { use: to.use, when: to.when.trim(), only: old?.only ?? null }
      : null;
    return old && place && !read ? [] : [{ set, place }];
  });
}

export const marksOf = (grid: Grid, row: Pick<Item, "sets">): Mark[] => {
  const given = givenCells(grid, row);
  return grid.agents.flatMap((agent) => {
    const all = grid.cells.filter((c) => c.agent === agent);
    const on = all.filter((c) => given.has(c.id));
    if (!on.length) return [];
    return [
      {
        agent,
        uses:
          all.length > 1
            ? on.map((c) => grid.columns.find((x) => x.set === c.set)!.title)
            : [],
      },
    ];
  });
};

/**
 * 列表行右边「谁在用」。这台电脑的配置还没读到时照上次的样子留好位置，不说「没给」，读到再画。
 * `always`：一家都没给也画空格子（表格里），列表里不画。
 */
export function Marks({
  grid,
  outline,
  row,
  always,
}: {
  row: Item;
  always?: boolean;
} & Pick<ReturnType<typeof useConfigs>, "grid" | "outline">) {
  const shape = grid ?? outline;
  if (!shape || !(always || givenCells(shape, row).size)) return null;
  return <Reach agents={shape.agents} given={grid && marksOf(grid, row)} />;
}

/** 名字下面那一句：什么时候读，给了谁。 */
export function useWhoText() {
  const { grid, known } = useConfigs();
  const { ready } = useLibrary();
  const nameOf = useNames();
  return (
    { kind, sets, required_by }: Row & Pick<Item, "required_by">,
    placed: Placed,
  ): string => {
    if (!ready) return "";
    const how = kind === "note" ? readText(placed.use, placed.when) : "";
    if (!known) return how || "…";
    const read = how && `${how}，`;
    if (grid && placed.given.size)
      return read + givenText(grid, placed.given, agentName);
    if (required_by?.length)
      return `${required_by.map((id) => nameOf("skill", id)).join("、")} 要用它，跟着一起装`;
    if (placed.others.size)
      return grid ? "只在别的电脑用" : "这台电脑还没选用哪一套配置";
    return sets.some((s) => s.use === "manual")
      ? "没给 agent，自己复制着用"
      : "没给 agent";
  };
}

/** 条目名下面那一句，点开就能改。`locked`：正文改到一半，一次只改一样。 */
export function Who({
  row,
  locked,
  editable,
  onSaved,
}: {
  row: Item;
  locked: boolean;
  editable: boolean;
  onSaved: (after: After) => void;
}) {
  const [open, setOpen] = useState(false);
  /** 刚改好、列表还没重读到的。读到新的一行就不用它了。 */
  const [just, setJust] = useState<{ row: Item; to: Placed } | null>(null);
  const { grid, known } = useConfigs();
  const text = useWhoText()(
    row,
    just?.row === row ? just.to : placedOf(grid, row),
  );
  return (
    <div className="anchor">
      <button
        type="button"
        className="who"
        aria-expanded={open}
        disabled={!editable || !known}
        title={text}
        onClick={() => setOpen(true)}
      >
        <span className="clip">{text}</span>
        {editable && <Icon name="down" />}
      </button>
      {open && (
        <WhoForm
          row={row}
          locked={locked}
          onClose={() => setOpen(false)}
          onSaved={(after, to) => {
            setOpen(false);
            if (to) setJust({ row, to });
            onSaved(after);
          }}
        />
      )}
    </div>
  );
}

/** 新建时的那一句：选好先记着，跟着一起存。 */
export function WhoDraft({
  kind,
  value,
  onChange,
  disabled,
}: {
  kind: Kind;
  value: Placed;
  onChange: (value: Placed) => void;
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState(value);
  const text = useWhoText()({ kind, sets: [] }, value);
  const wrong = missing(kind, draft);
  return (
    <div className="anchor">
      <button
        type="button"
        className="who"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => {
          setDraft(value);
          setOpen(true);
        }}
      >
        <span className="clip">{text}</span>
        <Icon name="down" />
      </button>
      {open && (
        <Popover
          label="给谁用"
          className="who-form left"
          onClose={() => setOpen(false)}
        >
          <div className="block">
            <WhoFields kind={kind} value={draft} onChange={setDraft} />
            <div className="line">
              <span className="sub small grow">{wrong}</span>
              <Button kind="txt" onClick={() => setOpen(false)}>
                取消
              </Button>
              <Button
                kind="pri"
                disabled={!!wrong}
                onClick={() => {
                  setOpen(false);
                  onChange(draft);
                }}
              >
                就这样
              </Button>
            </div>
          </div>
        </Popover>
      )}
    </div>
  );
}

/** 还缺什么。`about`：它自己的说明，没写什么时候读时用这句。 */
const missing = (
  kind: Kind,
  { use, when, given, others }: Placed,
  about = "",
) =>
  kind === "note" &&
  use === "on_demand" &&
  (given.size || others.size) &&
  !when.trim() &&
  !about
    ? "写上什么时候读"
    : "";

function WhoForm({
  row,
  locked,
  onClose,
  onSaved,
}: {
  row: Item;
  locked: boolean;
  onClose: () => void;
  /** `to`：全改好了，现在是这样。 */
  onSaved: (after: After, to?: Placed) => void;
}) {
  const { grid } = useConfigs();
  const { when } = useRefresh();
  const [placed, setPlaced] = useState(() => placedOf(grid, row));
  const [half, setHalf] = useState<After | null>(null);
  const saving = useSaving(row.sets);
  const { kind, id } = row;
  const changes = changesOf(grid, row, placed);
  // 只存一份时先看影响；要存两份的，后一份要等前一份存完才算得准。
  const only = changes.length === 1 ? changes[0] : null;
  const set = useEntry("set", only?.set ?? null);
  const impact = useImpact(
    only && set.data && !saving.busy
      ? {
          ...{ action: "write", kind: "set", id: only.set },
          fields: fieldsAfter(set.data.fields as SetFields, kind, id, only),
          expected: set.data.version,
        }
      : null,
    when,
    300,
  );
  const wrong = missing(kind, placed, row.encrypted ? "" : row.description);
  const ready =
    changes.length > 0 && !wrong && !saving.busy && (!only || impact.fresh);
  const close = () => {
    if (saving.busy) return;
    // 已经改成一半的，关掉以后也要说。
    if (half) onSaved(half);
    else onClose();
  };

  async function save() {
    const ran = await saving.save(
      placing(
        kind,
        id,
        changes,
        only && set.data && impact.data
          ? { version: set.data.version, preview: impact.data }
          : undefined,
      ),
    );
    const after: After = {
      what: ran.status === "done" ? "改好了" : "改了一半",
      saved: [...(half?.saved ?? []), ...ran.saved],
      head: half?.head ?? ran.head,
      undo: [...ran.undo, ...(half?.undo ?? [])],
    };
    if (ran.status === "done") onSaved(after, placed);
    else if (after.saved.length) setHalf(after);
  }
  return (
    <Popover label="给谁用" className="who-form left" onClose={close}>
      {locked ? (
        <div className="block">
          <p>先保存或放弃正在改的内容，再来改给谁用。</p>
          <div className="line">
            <span className="grow" />
            <Button onClick={onClose}>知道了</Button>
          </div>
        </div>
      ) : (
        <div className="block">
          <WhoFields
            kind={kind}
            row={row}
            value={placed}
            onChange={setPlaced}
            disabled={saving.busy}
          />
          {half && (
            <p role="status">
              <span className="mark">改了一半。</span>
              前面的已经存好，还差 {changes.length} 处没存。
            </p>
          )}
          <Trouble saving={saving} />
          {only && !wrong && !saving.busy && (
            <>
              <ImpactState impact={impact} />
              {set.error !== undefined && !set.data && (
                <p className="mark" role="alert">
                  没读到现在是怎么放的，先存不了。
                </p>
              )}
              {impact.fresh && impact.data && (
                <Fold title="看会改哪些文件">
                  <ImpactOf preview={impact.data} code />
                </Fold>
              )}
            </>
          )}
          <div className="line">
            <span className="sub small grow" role="status">
              {saving.busy
                ? "正在存…"
                : wrong || whatText(grid, row, placed, changes)}
            </span>
            <Button kind="txt" disabled={saving.busy} onClick={close}>
              {half ? "先这样" : "取消"}
            </Button>
            <Button kind="pri" disabled={!ready} onClick={() => void save()}>
              {half ? "接着改" : "改好了"}
            </Button>
          </div>
        </div>
      )}
    </Popover>
  );
}

/** 「多写进 2 份，从 1 份里拿掉」。 */
function whatText(
  grid: Grid | null,
  row: Row,
  to: Placed,
  changes: SetChange[],
): string {
  if (!changes.length) return "";
  const from = placedOf(grid, row);
  const count = (a: Given, b: Given) =>
    grid ? configsIn(grid, new Set([...a].filter((x) => !b.has(x)))).length : 0;
  const more = count(to.given, from.given);
  const less = count(from.given, to.given);
  const said = [
    more && `多写进 ${more} 份`,
    less && `从 ${less} 份里拿掉`,
    !more &&
      !less &&
      (same(from.others, to.others) ? "只改读法" : "只改别的电脑用的"),
  ].filter(Boolean);
  if (changes.length > 1) said.push(`分 ${changes.length} 次存`);
  return said.join("，");
}

/** 格子、怎么读、这台电脑没用到的。弹窗和整页里直接摆出来用，一行字的用 `WhoDraft`。 */
export function WhoFields({
  kind,
  row,
  value,
  onChange,
  disabled,
}: {
  kind: Kind;
  row?: Item;
  value: Placed;
  onChange: (value: Placed) => void;
  disabled?: boolean;
}) {
  const { grid, titleOf } = useConfigs();
  const { sets } = useLibrary();
  const { openPage } = useShell();
  const name = useId();
  const change = (next: Partial<Placed>) => onChange({ ...value, ...next });
  const loose = sets.filter((s) => elsewhere(grid, s.id));
  const mixed = row && mixedText(row, titleOf);
  const { given, use, when, others } = value;
  return (
    <>
      {grid ? (
        <WhoGrid
          grid={grid}
          given={given}
          disabled={disabled}
          onChange={(given) => change({ given })}
        />
      ) : (
        <p>
          这台电脑还没选用哪一套配置，所以改了也只存着，不写给 agent。{" "}
          <button
            type="button"
            className="link"
            onClick={() => openPage("settings", "plan")}
          >
            去选
          </button>
        </p>
      )}
      {kind === "note" && (given.size > 0 || others.size > 0) && (
        <div role="radiogroup" aria-label="怎么读">
          <Choice
            name={name}
            title="每次对话都读"
            checked={use !== "on_demand"}
            disabled={disabled}
            onChange={() => change({ use: "always" })}
          >
            一开口就读全文，占字数
          </Choice>
          <Choice
            name={name}
            title="用到再读"
            checked={use === "on_demand"}
            disabled={disabled}
            onChange={() => change({ use: "on_demand" })}
          >
            平时只看到一行提示
          </Choice>
          {use === "on_demand" && (
            <div className="under">
              <input
                className="in"
                value={when}
                disabled={disabled}
                aria-label="什么时候读"
                placeholder="什么时候读，比如：写周报时"
                onChange={(event) => change({ when: event.target.value })}
              />
              {row?.description && !row.encrypted && !when.trim() && (
                <p className="sub small">
                  不写就用它自己的说明：{oneLine(row.description)}
                </p>
              )}
            </div>
          )}
          {mixed && <p className="sub small">{mixed}</p>}
        </div>
      )}
      {loose.length > 0 && (
        <Fold
          title={
            grid
              ? `这台电脑没用到的（${loose.filter((s) => others.has(s.id)).length}/${loose.length}）`
              : "放进哪几份"
          }
          open={!grid}
        >
          {loose.map((set) => (
            <Check
              key={set.id}
              checked={others.has(set.id)}
              disabled={disabled}
              onChange={() => {
                const next = new Set(others);
                if (!next.delete(set.id)) next.add(set.id);
                change({ others: next });
              }}
            >
              {oneLine(set.title)}
            </Check>
          ))}
        </Fold>
      )}
    </>
  );
}
/** 几处读法不一样时要说：存了就会变成一样的。 */
function mixedText(row: Item, titleOf: (set: string) => string): string {
  const real = row.sets.filter((s) => s.use !== "manual");
  const how = (s: (typeof real)[number]) => readText(s.use, s.when);
  return new Set(real.map(how)).size > 1
    ? `现在${real.map((s) => `「${titleOf(s.id)}」是${how(s)}`).join("，")}。改了以后都按上面选的。`
    : "";
}

function WhoGrid({
  grid,
  given,
  disabled,
  onChange,
}: {
  grid: Grid;
  given: Given;
  disabled?: boolean;
  onChange: (given: Given) => void;
}) {
  const named = grid.columns.filter((c) => c.set !== null);
  const all = grid.cells.map((c) => c.id);
  const of = (set: string | null) =>
    grid.cells.filter((c) => c.set === set).map((c) => c.id);
  return (
    <Cells
      cols={grid.columns.map((c) => c.title)}
      rows={grid.agents.map((agent) => ({
        agent,
        name: agentName(agent),
        cells: grid.columns.map(
          ({ set }) =>
            grid.cells.find((c) => c.agent === agent && c.set === set)?.id ??
            null,
        ),
      }))}
      value={given}
      disabled={disabled}
      presets={
        named.length > 1 && named.length < 3
          ? [
              { id: "all", text: "全部", cells: all },
              ...named.map(({ set, title }) => ({
                id: `set:${set}`,
                text: `只${title}`,
                cells: of(set),
              })),
              { id: "none", text: "都不给", cells: [] },
            ]
          : undefined
      }
      onToggle={(ids) => onChange(toggled(grid, given, ids))}
      onPreset={(ids) => onChange(new Set(ids))}
    />
  );
}
