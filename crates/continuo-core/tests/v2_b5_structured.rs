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

/// `text` with the parts between `«` and `»` left out, and `text` with them: what removing the
/// managed connection gives, and the file it is removed from.
fn removes(format: StructFormat, text: &str) {
    let original = text.replace(['«', '»'], "");
    let mut expected = String::new();
    for part in text.split('»') {
        expected.push_str(part.split('«').next().unwrap());
    }
    let left = structured::apply(format, Some(&original), SERVER, None)
        .unwrap_or_else(|e| panic!("{e}: {original}"))
        .unwrap();
    assert_eq!(left, expected, "{original}");
}

#[test]
fn removing_a_connection_leaves_every_other_byte_of_an_inline_yaml_table() {
    for text in [
        "# mine\nmcp_servers: { mine: { command: 'my-own' }«, archive: {\"url\": \"p\"}» } # belongs to me\nmodel: {a:   1}\n",
        "mcp_servers: {«archive: {url: p}, »mine: {command:   'q'}}\n",
        "mcp_servers: {«archive: {url: p}»}\n",
        // Commas, braces and comment signs inside quotes and plain text are not the table's.
        "mcp_servers: {mine: {command: 'it''s, }', \"x\": [1, {a: b}]}«, \"archive\": {url: http://a.b/c#d}», z: 'a, # b'} # z\n",
    ] {
        removes(Yaml, text);
        removes(Yaml, &text.replace('\n', "\r\n"));
    }
    // Over several lines, with comments of the person's own.
    let original = "mcp_servers: {\n  mine: {command: q}, # m\n  # above\n  archive: {url: p}, # a\n  z: {command: z} # z\n} # end\nmodel: 1\n";
    let left = structured::apply(Yaml, Some(original), SERVER, None)
        .unwrap()
        .unwrap();
    for kept in [
        "  mine: {command: q}",
        "# m\n",
        "# above\n",
        "  z: {command: z} # z\n} # end\nmodel: 1\n",
    ] {
        assert!(left.contains(kept), "{kept}: {left}");
    }
    assert!(!left.contains("archive"), "{left}");
}

#[test]
fn removing_a_connection_leaves_the_comments_and_spacing_around_it() {
    for text in [
        "mcp_servers:\n  mine: {command: 'q'} # q\n  # above\n«  archive:\n    url: p\n    args: []\n»\n  z:\n    command:   z\n",
        "mcp_servers:\r\n«  archive:\r\n    url: p\r\n»  mine: {command: 'q'} # x\r\n",
    ] {
        removes(Yaml, text);
    }
    for text in [
        "# mine\nmodel   = \"fictional\" # as it is\n\n[mcp_servers.mine] # keep\ncommand = 'my-own'\n«\n[mcp_servers.archive] # c\nurl   = 'p'\n\n[mcp_servers.archive.env]\nA='b'\n»\n# about paper\n[projects.paper] # x\ntrust_level = 'trusted'\n",
        "[mcp_servers]\nmine = { command = 'q' } # m\n# above\n«archive = { url = 'p' }\n»other = { command='x' }\n",
        "a = 1\r\n«[mcp_servers.archive]\r\nurl='p'\r\n»[b] # z\r\nc=2",
    ] {
        removes(Toml, text);
    }
}

#[test]
fn a_connection_that_cannot_be_taken_out_alone_is_refused() {
    for text in [
        "mcp_servers: {? archive : {url: p}, mine: {command: 'q'}} # m\n",
        "mcp_servers: &all {archive: {url: p}, mine: {command: 'q'}} # m\n",
        "mcp_servers:\n  ? archive\n  : {url: p}\n  mine: {command: 'q'} # m\n",
    ] {
        let refused = structured::apply(Yaml, Some(text), SERVER, None).unwrap_err();
        assert_eq!(refused.code, "blocked", "{text}");
        assert!(!refused.message.contains("mine"), "{refused}");
    }
}

