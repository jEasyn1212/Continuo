import {
  call,
  useAgents,
  useConnection,
  useShell,
  type LocalStatus,
  type TakenOver,
} from "../../common";
import { Bones } from "../../design";
import { useFresh, useKept } from "../../onboarding/steps";
import { Body, Now } from "./parts";

/** 换没换过：换完那一下的结果，或者服务说这台电脑正由 Continuo 写。 */
export function useTaken(result: TakenOver | undefined) {
  const { sync } = useShell();
  const { layout } = useAgents();
  const { can } = useConnection();
  const status = useFresh(
    layout && sync && can("local.status") === "ready"
      ? `${layout.id}@${sync.head}@${sync.checkout}@${!!result}`
      : null,
    () => call<LocalStatus>("local.status"),
  );
  const local = useKept(status.data);
  return {
    active: !!local?.takeover?.active,
    unknown: status.loading && !local,
  };
}
export const Reading = ({ title }: { title: string }) => (
  <Body title={title} bar={<Now>正在读…</Now>}>
    <Bones rows={6} cols />
  </Body>
);
