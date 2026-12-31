import {
  BeforeReleases,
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
import { Button, Check, Reused, RouteLine, useToast, Fold } from "../../design";
import { to } from "../../shell/route";
import { Can } from "../../sync/change";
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
      !choices.has(programKey(row))
    )
      choices.set(programKey(row), row);
  const outside = (r: ReleaseRow) =>
    r.program?.warnings.some((w) => w.includes("下载并运行"));
  const downloads = rows.some((p) => outside(p.row));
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
    const destination = programs.pathOf(row) ?? row.program?.command ?? row.to;
    const compact = !!choice && outside(row);
    const warnings = row.program?.warnings ?? [];
    // 只有明确是同一条「以后变了不会再问」的逐参数提醒，才把重复部分提到清单上方。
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
          <Check
            checked={on(choice)}
            disabled={locked || !programs.ready(row)}
            onChange={() => choose([choice], !on(choice))}
          >
            {label}
          </Check>
        ) : (
          <h2>{label}</h2>
        )}
        <RouteLine
          stops={[
            row.ids
              .map((id) =>
                named(id).replace(`导入的密钥 · 用在 ${title}`, "导入的密钥"),
              )
              .join("、"),
            row.writes?.length
              ? row.writes.map((w) => <Said key={w} text={w} />)
              : "写入位置待核对",
            destination ? (
              <span className="mono">{oneLine(destination)}</span>
            ) : (
              "接收方待核对"
            ),
            ...(row.program?.args.length
              ? [
                  <span className={compact ? "mono mark" : "mono"}>
                    {row.program.args
                      .map((a) => JSON.stringify(oneLine(a)))
                      .join(" ")}
                  </span>,
                ]
              : []),
          ]}
        />
        {extra.map((w, i) => (
          <p className="mark small" key={i}>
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
        {row.message && row.message !== "这台电脑上没有放行它的记录" && (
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
        {rows.length > 0 && (
          <section className="block">
            {[...choices.values()].map((row) => (
              <div className="todo-program" key={programKey(row)}>
                {choices.size > 1 && (
                  <p className="mid">
                    {rows
                      .filter((p) => programKey(p.row) === programKey(row))
                      .map((p) => name("mcp", p.row.entry))
                      .join("、")}{" "}
                    · {config(row.target)}
                  </p>
                )}
                {selector(row)}
              </div>
            ))}
            <h2>密钥会走到哪</h2>
            {downloads && (
              <p>
                <span className="mark">红字参数涉及外部代码。</span>
                程序会从网上下载并运行它，代码能看到密钥，以后变了也不会再问你。
              </p>
            )}
            <p className="mid">
              密钥会写进本机配置文件。勾上的一起验证，没勾的先不动。
            </p>
            {open.length > 1 && (
              <label className="opt">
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
            {rows.map((p) => (
              <section
                key={JSON.stringify([p.row.target, p.row.entry])}
                className="todo-stack todo-key"
              >
                {about(p.row, p)}
              </section>
            ))}
            {downloads && (
              <Fold title="按原文核对每个参数的提醒">
                {rows
                  .filter((p) => outside(p.row))
                  .map(({ row }) => (
                    <div
                      className="block"
                      key={JSON.stringify([row.target, row.entry])}
                    >
                      <strong>
                        {name("mcp", row.entry)} · {config(row.target)}
                      </strong>
                      {row.program?.warnings.map((w, i) => (
                        <p key={i}>
                          <Said text={w} />
                        </p>
                      ))}
                    </div>
                  ))}
              </Fold>
            )}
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
        <Actions method="secret.grant_again" note={`已选 ${picked.length} 条`}>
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