/// A name may be spelled in more than one way. The member that has it is the one that changes:
/// a second one beside it would leave what stood there in the file.
#[test]
fn a_yaml_name_is_found_however_it_is_spelled() {
    let new = json!({"url": "https://a.invalid", "headers": {"A": "NEW"}});
    let blocks = " # c\n    url: p\n    headers:\n      A: OLD\n";
    for name in [
        "archive",
        "archive ",
        "'archive' ",
        "\"\\x61rchive\"",
        "\"arch\\u0069ve\" ",
        "&a archive",
        "!!str archive",
        "? archive\n  ",
    ] {
        for body in [blocks, " {url: p, headers: {A: OLD}} # c\n"] {
            for top in ["mcp_servers", "\"mcp\\x5fservers\" "] {
                let around = |member: &str| {
                    format!("k:   1\n{top}:\n  mine: {{command:   'q'}} # m\n{member}z:   'z'\n")
                };
                let text = around(&format!("  {name}:{body}"));
                let out = structured::apply(Yaml, Some(&text), SERVER, Some(&new));
                let out = out.unwrap().unwrap();
                assert!(!out.contains("OLD"), "{text}\n{out}");
                assert_eq!(
                    structured::extract(Yaml, &out, SERVER).unwrap().as_ref(),
                    Some(&new)
                );
                let (head, tail) = ("k:   1\n", "z:   'z'\n");
                assert!(out.starts_with(head) && out.ends_with(tail), "{out}");
                // Only the long form is written anew with the table around it.
                if !name.starts_with('?') {
                    assert!(out.contains("  mine: {command:   'q'} # m\n"), "{out}");
                    let gone = structured::apply(Yaml, Some(&text), SERVER, None);
                    let gone = gone.unwrap().unwrap();
                    assert!(!gone.contains("OLD") && !gone.contains("rchive"), "{gone}");
                    assert!(gone.contains("  mine: {command:   'q'} # m\n"), "{gone}");
                }
            }
        }
    }
}

/// Where one name stands twice the file is left alone, and the person is told where to look.
#[test]
fn a_yaml_table_with_one_name_twice_is_not_written() {
    let new = json!({"url": "https://a.invalid"});
    for (text, says) in [
        (
            "mcp_servers:\n  archive: {url: OLD}\n  archive : {url: p}\n",
            "「mcp_servers」里有两条「archive」",
        ),
        (
            "mcp_servers: {archive: {url: OLD}, \"\\x61rchive\": {url: p}}\n",
            "「mcp_servers」里有两条「archive」",
        ),
        (
            "mcp_servers:\n  mine: 1\n  archive: {url: p}\n  mine: 2\n",
            "「mcp_servers」里有两条「mine」",
        ),
        (
            "mcp_servers:\n  archive: {url: OLD}\nk: 1\nmcp_servers:\n  archive: {url: p}\n",
            "最外层有两个「mcp_servers」",
        ),
        (
            "? mcp_servers\n: archive: {url: OLD}\nk: 1\n",
            "改成「mcp_servers:」开头",
        ),
    ] {
        for value in [Some(&new), None] {
            let e = structured::apply(Yaml, Some(text), SERVER, value).unwrap_err();
            assert_eq!(e.code, "blocked");
            assert!(e.message.contains(says), "{e}");
            assert!(!format!("{e:?}").contains("OLD"), "{e:?}");
        }
        // What it holds already is not written.
        let held = structured::extract(Yaml, text, SERVER).unwrap();
        let left = structured::apply(Yaml, Some(text), SERVER, held.as_ref()).unwrap();
        assert_eq!(left.as_deref(), Some(text));
    }
    // Elsewhere it is none of our business.
    let text = "d: {a: 1, a: 2}\nq: 1\nq: 2\nmcp_servers: {archive: {url: OLD}}\n";
    let out = structured::apply(Yaml, Some(text), SERVER, Some(&new)).unwrap();
    let out = out.unwrap();
    assert!(out.starts_with("d: {a: 1, a: 2}\nq: 1\nq: 2\n") && !out.contains("OLD"));
}

/// Whatever way a member is taken out, the result is held against the file: a line break, a
/// value or the layout of anything else that would change along leaves the file as it is.
#[test]
fn a_removal_that_would_change_anything_else_is_refused() {
    let refused = |format, text: &str, at: &str| {
        let refused = structured::apply(format, Some(text), at, None).unwrap_err();
        assert_eq!(refused.code, "blocked", "{text}");
        assert!(
            refused.message.contains("original file retained"),
            "{refused}"
        );
    };
    let table = "mcp_servers = { mine = { command =   'q' }, archive = { url = 'p' } } # m";
    // Both kinds of line breaks: one of them would be rewritten.
    refused(
        Toml,
        &format!("# h\r\nk   = 'a'\n{table}\nz   = 1\n"),
        SERVER,
    );
    // Deeper than any agent has its connections: the section would be laid out anew.
    let deep = "tools:\n  servers:\n    archive: {url: p} # a\n    mine: {command:   'q'} # keep me\nz:   1\n";
    refused(Yaml, deep, "/tools/servers/archive");
    refused(
        Yaml,
        "a:\n  b:\n    archive: 1\n    mine:   'q'\n",
        "/a/b/archive",
    );

    // Without that the same member goes, at any depth, and beside a line break of another kind.
    removes(
        Toml,
        "k = '''\nA\n'''\r\nmcp_servers = { mine = { command =   'q' }«, archive = { url = 'p' } »} # m\r\n",
    );
    for text in [
        "# h\nk   = 'a'\nmcp_servers = { mine = { command =   'q' }«, archive = { url = 'p' } »} # m\nz   = 1\n",
        "mcp_servers = {« archive = { url = 'p' },»  mine = { command =   'q' }  } # m\n[z.b]\nq=1\n[y]\nq =  1\n",
    ] {
        removes(Toml, text);
        removes(Toml, &text.replace('\n', "\r\n"));
    }
    let plain = "a:\n  b:\n    archive: 1\n    mine: q\nz:   'z' # z\n";
    let left = structured::apply(Yaml, Some(plain), "/a/b/archive", None);
    assert_eq!(
        left.unwrap().unwrap(),
        plain.replace("    archive: 1\n", "")
    );
}

