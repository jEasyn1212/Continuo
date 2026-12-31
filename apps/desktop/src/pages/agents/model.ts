import {
  byWaiting,
  sharersOf,
  call,
  useAgents,
  useConnection,
  useShell,
} from "../../common";
import {
  useComposition,
  useConfigs,
  useHeld,
  useMachine,
  useRefresh,
  useTodos,
} from "../../data";
import { useKept } from "../../common/entry/reading";
import {
  declinedAt,
  editsOf,
  givenBack,
  heldOf,
  notStarted,
  ownOf,
  READING,
  regionsOf,
  stateOf,
  stoppedOf,
  unfinished,
  UNREAD,
  UNREADABLE,
  unreadableOf,
} from "../../common/machine/states";
import type { Receipt } from "../../common/machine/types";

export function useReceipts(target?: string) {
  const { can } = useConnection(),
    { when } = useRefresh();
  const { data } = useMachine();
  const ready =
    !!data && !unfinished(data) && can("local.receipts") === "ready";
  return useKept(
    ready ? JSON.stringify(["receipts", target]) : null,
    when,
    () =>
      call<{ receipts: Receipt[] }>("local.receipts", target ? { target } : {}),
  );
}

export function useOverview() {
  const registry = useAgents();
  const { configs, known } = useConfigs();
  const machine = useMachine(),
    composition = useComposition(),
    held = useHeld();
  const { sync, syncError } = useShell();
  const { when, busy, refresh } = useRefresh();
  const { items, unread, count } = useTodos();
  const status = machine.data;
  const stuck = unfinished(status);
  const sorted = byWaiting(held.data?.held, held.data?.code_changes);
  const failed = !!(
    machine.error ||
    registry.layoutsError ||
    held.error ||
    syncError
  );
  // 和停着的那份共用一个文件夹的，跟着它停。
  const unreached = [
    ...(sync?.last_error?.landings ?? []),
    ...sharersOf(held.data?.held),
  ];
  const reading =
    !known || registry.loading || machine.loading || count === null;
  const targets = known ? (registry.layout?.targets ?? []) : [];
  const rows = targets.map((landing) => {
    const { id } = landing;
    const config = configs.find((c) => c.id === id)!;
    const wanted = composition.data?.targets.find((c) => c.target === id);
    const row = status?.targets.find((t) => t.target === id);
    const unavailable = status?.unavailable.find((u) => u.target === id);
    const repair = unavailable?.error.details?.reapply === true;
    const fresh =
      landing.status.state === "ready" &&
      !unavailable &&
      !row?.abandoned &&
      !stuck &&
      notStarted(status, id);
    const back = givenBack(status, id);
    const regions = fresh || row?.abandoned ? [] : regionsOf(status, id);
    const pending = heldOf(status, id, sync?.held);
    const here = (h: { item: string }) => pending.includes(h.item);
    const version = sorted.version.filter((h) => here(h) && !h.tied);
    const tied = [...sorted.version, ...sorted.parked].filter(
      (h) => here(h) && h.tied,
    );
    const stopped = stoppedOf(status, id);
    const edits = editsOf(regions, pending);
    const state = stateOf(
      landing,
      status,
      machine.loading ? READING : machine.error ? UNREADABLE : UNREAD,
      sync?.held,
      held.data,
      sync?.declined,
      unreached,
    );
    const due = items.filter(
      (t) =>
        t.configs.includes(id) ||
        (t.kind === "keys" && t.rows.some((k) => k.row?.with.includes(id))) ||
        t.kind === "cut" ||
        t.kind === "lost" ||
        t.kind === "revert" ||
        t.kind === "damaged" ||
        (t.kind === "left" && t.target === id),
    );
    const exposed =
      status?.readable_by_others?.paths.filter((p) =>
        regions.some((r) => r.region.path === p),
      ) ?? [];
    const own = ownOf(status, id),
      declined = declinedAt(sync?.declined, id),
      broken = unreadableOf(status, id);
    const writable =
      !!status &&
      !failed &&
      !stuck &&
      !status.takeover?.lost &&
      !sync?.damaged &&
      !row?.abandoned &&
      landing.status.state === "ready" &&
      (!unavailable || repair) &&
      !stopped &&
      !edits.length &&
      (repair || fresh || !pending.length);
    const settled =
      !repair &&
      !back &&
      !fresh &&
      regions.every((r) => r.status === "clean" || r.status === "kept");
    const missing = !!(
      unread.length ||
      failed ||
      !status ||
      !wanted ||
      wanted.error ||
      composition.error ||
      count === null
    );
    const same =
      !missing &&
      !due.length &&
      !exposed.length &&
      !row?.manual_steps?.length &&
      state.text === "一致" &&
      !row?.kept_packages?.length;
    const stateText =
      state.text === "一致"
        ? missing
          ? "还没读全"
          : exposed.length
            ? "文件权限需要收紧"
            : row?.manual_steps?.length
              ? "还有几步要手动做"
              : "已写入"
        : state.text === "冻结中"
          ? "先用旧的"
          : state.text.replace("已退回接管", "已还原").replace("接管", "交接");
    const keyCount = due.flatMap((t) =>
      t.kind === "keys"
        ? t.rows.filter(
            (k) =>
              k.group !== "unsure" &&
              (k.target === id || k.row?.with.includes(id)),
          )
        : [],
    ).length;
    const text = due.length
      ? due.length === 1
        ? keyCount
          ? `${keyCount} 条连接要用密钥`
          : due[0].title
        : keyCount
          ? `${due.length - 1} 件待处理，${keyCount} 条连接要用密钥`
          : `${due.length} 件等你处理`
      : stateText;
    return {
      pendingCount: due.length + (keyCount ? keyCount - 1 : 0),
      id,
      config,
      landing,
      row,
      wanted,
      regions,
      repair,
      stopped,
      exposed,
      version,
      tied,
      edits,
      own,
      broken,
      declined,
      pending,
      barred: unreached.some((l) => l.target === id),
      unavailable,
      back,
      fresh,
      writable,
      settled,
      state,
      text,
      same,
      due,
      missing,
    };
  });
  return {
    rows,
    registry,
    machine,
    composition,
    held,
    when,
    refresh,
    busy,
    reading,
    failed,
    stuck,
    unread,
    sync,
    syncError,
  };
}
export type Overview = ReturnType<typeof useOverview>;
export type Profile = Overview["rows"][number];
