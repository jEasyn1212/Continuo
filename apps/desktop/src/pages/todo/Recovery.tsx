import { useEffect, useState } from "react";
import {
  call,
  Effects,
  ErrorNotice,
  oneLine,
  patient,
  Said,
  ServiceError,
  useConnection,
  useLoad,
  type EditedCopy,
} from "../../common";
import { useConfigName } from "../../data";
import { Bones, Button, Choice, Fold, PathText, Reused } from "../../design";
import type {
  Interruption,
  Reverted,
  RevertPreview,
  Settled,
} from "../../common/machine/types";
import { Can } from "../../common/sync/change";
import { Actions, Body, useDesk } from "./desk";

export function Paths({ title, paths }: { title: string; paths?: string[] }) {
  if (!paths?.length) return null;
  return (
    <section className="block">
      <h2>{title}</h2>
      {paths.map((path) => (
        <p key={path}>
          <PathText path={path} />
        </p>
      ))}
    </section>
  );
}

export function Interrupted() {
  const { when, busy, local, refresh } = useDesk();
  const { can } = useConnection();
  const { data, error, loading, reload } = useLoad(
    can("local.recover_preview") === "ready" ? when : null,
    () => patient(() => call<Interruption>("local.recover_preview")),
  );
  const paths = (state: Interruption["files"][number]["state"]) =>
    data?.files.filter((f) => f.state === state).map((f) => f.path) ?? [];
  const changed = paths("changed");
  return (
    <>
      <Body>
        <Can method="local.recover_preview" />
        {loading && <Bones rows={4} />}
        {!!error && (
          <Reused>
            <ErrorNotice error={error} retry={reload} />
          </Reused>
        )}
        {data && !data.plan && (
          <p>
            已没有中断记录。<Button onClick={refresh}>重新读取</Button>
          </p>
        )}
        {data?.plan && (
          <>
            <p>
              {data.complete
                ? "文件不用改，只差最后一份记录。"
                : "收好之前，别的文件先不写。各份配置的状态可能不准。"}
            </p>
            {!data.complete && (
              <Paths
                title="写到这里了，会恢复到写入前"
                paths={paths("written")}
              />
            )}
            <Paths title="后来又改过，原样留着" paths={changed} />
            <Paths title="被移走或换掉的文件夹" paths={data.moved} />
            {!!changed.length && (
              <p>
                {data.moved?.length
                  ? "放回原来的文件夹再核对一次，就能一起恢复。"
                  : "要一起恢复，先把文件改回去，再重新核对。留下的改动稍后可以在这里处理。"}
              </p>
            )}
            {!!paths("not_written").length && (
              <Fold title="还没写到的不用动">
                <Paths paths={paths("not_written")} title="没写过的文件" />
              </Fold>
            )}
            {!!data.effects?.length && (
              <Reused>
                <Effects effects={data.effects} />
              </Reused>
            )}
          </>
        )}
      </Body>
      {data?.plan && (
        <Actions method="local.recover">
          <Button disabled={busy || loading} onClick={reload}>
            重新核对
          </Button>
          <Button
            kind="pri"
            disabled={busy || loading || !!error}
            onClick={() =>
              local.run<Settled>(
                "local.recover",
                { plan: data.plan },
                (done) => (
                  <>
                    <p>
                      {done.finished
                        ? "补好了记录，没有改文件。"
                        : `恢复了 ${done.restored.length} 个文件。`}
                    </p>
                    <Paths title="恢复到写入前" paths={done.restored} />
                    <Paths title="保留了这些本机改动" paths={done.kept} />
                  </>
                ),
              )
            }
          >
            {data.complete
              ? "补上记录"
              : changed.length
                ? "恢复其他的，留着改过的"
                : "恢复到写入前"}
          </Button>
        </Actions>
      )}
    </>
  );
}

