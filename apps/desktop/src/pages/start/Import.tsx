import { useState, type ReactNode } from "react";
import { useAgents, useShell, type TakenOver } from "../../common";
import { finish, pause, useProgress } from "../../onboarding/progress";
import { useKept } from "../../onboarding/steps";
import { to, useGo } from "../../shell/route";
import { Done } from "./Done";
import { Reading, useTaken } from "./taken";
import { Frame } from "./parts";
import { PickStep } from "./Pick";
import { Place } from "./Place";
import { Switch } from "./Switch";

interface Props {
  onDone: () => void;
}

/** 从这台电脑开始：放在哪、挑内容、换过去。做到哪一步每次都问服务。 */
export function Import({ onDone }: Props) {
  const { sync } = useShell();
  const { layouts, loading } = useAgents();
  const go = useGo();
  const { progress, update } = useProgress("import");
  const [result, setResult] = useState<TakenOver>();
  const local = useTaken(result);
  const taken = !!result || local.active;
  const imported = progress.imported || layouts.length > 0;
  // 以前收没收过，读完「用哪一套」才知道。
  const known = !!useKept(!sync || !loading || imported ? true : undefined);
  const leave = () => {
    finish();
    onDone();
  };
  let at: number;
  let body: ReactNode;
  if (!sync || !(sync.remote || progress.remoteLater || imported)) {
    at = 1;
    body =
      sync && !known ? (
        <Reading title="先定个放东西的地方" />
      ) : (
        <Place
          progress={progress}
          update={update}
          onBack={() => void go(to("start"))}
        />
      );
  } else if (!imported) {
    at = 2;
    body = known ? (
      <PickStep
        progress={progress}
        update={update}
        onBack={sync.remote ? undefined : () => update({ remoteLater: false })}
        onSkip={leave}
      />
    ) : (
      <Reading title="挑要收进来的" />
    );
  } else if (!taken && !progress.takeoverLater) {
    at = 3;
    // 已经换过的电脑，计划读起来会像第一次，所以先问清楚。
    body = local.unknown ? (
      <Reading title="让 agent 换用这一份" />
    ) : (
      <Switch
        way="import"
        taken={false}
        progress={progress}
        update={update}
        onDone={setResult}
      />
    );
  } else {
    at = 4;
    body = (
      <Done
        way="import"
        progress={progress}
        update={update}
        result={result}
        taken={taken}
      />
    );
  }
  return (
    <Frame
      names={["放在哪", "挑内容", "换过去"]}
      at={at}
      leave={at > 3 ? "关掉" : "先关掉"}
      onLeave={at > 3 ? leave : () => void go(sync ? to("todo") : to("start"))}
    >
      {body}
    </Frame>
  );
}

/** 以后再收一批，或者接上新装的 agent：挑内容、换过去。 */
export function More({ onDone }: Props) {
  const go = useGo();
  const { progress, update } = useProgress("import_more");
  const [result, setResult] = useState<TakenOver>();
  const { active, unknown } = useTaken(result);
  const at = !progress.imported
    ? 1
    : !result && !progress.takeoverLater
      ? 2
      : 3;
  const leave = () => {
    finish();
    onDone();
  };
  return (
    <Frame
      names={["挑内容", "换过去"]}
      at={at}
      leave={at > 2 ? "关掉" : "先关掉"}
      onLeave={
        at > 2
          ? leave
          : () => {
              pause();
              void go(to("todo"));
            }
      }
    >
      {at === 1 ? (
        <PickStep more progress={progress} update={update} onSkip={leave} />
      ) : at === 2 ? (
        unknown ? (
          <Reading title="写进 agent" />
        ) : (
          <Switch
            way="more"
            taken={active}
            progress={progress}
            update={update}
            onDone={setResult}
          />
        )
      ) : (
        <Done
          way="more"
          progress={progress}
          update={update}
          result={result}
          taken={false}
        />
      )}
    </Frame>
  );
}
