import type { Adapter } from "./api";
import { Icon } from "./ui";
import claude from "./assets/agent-logos/claude-code.svg?url";
import codex from "./assets/agent-logos/codex.svg?url";
import hermes from "./assets/agent-logos/hermes.png?url";

// Visual identity only. Adapter behavior and capabilities come from continuo-core.
const logos: Record<string, string> = { "claude-code": claude, codex, hermes };

export function AgentLogo({
  agent,
  size = 20,
}: {
  agent: string;
  size?: number;
}) {
  return logos[agent] ? (
    <img
      className={`agent-logo agent-logo-${agent}`}
      src={logos[agent]}
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
    />
  ) : (
    <Icon name="agents" size={size} />
  );
}

export function AgentPicker({
  adapters,
  value,
  onChange,
  disabled,
  label,
  inline = false,
}: {
  adapters: Adapter[];
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
  label: string;
  inline?: boolean;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className={`agent-picker ${inline ? "agent-picker-inline" : ""}`}
    >
      {adapters.map((agent) => (
        <button
          key={agent.id}
          type="button"
          aria-label={agent.name}
          aria-pressed={value === agent.id}
          title={agent.name}
          disabled={disabled}
          className={value === agent.id ? "selected" : ""}
          onClick={() => onChange(agent.id)}
        >
          <AgentLogo agent={agent.id} size={inline ? 18 : 22} />
          <span>{agent.name}</span>
        </button>
      ))}
    </div>
  );
}
