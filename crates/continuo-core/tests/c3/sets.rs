//! A release is bound to the way its connection comes to the landing: which sets list it there,
//! for which agents, and with which skills it runs. Whatever else a set has is none of its
//! business (docs/m1-interfaces.md §12.32).
use super::*;

const COMMON: &str = "sets/common.toml";
const OFFICE: &str = "sets/office.toml";
const LISTED: &str = "mcp=['archive']\n";
const NOTE: &str = "# Tidy\n\nPut the paper away.\n";
const FOLD: &str = "---\nname: fold\ndescription: Folds paper.\n---\nFold it.\n";
const OTHER: &str = "transport='http'\nurl='https://other.invalid/mcp'\n";

/// Released, with entries in the library that no set has yet.
fn released(mcp: &str) -> Rig {
    let a = Rig::init(mcp);
    a.change(&[
        ("notes/tidy.md", NOTE),
        ("skills/fold/SKILL.md", FOLD),
        ("mcp/other.toml", OTHER),
    ]);
    a.grant();
    a
}

#[test]
fn what_else_is_in_the_sets_ends_no_release() {
    let a = released(&http("paper"));
    let file = fs::read(a.file()).unwrap();
    for set in [
        "always=['tidy']\nmcp=['archive']\n",
        "title='Desk'\nmcp=['archive']\nskills=['fold']\n",
        "mcp=['other','archive']\n",
        "mcp=['archive','other']\n[only]\nmcp={other=['codex']}\n",
        "mcp=['archive']\n[[on_demand]]\nnote='tidy'\nwhen='tidying up'\n",
        LISTED,
    ] {
        a.change(&[(COMMON, set)]);
        assert_eq!(a.status(), Status::Granted, "{set}");
    }
    // A set this landing does not have, even one with the connection.
    a.change(&[(OFFICE, LISTED)]);
    assert_eq!(a.status(), Status::Granted);
    assert_eq!(fs::read(a.file()).unwrap(), file);
}

/// Every one of these ends the release, also when nothing looked in between and it is as it was.
#[test]
fn a_connection_that_comes_another_way_is_released_anew() {
    let a = released(&http("paper"));
    let office = format!("{}set='office'\n", layout("desk"));
    let ends = |what: &str, steps: &[&[(&str, &str)]]| {
        assert_eq!(a.status(), Status::Granted, "{what}");
        for edits in steps {
            a.change(edits);
        }
        assert_eq!(a.status(), Status::Pending, "{what}");
        a.grant();
    };
    let out: &[(&str, &str)] = &[(COMMON, "always=['tidy']\n")];
    let again: &[(&str, &str)] = &[(COMMON, LISTED)];
    ends("out of the set and in again", &[out, again]);
    let only = "mcp=['archive']\n[only]\nmcp={archive=['lab']}\n";
    ends("only for some agents", &[&[(COMMON, only)]]);
    let more = "mcp=['archive']\n[only]\nmcp={archive=['codex','lab']}\n";
    ends("for one more agent", &[&[(COMMON, more)]]);
    ends("for all agents", &[again]);
    // The landing gets a set of its own, which is a change of the layout.
    ends(
        "a persona",
        &[&[(OFFICE, "always=['tidy']\n"), (LAYOUT, &office)]],
    );
    a.change(&[(OFFICE, "always=['tidy']\nskills=['fold']\n")]);
    ends("the other set lists it too", &[&[(OFFICE, LISTED)]]);
    ends("only the other set lists it", &[&[(COMMON, "")]]);
    let back: &[(&str, &str)] = &[(OFFICE, ""), (COMMON, LISTED)];
    ends("the set of everybody lists it", &[back]);
    // Another set becomes the one of everybody.
    let header = fs::read_to_string(a.root.join("continuo.toml")).unwrap();
    let named = header.replace("\"common\"", "\"base\"");
    assert_ne!(named, header);
    let base: &[(&str, &str)] = &[("sets/base.toml", LISTED), ("continuo.toml", &named)];
    ends("another common set", &[base]);
    a.change(&[(COMMON, "always=['tidy']\n")]);
    assert_eq!(a.status(), Status::Granted, "a set nobody has any more");
}
