//! B5 regressions for native bytes and version gates shared by the first-party manifests.
use continuo_core::v2::{
    adapter::{
        manifest::version::{Version, VersionReq},
        transforms::structured,
    },
    contract::StructFormat::{self, Json, Toml, Yaml},
};
use serde_json::json;

const SERVER: &str = "/mcp_servers/archive";

fn same_bytes(format: StructFormat, original: &str) {
    let entry = structured::extract(format, original, SERVER)
        .unwrap()
        .unwrap();
    for (pointer, value) in [(SERVER, Some(&entry)), ("/mcp_servers/missing", None)] {
        assert_eq!(
            structured::apply(format, Some(original), pointer, value)
                .unwrap()
                .as_deref(),
            Some(original)
        );
    }
}

#[test]
fn json_noop_keeps_key_order_spacing_and_missing_final_newline() {
    same_bytes(
        Json,
        r#"{ "other": 2, "mcp_servers": { "archive": { "url":"paper", "enabled":true } } }"#,
    );
}

#[test]
fn yaml_noop_keeps_comments_quotes_and_flow_style() {
    same_bytes(
        Yaml,
        "# original\nmcp_servers:\n  archive: {url: 'paper', enabled: true} # local\n",
    );
}

#[test]
fn toml_noop_keeps_inline_comments_crlf_and_literal_strings() {
    same_bytes(
        Toml,
        "[mcp_servers.archive]\r\nurl = 'paper'  # local\r\nenabled=true",
    );
}

#[test]
fn changing_toml_server_keeps_key_decor_and_interleaved_tables() {
    let original = r#"# local settings
[mcp_servers.archive] # main
"url"  =   "old"    # keep url
enabled=true  # local switch
args = [ 'a', 'b' ] # unchanged

[mcp_servers.archive.http_headers] # first
X-Region = "east" # keep region

[projects.paper]
trust_level = 'trusted'

[mcp_servers.archive.env_http_headers] # last
X-Branch = 'BRANCH'
"#;
    let mut entry = structured::extract(Toml, original, SERVER)
        .unwrap()
        .unwrap();
    entry["url"] = json!("new");
    entry["http_headers"]["X-Region"] = json!("west");
    let updated = structured::apply(Toml, Some(original), SERVER, Some(&entry))
        .unwrap()
        .unwrap();
    assert_eq!(
        updated,
        original
            .replace("\"old\"", "\"new\"")
            .replace("\"east\"", "\"west\"")
    );
    same_bytes(Toml, &updated);
}

#[test]
fn inline_headers_and_profile_value_keep_their_decorations() {
    let original = "developer_instructions  =   \"first\" # work\n[mcp_servers.archive]\nhttp_headers = { X = \"old\", Y='keep' } # headers\n";
    let updated = structured::apply(
        Toml,
        Some(original),
        "/developer_instructions",
        Some(&json!("second")),
    )
    .unwrap()
    .unwrap();
    let updated = structured::apply(
        Toml,
        Some(&updated),
        "/mcp_servers/archive/http_headers/X",
        Some(&json!("new")),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        updated,
        original.replace("first", "second").replace("old", "new")
    );
}

#[test]
fn table_updates_still_remove_stale_keys_and_add_new_subtables() {
    let original =
        "[mcp_servers.archive]\ncommand = 'paper'\nargs = ['obsolete']\n[unrelated]\nlabel='ok'\n";
    let desired = json!({"url":"paper","http_headers":{"X-Branch":"west"}});
    let updated = structured::apply(Toml, Some(original), SERVER, Some(&desired))
        .unwrap()
        .unwrap();
    assert_eq!(
        structured::extract(Toml, &updated, SERVER).unwrap(),
        Some(desired)
    );
    assert!(updated.contains("[unrelated]\nlabel='ok'"));
    same_bytes(Toml, &updated);
}

#[test]
fn prerelease_requires_explicit_matching_and_valid_identifiers() {
    let release = VersionReq::parse("=0.177.4").unwrap();
    assert!(release.matches_str("v0.177.4+local.1"));
    assert!(!release.matches_str("0.177.4-rc.1"));
    assert!(!VersionReq::parse(">=0.170, <1")
        .unwrap()
        .matches_str("0.177.4-rc.1"));
    let rc = VersionReq::parse("=0.177.4-rc.1").unwrap();
    assert!(rc.matches_str("v0.177.4-rc.1+local"));
    for other in ["0.177.4", "0.177.4-rc.2", "0.177.4-rc", "0.177.4-RC.1"] {
        assert!(!rc.matches_str(other));
    }
    for malformed in [
        "0.177.4-",
        "0.177.4-rc..1",
        "0.177.4-rc.01",
        "0.177.4+",
        "0.177.4-a b",
    ] {
        assert!(Version::parse(malformed).is_none());
    }
    assert!(Version::parse("0.177.4-rc.2").unwrap() < Version::parse("0.177.4-rc.10").unwrap());
    assert!(Version::parse("0.177.4-rc.10").unwrap() < Version::parse("0.177.4").unwrap());
}

#[test]
fn changing_one_argument_keeps_crlf_comments_and_surrounding_whitespace() {
    let original = "[mcp_servers.archive]\r\nargs = [\r\n  'paper', # program\r\n  \"old\", # mode\r\n] # args";
    let next = json!({"args":["paper","new"]});
    let output = structured::apply(Toml, Some(original), SERVER, Some(&next))
        .unwrap()
        .unwrap();
    assert_eq!(output, original.replace("old", "new"));
    same_bytes(Toml, &output);
}

#[test]
fn empty_replacement_of_an_implicit_table_is_not_a_delete() {
    let original = "[mcp_servers.archive.http_headers]\nX = 'old'\n";
    let desired = json!({});
    let output = structured::apply(Toml, Some(original), SERVER, Some(&desired))
        .unwrap()
        .unwrap();
    assert_eq!(
        structured::extract(Toml, &output, SERVER).unwrap(),
        Some(desired)
    );
}
