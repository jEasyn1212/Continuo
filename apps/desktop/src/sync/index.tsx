import { useCallback, useEffect, useState } from "react";
import {
  call,
  desktopAvailable,
  ErrorNotice,
  lastCheck,
  onChecked,
  Page,
  patient,
  Reload,
  Tabs,
  useAgents,
  useConnection,
  useLoad,
  useShell,
  type LocalStatus,
} from "../common";
import { Devices } from "./Devices";
import {
  readHeld,
  waitingCounts,
  type DeviceList,
  type SecretList,
  type Status,
} from "../common/sync/model";
import { Overview, type TabId } from "./Overview";
import { Records } from "./Records";
import { Waiting } from "./Waiting";
import "./sync.css";

/**
 * 同步: what is where, running a sync, and everything that waits for the person. Each tab stays
 * mounted, so a half-made choice or the result of the last step survives looking elsewhere.
 */
export function SyncPage() {
  const { sync, syncError, refresh, refreshing, part } = useShell();
  const status: Status | null = sync;
  const { layout } = useAgents();
  const { can } = useConnection();
  const [tab, setTab] = useState<TabId>("overview");
  const [openedFor, setOpenedFor] = useState<typeof part>();
  if (part !== openedFor) {
    setOpenedFor(part);
    const place = part?.id;
    setTab(place === "waiting" || place === "records" ? place : "overview");
  }
  const local = useLoad(
    layout && can("local.status") === "ready"
      ? `${layout.id}@${sync?.head}`
      : null,
    () => patient(() => call<LocalStatus>("local.status")),
  );
  const held = useLoad(can("sync.held") === "ready" ? "held" : null, readHeld);
  const devices = useLoad(
    can("device.list") === "ready" ? "devices" : null,
    () => patient(() => call<DeviceList>("device.list")),
  );
  const secrets = useLoad("secrets", () =>
    patient(() => call<SecretList>("secret.list")),
  );
  const last = useLoad(desktopAvailable ? "last" : null, lastCheck);
  const reloads = [local, held, devices, secrets, last].map((p) => p.reload);
  const again = useCallback(() => {
    for (const reload of reloads) reload();
  }, reloads);
  // What the App fetched by itself; the shell reads the state again for every page.
  useEffect(() => onChecked(again), [again]);
  const reread = () => {
    refresh();
    again();
  };

  const counts = status && waitingCounts(status, held.data);
  // No number that changes as soon as the list is there.
  const known = !!counts || !held.loading;
  const waiting =
    status && known
      ? status.conflicts.length +
        (counts?.times ?? 0) +
        (status.summary ? 1 : 0)
      : 0;
  const keys =
    (devices.data?.review ? 1 : 0) + (devices.data?.pending?.length ?? 0);
  const count = (label: string, n: number) => (n ? `${label} (${n})` : label);
  const shared = {
    held: held.data,
    error: held.error,
    loading: held.loading,
    reread,
  };
  const panels: [TabId, React.ReactNode][] = status
    ? [
        [
          "overview",
          <Overview
            status={status}
            local={local.data}
            held={held.data}
            loading={held.loading}
            devices={devices.data}
            last={last.data ?? null}
            openTab={setTab}
            reread={reread}
          />,
        ],
        ["waiting", <Waiting status={status} {...shared} />],
        ["records", <Records status={status} {...shared} />],
        [
          "devices",
          <Devices devices={devices} secrets={secrets} reread={reread} />,
        ],
      ]
    : [];
  return (
    <Page
      title="同步"
      help="改动先存在本机，再推到你自己的私有 Git 仓库，别的电脑从那里取。"
      actions={
        <Reload
          loading={
            refreshing || local.loading || held.loading || devices.loading
          }
          onClick={reread}
        />
      }
      tabs={
        <Tabs
          label="同步的内容"
          value={tab}
          onChange={setTab}
          items={[
            { value: "overview", label: "概览" },
            { value: "waiting", label: count("等你处理", waiting) },
            {
              value: "records",
              label: count("记录", status?.notices.length ?? 0),
            },
            { value: "devices", label: count("设备与密钥", keys) },
          ]}
        />
      }
    >
      {!!syncError && <ErrorNotice error={syncError} />}
      {panels.map(([id, content]) => (
        <div key={id} className="sync-tab" role="tabpanel" hidden={id !== tab}>
          {content}
        </div>
      ))}
    </Page>
  );
}