/// `text` has one connection between « and », or a place for one. Writing it, writing another
/// value and writing the first one again leave every byte outside alone.
fn writes(format: StructFormat, text: &str) {
    let (before, rest) = text.split_once('«').unwrap();
    let (member, after) = rest.split_once('»').unwrap();
    let entry = |token: &str| json!({"url": "https://paper.invalid", "http_headers": {"Authorization": token}});
    let mut now = format!("{before}{member}{after}");
    for token in ["${secret:paper}", "Bearer # fictional", "${secret:paper}"] {
        let value = entry(token);
        now = structured::apply(format, Some(&now), SERVER, Some(&value))
            .unwrap()
            .unwrap();
        // TOML may put a section of the connection behind everything else.
        let mut lines = now.split_inclusive('\n');
        let around = now.starts_with(before) && now.ends_with(after);
        let rest = format!("{before}{after}");
        // What comes behind the last line needs a line break first.
        let mut stands = |line: &str| {
            let whole = |l: &str| l == line || l.trim_end() == line;
            lines.any(whole)
        };
        assert!(
            around || format == Toml && rest.split_inclusive('\n').all(&mut stands),
            "{text:?}\n{now:?}"
        );
        let found = structured::extract(format, &now, SERVER).unwrap();
        assert_eq!(found, Some(value));
    }
}

#[test]
fn writing_a_connection_leaves_every_other_byte_alone() {
    // Not sorted, escapes, tabs, another line ending, no final line break.
    for text in [
        "{\n\t\"z\": \"\\u0061\\/\",  \"a\": [1,2],\r\n  \"mcp_servers\": { \"mine\" : {\"b\":1,\"a\":2.0} , \"archive\": «{ \"url\": 'p' }» , \"0\": {} },\n\n \"m\": 1e3 }",
        "{ \"z\": 1, \"mcp_servers\": {«» \"mine\": { \"b\": 1 } } , \"a\": 2 }\n",
        "{«» \"z\": 1.10, \"a\": \"\\u00e9\" }",
    ] {
        writes(Json, &text.replace("'p'", "\"p\""));
    }
    for text in [
        "# mine\nmodel   = \"fictional\" # as it is\n\n[mcp_servers.mine] # keep\ncommand = 'my-own'\n\n«[mcp_servers.archive]\nurl = 'p'\n»\n# about paper\n[projects.\"a b\"] # x\ntrust_level = 'trusted'\n",
        "a = 1\r\n«[mcp_servers.archive]\r\nurl='p'\r\n»[b] # z\r\nc=2",
        "mcp_servers = { mine = {command='q'}, archive =« {url='p'}» , z = {command = \"r\"} } # one line\nk =   1\n",
        "a =   1 # x\n[b]\nc='''\n  d'''\n«»",
        // Line endings of both kinds stay where they are.
        "# h\r\nk   = 'a'\n«[mcp_servers.archive]\nurl = 'p'\n»[z] \r\na   = 1\nb='c'\r\n",
    ] {
        writes(Toml, text);
    }
    for text in [
        "model: a   # b\nmcp_servers:\n    # mine\n    mine: {url: 'q',  headers: {X: \"a\"}}  # keep\n«    archive:\n      url: p\n»    # z\n    zebra:\n        - \"no\"\n\ndisplay:   {compact: true}\n",
        "mcp_servers: { mine: {command: 'q'} , archive:« {url: p}» , z: [1,  2] }  # one line\nmodel: \"x\"\n",
        "mcp_servers:\r\n  archive:«\r\n    url: p\r\n»  mine: {command: 'q'} # x\r\n",
        "base: &b {x: 1}\nmcp_servers:\n  mine:\n    <<: *b\n«  archive: {url: p}\n»model:   a\n",
        "a:   1 # x\n«»",
    ] {
        writes(Yaml, text);
    }
}
