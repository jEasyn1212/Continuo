import {
  BeforeReleases,
  noReleaseRecord,
  oneLine,
  ReadsAlong,
  ReleaseProgram,
  releaseItems,
  Said,
  secretName,
  settle,
  useNames,
  usePrograms,
  useReleased,
  useReleaseSelection,
  type Released,
  type ReleaseRow,
} from "../../common";
import { useConfigName, useSecrets } from "../../data";
import {
  Button,
  Check,
  Reused,
  TextButton,
  useToast,
  Fold,
  Facts,
} from "../../design";
import { to } from "../../shell/route";
import { Can } from "../../common/sync/change";
import { KeyRoute, PickProgram, downloads, directWrite } from "./KeyRoute";
import { Actions, Body, type Item, useDesk } from "./desk";

interface Granted {
  status?: string;
  targets?: string[];
}

export function Keys({ item }: { item: Item<"keys"> }) {
  const { data: list } = useSecrets();
  const config = useConfigName(),
    name = useNames();
  const programs = usePrograms(list?.uses);
  const { rows, picked, open, on, choose, all, renews } = useReleaseSelection(
    list ?? {},
    programs,
  );
  const { busy, change, retry } = useDesk();
  const released = useReleased();
  const toast = useToast();
  if (!list) return null;
  if (list.held_back || list.sync_first)
    return (
      <Body>
        <Reused>
          <BeforeReleases list={list} busy={busy} sync={retry} />
        </Reused>
      </Body>
    );
  const locked = busy || list.paused;
  const named = (id: string) => secretName(id, list.uses, name);
  const many = () => {
    const selected = picked.map((p) => p.row);
    return change.change(
      () =>
        change.run<Released>(
          "secret.grant_again",
          releaseItems(selected, programs),
        ),
      (done) => {
        settle(selected, done, programs);
        const { failed } = released(done, renews);
        const count = done.results.length - failed.length;
        return {
          failed,
          text: count
            ? `已把 ${count} 条连接的密钥写进配置文件。重开对话后生效。`
            : "没有写入密钥。",
        };
      },
    );
  };
  const one = (row: ReleaseRow, id: string) =>
    change.change(
      () =>
        change.run<Granted | null>("secret.grant", {
          id,
          target: row.target,
          entry: row.entry,
          ...programs.params(row),
        }),
      (done) => {
        programs.choose(row, null);
        const who = (done?.targets?.length ? done.targets : [row.target])
          .map(config)
          .join("、");
        const what = `${who} 的 ${name("mcp", row.entry)}`;
        if (done?.status === "已记下")
          return `已记下，还没改文件。写入 ${what} 时会再列出这把密钥。`;
        if (done?.status === "待配置")
          return `已允许 ${what} 用 ${named(id)}。还缺其他密钥，等齐了再写进文件。`;
        if (done?.status === "已放行")
          return `${what} 的密钥已经写进配置文件。重开对话后生效。`;
        return "请求已完成。还不确定有没有写进文件，请核对刷新后的连接状态。";
      },
    );
  const pending = item.rows
    .filter((k) => k.group === "pending")
    .map(({ target, entry, ids }) => {
      const uses =
        list.uses?.filter(
          (u) => u.target === target && u.entry === entry && ids.includes(u.id),
        ) ?? [];
      const first = uses[0],
        shared = first?.with ?? [];
      const row: ReleaseRow = {
        target,
        entry,
        ids,
        with: shared,
        program: first?.program,
        message: "",
        only_read: shared.filter(
          (t) =>
            !list.uses?.some(
              (u) => u.entry === entry && u.target === t && ids.includes(u.id),
            ),
        ),
      };
      return { row, uses };
    });
  const single = [
    ...(list.alone ?? []).map((row) => ({ row, uses: undefined })),
    ...pending,
  ];
  // 同一配置同一命令共用一份选择。参数与风险仍按连接逐条列，程序异常时不合并。
  const programKey = (r: ReleaseRow) =>
    JSON.stringify([
      r.target,
      r.with,
      r.program?.command,
      r.program?.candidates,
      r.program?.selected,
    ]);
  const choices = new Map<string, ReleaseRow>();
  for (const { row } of rows)
    if (
      row.program &&
      !row.program.fixed &&
      !row.program.error &&
      (!row.program.selected || !!programs.edit(row)) &&
      !choices.has(programKey(row))
    )
      choices.set(programKey(row), row);
  const outside = rows.some((p) => downloads(p.row));
  const direct = rows.some((p) => directWrite(p.row));
  const selector = (row: ReleaseRow) => {
    const { program } = row;
    if (!program) return null;
    return (
      <Reused>
        <ReleaseProgram
          of={{ ...row, program: { ...program, args: [], warnings: [] } }}
          name={name("mcp", row.entry)}
          programs={programs}
          busy={locked}
        />
      </Reused>
    );
  };
  const about = (row: ReleaseRow, choice?: (typeof rows)[number]) => {
    const only = row.only_read ?? [],
      title = name("mcp", row.entry);
    const users = [row.target, ...row.with.filter((t) => !only.includes(t))]
      .map(config)
      .join("、");
    const label = (
      <>
        <strong>{title}</strong> <span className="mid">{users}</span>
      </>
    );
    const compact = !!choice && downloads(row);
    const warnings = row.program?.warnings ?? [];
    // 只有明确是同一条「以后变了不会再问」的逐参数提醒，才把重复部分提到清单下方。
    const extra = compact
      ? warnings.filter(
          (w) =>
            !w.endsWith(" 会下载并运行代码") &&
            !/^第 [0-9]+ 个参数 [^\n]*：这段代码不归 Continuo 管，它以后变了不会再问你$/.test(
              w,
            ),
        )
      : warnings;
    return (
      <>
        {choice ? (
          <div className="line todo-key-head">
            <Check
              checked={on(choice)}
              disabled={locked || !programs.ready(row)}
              onChange={() => choose([choice], !on(choice))}
            >
              {label}
            </Check>
            {row.program?.selected &&
              !row.program.error &&
              !row.program.fixed &&
              !programs.edit(row) && (
                <TextButton
                  className="small"
                  disabled={locked}
                  aria-label={`为 ${title} 换程序`}
                  onClick={() =>
                    programs.choose(row, {
                      own: false,
                      path: row.program!.selected!,
                    })
                  }
                >
                  换程序
                </TextButton>
              )}
          </div>
        ) : (
          <h2>{label}</h2>
        )}
        <KeyRoute
          compact={!!choice}
          row={row}
          programs={programs}
          secret={row.ids
            .map((id) =>
              named(id).replace(`收进来的密钥 · 用在 ${title}`, "收进来的密钥"),
            )
            .join("、")}
        />
        {extra.map((w, i) => (
          <p className="small" key={i}>
            <Said text={w} />
          </p>
        ))}
        {only.length > 0 && (
          <p>
            {only.map(config).join("、")} 没用这条连接，也看得到文件里的密钥。
          </p>
        )}
        {row.beside?.map((b) => (
          <p key={b}>
            <Said text={b} />
          </p>
        ))}
        {row.message && !noReleaseRecord(row.message) && (
          <p className="mid">
            <Said text={row.message} />
          </p>
        )}
        {choice?.unsure && <p>换没换新值还没比过，确认时会写明。</p>}
        {(!choice || row.program?.error) && selector(row)}
      </>
    );
  };
  return (
    <>
      <Body>
        {list.paused && (
          <p className="mark">
            电脑名单要核对，或者上一次还没做完。密钥暂时不能改。
          </p>
        )}
        {[...choices.values()].map((row) => (
          <PickProgram
            row={row}
            programs={programs}
            locked={locked}
            key={programKey(row)}
            config={config(row.target)}
          />
        ))}
        {rows.length > 0 && (
          <section className="todo-key-list">
            <div className="line">
              <h2 className="h grow">密钥会走到哪</h2>
              {open.length > 1 && (
                <label className="opt small">
                  <input
                    className="box"
                    type="checkbox"
                    ref={all}
                    disabled={locked}
                    checked={picked.length === open.length}
                    onChange={(e) => choose(open, e.target.checked)}
                  />
                  全选能允许的 {open.length} 条
                </label>
              )}
            </div>
            <ul className="rows">
              {rows.map((p) => (
                <li
                  key={JSON.stringify([p.row.target, p.row.entry])}
                  className="todo-key"
                >
                  {about(p.row, p)}
                </li>
              ))}
            </ul>
            <Facts
              items={[
                outside && [
                  <span className="mark">红字的代码</span>,
                  "程序会从网上下载并运行这些代码。它能看到密钥，以后变了也不会再问你。",
                ],
                direct && ["配置文件", "密钥会写在里面，只有你的账户能读。"],
              ]}
            />
            <Fold title="核对完整参数和写入位置">
              {rows.map(({ row }) => (
                <section
                  key={JSON.stringify([row.target, row.entry])}
                  className="todo-stack"
                >
                  <strong>
                    {name("mcp", row.entry)} · {config(row.target)}
                  </strong>
                  <p>{row.ids.map(named).join("、")}</p>
                  {row.writes?.map((w, i) => (
                    <p key={i}>{oneLine(w)}</p>
                  ))}
                  {row.program && (
                    <p className="mono">
                      {oneLine(programs.pathOf(row) ?? row.program.command)}{" "}
                      {row.program.args
                        .map((arg) => JSON.stringify(oneLine(arg)))
                        .join(" ")}
                    </p>
                  )}
                  {row.to && (
                    <p>
                      {row.program && "原配置里的命令 "}
                      {oneLine(row.to)}
                    </p>
                  )}
                  {row.program?.warnings.map((w, i) => (
                    <p key={i}>
                      <Said text={w} />
                    </p>
                  ))}
                </section>
              ))}
            </Fold>
          </section>
        )}
        {single.length > 0 && (
          <section className="block">
            <h2>这些要单独允许</h2>
            {single.map(({ row, uses }) => (
              <section
                className="todo-stack"
                key={JSON.stringify([row.target, row.entry])}
              >
                {about(row)}
                {uses?.map((u) => (
                  <Reused key={u.id}>
                    <ReadsAlong use={u} />
                    {u.manual_steps?.map((m) => (
                      <p key={m}>
                        <Said text={m} />
                      </p>
                    ))}
                  </Reused>
                ))}
                <Can method="secret.grant">
                  {row.ids.map((id) => {
                    const stored = [
                      ...list.published,
                      ...list.local_only,
                      ...list.drafts,
                    ].includes(id);
                    return uses && !stored ? (
                      <p key={id}>
                        还没找到 {named(id)}，先在{" "}
                        <a href={to("connections", row.entry)} className="link">
                          MCP 连接
                        </a>{" "}
                        里填好。
                      </p>
                    ) : (
                      <Button
                        key={id}
                        disabled={
                          locked || !programs.ready(row) || programs.barred(row)
                        }
                        onClick={() => one(row, id)}
                      >
                        允许用 {named(id)}
                      </Button>
                    );
                  })}
                </Can>
              </section>
            ))}
          </section>
        )}
      </Body>
      {!!rows.length && (
        <Actions
          method="secret.grant_again"
          note={
            !picked.length &&
            rows.some(
              ({ row }) => !programs.ready(row) && !programs.barred(row),
            )
              ? "选好程序，再勾要允许的连接"
              : `已选 ${picked.length} 条，没勾的先不写`
          }
        >
          <Button
            kind="txt"
            disabled={locked}
            onClick={() => toast("先放着，密钥没有写进去")}
          >
            先放着
          </Button>
          <Button
            icon="finger"
            kind="pri"
            disabled={locked || !picked.length}
            onClick={many}
          >
            {renews && picked.length ? "重新允许" : "允许"}
            {picked.length ? `这 ${picked.length} 条` : ""}
          </Button>
        </Actions>
      )}
    </>
  );
}
