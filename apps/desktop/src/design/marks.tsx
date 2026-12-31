import type { CSSProperties } from "react";
import product from "../../src-tauri/icons/icon.svg?url";
import claude from "../assets/agent-logos/claude-code.svg?url";
import codex from "../assets/agent-logos/codex.svg?url";
import { agentName } from "../common/agents";
// Hermes 原图是一张线很细的人像，缩到 14px 会糊。这是照它的轮廓另画的：齐刘海、发箍、脸。
import hermes from "./hermes-small.svg?url";
import { Icon } from "./Icon";

/** 产品图标，和 App 在访达里的是同一个。 */
export const Logo = () => <img className="logo" src={product} alt="" />;

const ART: Record<string, string> = { "claude-code": claude, codex, hermes };
/** 一家 agent 的图标，单色。这里没有图的 agent 用通用图标，别的都一样。 */
export function AgentMark({ agent, big }: { agent: string; big?: boolean }) {
  if (!ART[agent]) return <Icon name="agent" size={big ? "l" : "s"} />;
  return (
    <span
      className={big ? "ag big" : "ag"}
      style={{ "--art": `url("${ART[agent]}")` } as CSSProperties}
      aria-hidden="true"
    />
  );
}

export interface Given {
  agent: string;
  /** 给了这一家的哪几份，例如「工作」「个人」。只有一份的可以空着。 */
  uses: string[];
}
/** 「Claude Code（工作、个人），Codex（工作）」 */
export const givenText = (given: Given[]) =>
  given
    .map(({ agent, uses }) =>
      uses.length
        ? `${agentName(agent)}（${uses.join("、")}）`
        : agentName(agent),
    )
    .join("，") || "没给 agent";

/**
 * 谁在用：一家一格，按 `agents` 的顺序对齐成列。给了是实心格子加图标，没给是空格子。
 * `due`：这里有事等你处理，图标变红。`given` 是 `null`：还没读到，先留着位置。
 */
export function Reach({
  agents,
  given,
  due,
}: {
  agents: string[];
  given: Given[] | null;
  due?: boolean;
}) {
  if (!given)
    return (
      <span className="reach">
        {agents.map((agent) => (
          <span key={agent} />
        ))}
      </span>
    );
  const said = givenText(given);
  return (
    <span className="reach" title={said}>
      {agents.map((agent) =>
        given.some((g) => g.agent === agent) ? (
          <span key={agent} className={due ? "has due" : "has"}>
            <AgentMark agent={agent} />
          </span>
        ) : (
          <span key={agent} className="none" />
        ),
      )}
      <span className="vh">{said}</span>
    </span>
  );
}
/** 表头里对应的那一格：只有图标。 */
export const ReachHead = ({ agents }: { agents: string[] }) => (
  <span className="reach head" title={agents.map(agentName).join("、")}>
    {agents.map((agent) => (
      <span key={agent}>
        <AgentMark agent={agent} />
      </span>
    ))}
    <span className="vh">谁在用</span>
  </span>
);
