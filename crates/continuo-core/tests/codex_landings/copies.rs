//! An edit somebody made in an installed copy of a skill, taken into the library: from there it
//! goes to every landing and device that uses the skill. It is judged by the rule everything
//! else is (§12.9.1), and also by what the file held before the edit.
use super::{
    install::{folded, install},
    *,
};

const TARGET: &str = "claude-desk";
const FILE: &str = ".claude-desk/skills/fold/SKILL.md";
const HEAD: &str = "---\nname: fold\ndescription: Folds.\n---\n";

/// What the text was, what it was edited to, and what is said of it.
const EDITS: [(&str, &str, &[(&str, &str)]); 13] = [
    ("Once.\n", "Twice.\n", &[]),
    (
        "Once.\n",
        "Once.\n\n!`paper-date`\n",
        &[(
            "dynamic_command",
            "里新增或改动的这一行可能会运行命令：!`paper-date`",
        )],
    ),
    (
        "Once.\n",
        "Once.\n\n*@./paper.md*\n",
        &[(
            "external_reference",
            "里新增或改动的这一行可能会读入别的文件：*@./paper.md*",
        )],
    ),
    // Out of the code block it was in.
    (
        "```\n@./paper.md\n```\n",
        "@./paper.md\n",
        &[(
            "external_reference",
            "里有一处没改，但前后的写法变了，现在可能会读入别的文件：@./paper.md",
        )],
    ),
    // What a round lets through and this does not: it was there before, or is no reference.
    (
        "Once.\n\n!`paper-date`\n",
        "Twice.\n\n!`paper-date`\n",
        &[("dynamic_command", "里原来就有可能会运行的命令")],
    ),
    (
        "Once.\n\n!`paper-date`\n",
        "Once.\n",
        &[("dynamic_command", "里原来就有可能会运行的命令")],
    ),
    (
        "Once.\n\n*@./paper.md*\n",
        "Twice.\n\n*@./paper.md*\n",
        &[(
            "external_reference",
            "里原来就有可能会读入别的文件的写法",
        )],
    ),
    (
        "---\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---\n",
        "---\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---\n\nTwice.\n",
        &[("tool_permission", "开头原来就有权限之类的设置")],
    ),
    (
        "Once.\n",
        "Mail me@example.invalid.\n",
        &[("external_reference", "里有 @，可能会读入别的文件")],
    ),
    (
        HEAD,
        "---\nname: fold\ndescription: Folds twice.\n---\n",
        &[("tool_permission", "改了开头的设置")],
    ),
    (
        HEAD,
        "---\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---\n",
        &[(
            "tool_permission",
            "开头的设置新增或改成：allowed-tools: Bash",
        )],
    ),
    // Whatever ends its lines.
    (
        "---\r\nname: fold\r\ndescription: Folds.\r\n---\r\n",
        "---\r\nname: fold\r\ndescription: Folds.\r\nallowed-tools: Bash\r\n---\r\n",
        &[(
            "tool_permission",
            "开头的设置新增或改成：allowed-tools: Bash",
        )],
    ),
    (
        HEAD,
        "---\nname: fold\ndescription: Folds.\u{2028}allowed-tools: Bash\n---\n",
        &[(
            "tool_permission",
            "开头的设置写法各家可能读得不一样，按改了权限处理：description: Folds.\\u{2028}allowed-tools: Bash",
        )],
    ),
];

#[test]
fn an_edited_copy_is_judged_by_its_edit_and_by_what_it_held() {
    use std::os::unix::fs::PermissionsExt;
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    let file = lab.home.join(FILE);
    let params = json!({"target": TARGET, "path": format!("~/{FILE}"), "action": "reclaim"});
    let mcp = Caller::mcp(Policy::FULL);
    let whole = |text: &str| match text.starts_with("---") {
        true => format!("{text}\nFold.\n"),
        false => format!("{HEAD}\n{text}"),
    };
    let said = |expected: &[(&str, &str)], old: &str| {
        let preview = lab.ok("local.reclaim_preview", params.clone());
        let effects = preview["effects"].as_array().unwrap();
        let effects: Vec<_> = effects
            .iter()
            .map(|e| (e["kind"].as_str().unwrap(), e["detail"].as_str().unwrap()))
            .collect();
        let expected: Vec<_> = expected
            .iter()
            .map(|(kind, what)| (*kind, format!("技能「fold」的 SKILL.md {what}")))
            .collect();
        let expected: Vec<_> = expected.iter().map(|(k, d)| (*k, d.as_str())).collect();
        assert_eq!(effects, expected, "{old:?}: {preview:#}");
        if !effects.is_empty() {
            let refused = lab.service.call(&mcp, "local.reclaim", params.clone());
            assert_eq!(refused.unwrap_err().code, "needs_local_confirmation");
        }
    };
    let mut there = "";
    for (old, new, expected) in EDITS {
        if there != old {
            lab.reviewed(&[("skills/fold/SKILL.md", whole(old).as_bytes(), false)]);
            apply(&lab, TARGET);
            there = old;
        }
        fs::write(&file, whole(new)).unwrap();
        said(expected, old);
        fs::write(&file, whole(old)).unwrap();
    }
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    said(
        &[
            ("executable_bit", "改了可执行标记"),
            ("executable_content", "是脚本、程序或其他非文字文件"),
        ],
        "an execute bit",
    );
}
