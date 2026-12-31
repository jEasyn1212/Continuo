import { useEffect, useRef, useState } from "react";
import { oneLine } from "../common/visible";
import { useConfigs, useLibrary, useTodos } from "../data";
import { Icon, type IconName } from "../design";
import { MAIN, settingsParts } from "./pages";
import { to, useGo } from "./route";

interface Found {
  address: string;
  icon: IconName;
  name: string;
  about: string;
  /** 看不见，但搜得到。 */
  also?: string;
}

/** ⌘K：按名字、用途、网址找，回车打开。没输入时先列待处理的和各份配置。 */
export function Palette({ onClose }: { onClose: () => void }) {
  const go = useGo();
  const { notes, skills, connections, ready, error } = useLibrary();
  const { configs } = useConfigs();
  const { items: todos } = useTodos();
  const [words, setWords] = useState("");
  const [at, setAt] = useState(0);
  const dialog = useRef<HTMLDialogElement>(null);
  const list = useRef<HTMLDivElement>(null);

  const entries = (
    [
      ["prompts", "prompt", notes],
      ["skills", "skill", skills],
      ["connections", "mcp", connections],
    ] as const
  ).flatMap(([page, icon, rows]) =>
    rows.map((row): Found => ({
      address: to(page, row.id),
      icon,
      name: oneLine(row.title),
      about: oneLine(
        row.description ?? row.sets.find((s) => s.when)?.when ?? "",
      ),
      also: row.id,
    })),
  );
  const first: Found[] = [
    ...todos.map((t) => ({
      address: to("todo", t.id),
      icon: "todo" as const,
      name: t.title,
      about: t.from,
      also: "待处理",
    })),
    ...configs.map((c) => ({
      address: to("agents", c.id),
      icon: "agent" as const,
      name: c.name,
      about: "",
      also: c.id,
    })),
  ];
  const places: Found[] = [
    ...MAIN.map(({ id, title, icon }) => ({
      address: to(id),
      icon,
      name: title,
      about: "",
    })),
    ...settingsParts.map(({ id, title, also }) => ({
      address: to("settings", id),
      icon: "settings" as const,
      name: title,
      about: "设置",
      also,
    })),
  ];
  const wanted = words.trim().toLowerCase();
  const has = ({ name, about, also = "" }: Found) =>
    `${name}\0${about}\0${also}`.toLowerCase().includes(wanted);
  const starts = (one: Found) =>
    Number(one.name.toLowerCase().startsWith(wanted));
  const found = (
    wanted
      ? [...entries, ...first, ...places]
          .filter(has)
          .sort((a, b) => starts(b) - starts(a))
      : first
  ).slice(0, 40);
  const chosen = Math.min(at, found.length - 1);

  useEffect(() => {
    const previous = document.activeElement;
    const node = dialog.current!;
    // jsdom 没有 showModal。
    if (typeof node.showModal === "function") node.showModal();
    else node.setAttribute("open", "");
    node.querySelector("input")!.focus();
    return () => {
      if (typeof node.close === "function") node.close();
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, []);
  useEffect(() => {
    list.current
      ?.querySelector('[aria-selected="true"]')
      ?.scrollIntoView?.({ block: "nearest" });
  }, [chosen]);
  function open({ address }: Found) {
    onClose();
    void go(address);
  }

  return (
    <div className="ui">
      <dialog
        ref={dialog}
        className="modal palette"
        aria-label="找任何东西"
        onCancel={(event) => {
          event.preventDefault();
          onClose();
        }}
        onMouseDown={(event) =>
          event.target === event.currentTarget && onClose()
        }
        onKeyDown={(event) => {
          const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
          if (step) {
            event.preventDefault();
            setAt(Math.max(0, Math.min(found.length - 1, chosen + step)));
          }
          // 正在用输入法选字时，回车是给输入法的。
          if (
            event.key === "Enter" &&
            !event.nativeEvent.isComposing &&
            found[chosen]
          ) {
            event.preventDefault();
            open(found[chosen]);
          }
        }}
      >
        <input
          className="in"
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-found"
          aria-activedescendant={
            found[chosen] ? `palette-${chosen}` : undefined
          }
          aria-label="找任何东西"
          placeholder="名字、用途都行"
          value={words}
          onChange={(event) => {
            setWords(event.target.value);
            setAt(0);
          }}
        />
        <div
          ref={list}
          id="palette-found"
          className="res scroll"
          role="listbox"
          aria-label="结果"
        >
          {found.map((one, index) => (
            <button
              key={one.address}
              id={`palette-${index}`}
              type="button"
              className="row"
              role="option"
              tabIndex={-1}
              aria-selected={index === chosen}
              onMouseMove={() => index !== chosen && setAt(index)}
              onClick={() => open(one)}
            >
              <Icon name={one.icon} className="sub" />
              <span className="clip name-of">{one.name}</span>
              <span className="sub clip">{one.about}</span>
            </button>
          ))}
          {!found.length && (
            <p className="sub none-found">
              {ready
                ? `没有找到「${words.trim()}」。`
                : error
                  ? "内容没读出来，现在只找得到页面。"
                  : "还在读你的内容，读完就列出来。"}
            </p>
          )}
        </div>
      </dialog>
    </div>
  );
}
