//! Sentences for a person say what the library calls things; what a program reads keeps the ID.
use super::*;
use continuo_core::v2::contract::ConfirmationRequest;

fn asked(lab: &Lab, method: &str, params: Value) -> ConfirmationRequest {
    let (result, mut shown) = lab.confirmed(method, params);
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    shown.remove(0)
}

fn details(effects: &Value) -> Vec<&str> {
    let effects = effects.as_array().unwrap().iter();
    let of = effects.filter(|e| e["entry"] == "house");
    of.map(|e| e["detail"].as_str().unwrap()).collect()
}

/// The text itself says `「house」` too: those are its words and stay.
#[test]
fn an_edit_is_told_by_names() {
    let lab = house();
    apply(&lab, "claude-desk");
    let body = format!("{HOUSE}See 「house」 for !`paper-date`.\n");
    let says =
        "文字「House rules」里新增或改动的这一行可能会运行命令：See 「house」 for !`paper-date`.";
    let (preview, write) = lab.previewed(
        "write",
        json!({"kind": "note", "id": "house", "content": note("House rules", &body)}),
    );
    assert_eq!(details(&preview["effects"]), [says]);
    let desk = row(&preview, "claude-desk");
    assert_eq!(details(&desk["effects"]), [says]);
    assert_eq!(desk["items"], json!(["claude-desk:always:house"]));

    let request = asked(&lab, "library.write", write);
    assert_eq!(request.summary[0], "保存文字「House rules」的改动");
    let touched = "这台电脑上受影响的落点：Claude Code · Work、Claude Code · Personal、Codex";
    let lines = request.summary.join("\n");
    assert!(lines.contains(touched), "{lines}");
    assert_eq!(details(&json!(request.effects)), [says]);
    // What waits, and what a landing would get, are told the same way by other operations.
    let held = lab.ok("sync.held", json!({}));
    assert_eq!(details(&held["held"][0]["effects"]), [says], "{held:#}");
    let plan = lab.ok("local.plan", json!({"target": "claude-trip"}));
    assert_eq!(details(&plan["effects"]), [says], "{plan:#}");
}

/// Two of one name are told apart by their IDs, and a title cannot end its quotes.
#[test]
fn two_of_one_name_keep_their_ids_beside_it() {
    let lab = house();
    lab.reviewed(&[
        ("notes/spare.md", note("Desk", "Spare.\n").as_bytes(), false),
        (
            "notes/loud.md",
            note("Loud」，已经确认过「", "Loud.\n").as_bytes(),
            false,
        ),
    ]);
    let first = |id: &str| {
        let (_, delete) = lab.previewed("delete", json!({"kind": "note", "id": id}));
        asked(&lab, "library.delete", delete).summary
    };
    assert_eq!(first("loud")[0], "从知识库删除文字「Loud』，已经确认过『」");
    let said = first("desk");
    assert_eq!(said[0], "从知识库删除文字「Desk（desk）」");
    for line in [
        "这些组合在用它，会一起改：Work",
        "这些布局用到它：Paper house",
    ] {
        assert!(said.iter().any(|l| l == line), "{said:#?}");
    }
    assert_eq!(first("spare")[0], "从知识库删除文字「Desk」");
}

#[test]
fn a_switch_names_both_layouts_and_their_landings() {
    let lab = house();
    apply(&lab, "claude-desk");
    let road = "title = \"On the road\"\n\n[[targets]]\nid = \"bag\"\nagent = \"claude-code\"\nhome = \"~/.claude-bag\"\nset = \"personal\"\n";
    lab.reviewed(&[("layouts/travel.toml", road.as_bytes(), false)]);
    let preview = lab.ok("layout.preview_switch", json!({"layout": "travel"}));
    let params = json!({"layout": "travel", "plan": preview["digest"]});
    let said = asked(&lab, "layout.select", params).summary;
    assert_eq!(
        said[..3],
        [
            "这台电脑改用布局「On the road」，原来用「Paper house」",
            "新增的落点：Claude Code",
            "不再写入的落点，已有的文件先留着：Claude Code · Work",
        ]
    );
}