type Fate = "keep" | "restore";
type Version = "edited" | "original";
type File = { path: string; canRestore: boolean; reason?: string };
export function Revert({
  batch,
  copies,
}: {
  batch: string;
  copies?: EditedCopy[];
}) {
  const { when, local, busy } = useDesk();
  const title = useConfigName();
  const { can } = useConnection();
  const [files, setFiles] = useState<File[]>([]);
  const [touched, setTouched] = useState<EditedCopy[]>([]);
  const [selected, choose] = useState<Record<string, Fate>>({});
  const [versions, select] = useState<Record<string, Version>>({});
  const by = (v: Fate) =>
    files
      .filter((f) => selected[f.path] === v)
      .map((f) => f.path)
      .sort();
  const keep = by("keep"),
    restore = by("restore");
  const choices = touched
    .filter((t) => versions[t.link])
    .map((t) => [t.link, versions[t.link]]);
  const params = {
    batch,
    ...(keep.length && { keep }),
    ...(restore.length && { restore }),
    ...(choices.length && { copies: Object.fromEntries(choices) }),
  };
  const { data, error, loading, reload } = useLoad(
    can("local.takeover_revert_preview") === "ready"
      ? JSON.stringify([when, params])
      : null,
    () =>
      patient(() =>
        call<RevertPreview>("local.takeover_revert_preview", params),
      ),
  );
  useEffect(() => {
    if (error instanceof ServiceError && error.code === "invalid_params") {
      choose({});
      select({});
    }
    if (!data) return;
    setFiles((old) =>
      data.external_conflicts.map((path) => ({
        path,
        canRestore: !!data.restorable?.includes(path),
        reason:
          data.unwritable?.find((r) => r.path === path)?.reason ??
          (selected[path] === "keep"
            ? old.find((r) => r.path === path)?.reason
            : undefined),
      })),
    );
    setTouched(data.edited_copies ?? []);
  }, [data, error]);
  const available =
    !copies ||
    data?.edited_copies?.some((e) => copies.some((c) => c.link === e.link));
  const submit = () =>
    data &&
    local.run<Reverted>(
      "local.takeover_revert",
      { ...params, plan: data.plan },
      (done) => (
        <>
          <p>
            已全部还原，恢复了 {done.restored_paths.length} 个文件。备份还在{" "}
            <PathText path={done.backup_preserved} />
          </p>
          <Paths title="这些保留现状，以后不自动写" paths={done.kept_paths} />
          {done.replaced?.map((f) => (
            <p key={f.path}>
              <PathText path={f.path} /> 已换回交接前的
              {f.backup && (
                <>
                  ，换掉的内容在 <PathText path={f.backup} />
                </>
              )}
            </p>
          ))}
          {!!data.gives_back?.length && (
            <p>
              {data.gives_back.map(title).join("、")}{" "}
              等重新写入或交接后再自动写。
            </p>
          )}
          {done.apply?.error && (
            <p>
              已还原，本机还没跟上库里的最新版本。下次同步会再试。
              <Said text={done.apply.error.message} />
            </p>
          )}
        </>
      ),
    );
  return (
    <>
      <Can method="local.takeover_revert_preview" />
      {loading && <Bones rows={2} />}
      {!!error && (
        <Reused>
          <ErrorNotice error={error} retry={reload} retryLabel="重新预览" />
        </Reused>
      )}
      {copies && data && !available && (
        <p>这次能还原的批次不包括这些副本，不能用它覆盖副本。</p>
      )}
      {(!copies || available || loading) && (
        <>
          <p>这次会全部还原到交接之前。保留现状的文件以后不自动写。</p>
          <div className="todo-restore">
            {files.map((f) => (
              <section
                key={f.path}
                aria-label={oneLine(f.path)}
                className="todo-file"
              >
                <PathText path={f.path} />
                {f.reason && <Said text={f.reason} />}
                <Choice
                  name={f.path}
                  title="保留现状"
                  disabled={busy}
                  checked={selected[f.path] === "keep"}
                  onChange={() => choose({ ...selected, [f.path]: "keep" })}
                />
                {f.canRestore && !f.reason && (
                  <Choice
                    name={f.path}
                    title="先备份，再恢复到交接前"
                    disabled={busy}
                    checked={selected[f.path] === "restore"}
                    onChange={() =>
                      choose({ ...selected, [f.path]: "restore" })
                    }
                  />
                )}
              </section>
            ))}
            {touched.map((t) => (
              <section
                key={t.link}
                aria-label={oneLine(t.link)}
                className="todo-file"
              >
                <p>
                  原来的链接 <PathText path={t.link} />
                </p>
                <p>
                  交接时留下的副本 <PathText path={t.copy} />
                </p>
                <p className="mid">
                  改过的文件 {t.files.map(oneLine).join("、")}
                </p>
                <Choice
                  name={t.link}
                  title="留改过的"
                  checked={versions[t.link] === "edited"}
                  disabled={busy}
                  onChange={() => select({ ...versions, [t.link]: "edited" })}
                />
                <Choice
                  name={t.link}
                  title="用原来的，改过的那份留在原处"
                  checked={versions[t.link] === "original"}
                  disabled={busy}
                  onChange={() => select({ ...versions, [t.link]: "original" })}
                />
              </section>
            ))}
          </div>
          {data && (
            <>
              <Paths title="先恢复上次写到一半的文件" paths={data.taken_back} />
              <Paths
                title="恢复到交接前"
                paths={data.restore_paths.filter(
                  (p) => !data.fixed_links?.includes(p),
                )}
              />
              <Paths title="已经恢复" paths={data.already_restored} />
              <Paths title="保留现状" paths={data.kept} />
              <Paths
                title="改为指向固定副本，不再跟着同步"
                paths={data.fixed_links}
              />
              {!!data.gives_back?.length && (
                <p>
                  {data.gives_back.map(title).join("、")}{" "}
                  先不自动写，重新写入或交接后恢复。库里照常同步。
                </p>
              )}
              {data.read_along?.map((s) => (
                <p key={s}>
                  <Said text={s} />
                </p>
              ))}
              {data.legacy_entries_to_restore.map((e) => (
                <p key={e.id}>会重新启用 {oneLine(e.name)}</p>
              ))}
              {data.legacy_entries_manual.map((e) => (
                <p key={e.id}>{oneLine(e.name)} 要你自己启动。</p>
              ))}
              {!!data.effects.length && (
                <Reused>
                  <Effects effects={data.effects} />
                </Reused>
              )}
              <Can method="local.takeover_revert">
                <div className="line">
                  <Button disabled={busy || loading} onClick={reload}>
                    重新核对
                  </Button>
                  <Button
                    kind="pri"
                    icon="finger"
                    disabled={busy || loading || !!error || !data.ready}
                    onClick={submit}
                  >
                    接着还原
                  </Button>
                </div>
              </Can>
            </>
          )}
        </>
      )}
    </>
  );
}
