//! Whatever a person does to the file by hand, in any order: as long as its text has the released
//! value anywhere but where the person had it before, nobody new comes to read it and nobody
//! says it is gone; and once it is not there, whoever is new comes in. Only the text of the file
//! says which it is, read by the few lines here and by nothing of Continuo's.
use super::*;

const SPARE: &str = "codex/spare";
/// Where the person has the same value themselves.
const OWN: (&str, &str) = ("[mcp_servers.own.http_headers]", "X-Token = ");

/// The same again for the same seed.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
    fn pick<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.roll(all.len())]
    }
}

/// `text` without its escapes, and without those of an address.
fn plain(text: &str) -> [String; 2] {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let code = |from: usize, to: usize| {
            let digits = rest.get(from..to)?;
            char::from_u32(u32::from_str_radix(digits, 16).ok()?)
        };
        if let Some(c) = code(1, 5).filter(|_| rest.starts_with('u')) {
            out.push(c);
            rest = &rest[5..];
        } else if rest.starts_with('\n') {
            rest = rest.trim_start();
        } else {
            out.push('\\');
        }
    }
    out.push_str(rest);
    let address = out.replace("%2D", "-").replace("%2d", "-");
    [out, address]
}

fn has(text: &str) -> bool {
    plain(text).iter().any(|text| text.contains(PRIVATE))
}

/// The number and the text of the person's own line while it still says it, counted from 1.
fn own(text: &str) -> Option<(usize, String)> {
    let mut table = "";
    text.lines().enumerate().find_map(|(n, line)| {
        if line.starts_with('[') {
            table = line;
        }
        let mine = table == OWN.0 && line.starts_with(OWN.1) && has(line);
        mine.then(|| (n + 1, line.to_owned()))
    })
}

/// The value stands somewhere else than in the person's own line.
fn left(text: &str) -> bool {
    match own(text) {
        Some((_, line)) => has(&text.replacen(&line, "", 1)),
        None => has(text),
    }
}

fn readable(text: &str) -> bool {
    text.parse::<toml_edit::DocumentMut>().is_ok()
}

/// The names of the connections there are, but for the person's own.
fn servers(text: &str) -> Vec<String> {
    let name = |line: &str| {
        let name = line.strip_prefix("[mcp_servers.")?.strip_suffix(']')?;
        (!name.contains('.') && name != "own").then(|| name.to_owned())
    };
    text.lines().filter_map(name).collect()
}

/// `text` in two: without the connection, and the connection.
fn cut(text: &str, name: &str) -> (String, String) {
    let (mut rest, mut mine) = (String::new(), String::new());
    let mut here = false;
    for line in text.lines() {
        if line.starts_with('[') {
            let at = line.strip_prefix(&format!("[mcp_servers.{name}"));
            here = at.is_some_and(|rest| rest.starts_with([']', '.']));
        }
        let to = if here { &mut mine } else { &mut rest };
        to.push_str(line);
        to.push('\n');
    }
    (rest, mine)
}

/// What a person may do. The text is what it was where there is nothing to do it to.
fn edit(text: &str, n: usize, dice: &mut Dice) -> (String, &'static str) {
    const MADE_UP: &str = "another-made-up-value";
    let some = |dice: &mut Dice| {
        let all = servers(text);
        (!all.is_empty()).then(|| all[dice.roll(all.len())].clone())
    };
    // One of the places it stands in as it is.
    let one = |dice: &mut Dice, put: &str| {
        let all: Vec<usize> = text.match_indices(PRIVATE).map(|(at, _)| at).collect();
        match all.is_empty() {
            true => text.to_owned(),
            false => {
                let at = all[dice.roll(all.len())];
                format!("{}{put}{}", &text[..at], &text[at + PRIVATE.len()..])
            }
        }
    };
    let split = PRIVATE.split_once('-').unwrap();
    let same = |dice: &mut Dice, change: &dyn Fn(String, String, &str) -> String| {
        some(dice).map_or(text.to_owned(), |name| {
            let (rest, mine) = cut(text, &name);
            change(rest, mine, &name)
        })
    };
    let renamed = |mine: &str, name: &str| {
        mine.replace(
            &format!("[mcp_servers.{name}"),
            &format!("[mcp_servers.by-hand-{n}"),
        )
    };
    match dice.roll(20) {
        0 | 1 => {
            let text = same(dice, &|rest, mine, name| rest + &renamed(&mine, name));
            (text, "another name")
        }
        2 => {
            let text = same(dice, &|rest, mine, name| {
                format!("{rest}{mine}{}", renamed(&mine, name))
            });
            (text, "the connection twice")
        }
        3 | 4 => (same(dice, &|rest, _, _| rest), "one connection less"),
        5 => {
            let text = same(dice, &|rest, mine, _| {
                let mine: String = mine.lines().map(|l| format!("# {l}\n")).collect();
                rest + &mine
            });
            (text, "commented out")
        }
        6 => (format!("{text}# it was {PRIVATE}\n"), "a comment"),
        7 | 8 => (one(dice, MADE_UP), "another value"),
        9 => {
            let table = format!("\n[desk-{n}]\nkeep = [\"x\", \"{PRIVATE}\"]\n");
            (one(dice, MADE_UP) + &table, "moved to another setting")
        }
        10 => {
            let table = format!("\n[desk-{n}]\nset = {{ TOKEN = \"{PRIVATE}\" }}\n");
            (text.to_owned() + &table, "copied to another setting")
        }
        11 => {
            let put = format!("{}\\u002d{}", split.0, split.1);
            (one(dice, &put), "an escape")
        }
        12 => {
            let put = format!("https://x.paper.invalid/?t={}%2D{}", split.0, split.1);
            (one(dice, &put), "in an address")
        }
        13 => {
            let put = format!("\"\"{}-\\\n    {}\"\"", split.0, split.1);
            let whole = format!("\"{PRIVATE}\"");
            let line = |l: &str| match l.starts_with(OWN.1) {
                true => format!("{l}\n"),
                false => l.replace(&whole, &format!("\"{put}\"")) + "\n",
            };
            let text = text.lines().map(line).collect();
            (text, "over two lines")
        }
        14 => {
            let text = text.replace("press.paper.invalid", "x.paper.invalid");
            (text.replace("bin/fold", "bin/other"), "another address")
        }
        15 => {
            let text = one(dice, "${secret:by-hand}");
            (text, "a name where the value was")
        }
        16 => match own(text) {
            Some((_, line)) => (text.replacen(&line, "", 1), "without the person's own"),
            None => {
                let line = format!("{}\n{}\"{PRIVATE}\"", OWN.0, OWN.1);
                (text.replace(OWN.0, &line), "the person's own again")
            }
        },
        17 => {
            let quoted = format!("\"Bearer {PRIVATE}\"");
            let text = text.replace(&quoted, &format!("'Bearer {PRIVATE}'  # mine"));
            (text, "other quotes")
        }
        18 => match readable(text) {
            true => (format!("{text}[torn\n"), "torn"),
            false => (text.replace("[torn\n", ""), "mended"),
        },
        _ => {
            let text: String = (text.lines())
                .filter(|l| !l.contains(PRIVATE) || l.starts_with(OWN.1))
                .map(|l| format!("{l}\n"))
                .collect();
            (text, "every line with it")
        }
    }
}

/// What an agent has and what this machine keeps, to go back to.
struct Copies(TempDir);
impl Copies {
    const DIRS: [&str; 2] = [".codex", ".config"];
    fn of(desk: &Desk) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in Self::DIRS {
            Self::copy(&desk.d.home.join(name), &dir.path().join(name));
        }
        Self(dir)
    }
    fn back(self, desk: &Desk) {
        for name in Self::DIRS {
            fs::remove_dir_all(desk.d.home.join(name)).unwrap();
            Self::copy(&self.0.path().join(name), &desk.d.home.join(name));
        }
    }
    fn copy(from: &Path, to: &Path) {
        let mut cp = std::process::Command::new("cp");
        let done = cp.arg("-Rp").arg(from).arg(to).status().unwrap();
        assert!(done.success());
    }
}

/// Every file this machine wrote or replaced, as it keeps them.
pub(super) fn lose_copies(home: &Path) -> usize {
    let mut gone = 0;
    let mut dirs = vec![home.to_owned()];
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap()) {
            let name = e.file_name().into_string().unwrap();
            if e.file_type().unwrap().is_dir() {
                dirs.push(e.path());
            } else if name.starts_with("baseline-") || name.starts_with("backup-") {
                fs::remove_file(e.path()).unwrap();
                gone += 1;
            }
        }
    }
    gone
}

/// `press` and `fold` are for `codex/work` alone and have one value, which the person has in a
/// connection of theirs as well. `spare` reads the same file and has neither.
fn desk() -> Desk {
    let desk = Desk::new();
    let both = |set: &str, there: bool| {
        let path = format!("sets/{set}.toml");
        let text = fs::read_to_string(desk.d.root().join(&path)).unwrap_or_default();
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        let mut all = toml_edit::Array::new();
        all.extend(["press", "fold"].into_iter().filter(|_| there));
        doc["mcp"] = toml_edit::value(all);
        doc["title"] = toml_edit::value(set);
        desk.d.reviewed(&path, &doc.to_string());
    };
    both("common", false);
    both("solo", true);
    desk.layout(|text| {
        let text = profile(text, "work", false);
        profile(&text, "work", true).replace("work = \"work\"", "work = \"solo\"")
    });
    desk.accept_all();
    let mine = format!(
        "\n[mcp_servers.own]\nurl = \"https://own.paper.invalid\"\n\n{}\n{}\"{PRIVATE}\"\n",
        OWN.0, OWN.1
    );
    let path = desk.d.home.join(CONFIG);
    fs::write(&path, desk.text(CONFIG) + &mine).unwrap();
    desk.release("codex/work", "press");
    desk.release("codex/work", "fold");
    desk.spare();
    desk
}

/// `spare` comes to read the file, or not: nobody has what was not released to them. Says
/// whether it came. While the release is `on_record` it is told what it reads all the same.
fn comes(desk: &Desk, on_record: bool, told: &dyn Fn(&str) -> String) -> bool {
    desk.asked();
    let done = desk.call("local.apply", json!({ "target": SPARE }));
    let asked: Vec<String> = desk.asked().into_iter().flat_map(|a| a.summary).collect();
    let said = match &done {
        Ok(done) => done.to_string(),
        Err(e) => format!("{} {}", e.message, e.details.clone().unwrap_or_default()),
    };
    let said = format!("{}\n{said}", asked.join("\n"));
    let after = desk.text(CONFIG);
    if done.is_err() {
        return false;
    }
    assert!(!left(&after), "{}", told(&said));
    if let Some((line, _)) = own(&after).filter(|_| on_record) {
        assert!(said.contains(&format!("第 {line} 行")), "{}", told(&said));
    }
    true
}

fn by_hand(seed: u64, steps: usize) {
    let desk = desk();
    let path = desk.d.home.join(CONFIG);
    let mut dice = Dice(seed);
    let mut done = vec![format!("seed {seed}")];
    let whole = desk.text(CONFIG);
    // Without the copies nobody can say what the person had before.
    let mut lost = false;
    assert!(left(&whole) && own(&whole).is_some());
    for n in 0..steps {
        // Now and then from the start again, or without the copies this machine keeps.
        if n % 8 == 0 {
            fs::write(&path, &whole).unwrap();
            done.push("as it was".into());
        }
        if dice.roll(12) == 0 {
            done.push(format!("{} copies gone", lose_copies(&desk.d.home)));
            lost = true;
        }
        let (text, what) = edit(&desk.text(CONFIG), n, &mut dice);
        fs::write(&path, &text).unwrap();
        done.push(what.into());
        let told = |more: &str| format!("{done:#?}\n{more}\n{text}");
        let is_left = left(&text);
        if is_left {
            let uses = desk.uses();
            let none = uses.values().all(|state| state == "pending");
            assert!(!none, "{}", told("nothing is said to be there"));
        }

        let here = Copies::of(&desk);
        let may = |text: &str| {
            let clean = !left(text) && !(lost && own(text).is_some());
            clean && readable(text)
        };
        if !comes(&desk, true, &told) {
            assert!(!may(&text), "{}", told("nobody new comes in"));
        }
        here.back(&desk);

        // What the person is told when they take it back, and what is true then.
        let here = Copies::of(&desk);
        for entry in dice.pick(&[["press", "fold"], ["fold", "press"]]) {
            let before = desk.text(CONFIG);
            desk.asked();
            let params = json!({"target": "codex/work", "id": desk.secret(entry), "entry": entry});
            let answer = desk.call("secret.revoke", params);
            let asked = desk.asked().pop().map(|a| a.summary.join("\n"));
            let asked = asked.unwrap_or_default();
            let after = desk.text(CONFIG);
            let said = format!("{entry}: {asked}\n{answer:?}\n{after}");
            if asked.contains("已经没有") {
                assert!(!has(&before), "{}", told(&said));
            }
            if asked.contains("不再留在这个文件里") {
                assert!(!has(&after), "{}", told(&said));
            }
            let Ok(answer) = answer else {
                assert_eq!(after, before, "{}", told(&said));
                continue;
            };
            if let Some((line, _)) = own(&after) {
                let line = format!("第 {line} 行");
                let notice = answer["notice"].as_str().unwrap_or_default();
                let all = asked.contains(&line) && notice.contains(&line);
                assert!(all, "{}", told(&said));
            }
        }
        let after = desk.text(CONFIG);
        if !comes(&desk, false, &told) {
            assert!(!may(&after), "{}", told("nobody new comes in afterwards"));
        }
        here.back(&desk);
    }
}

#[test]
fn by_hand_1() {
    by_hand(0x5eed_0001, 12);
}

#[test]
fn by_hand_2() {
    by_hand(0x5eed_0002, 12);
}

#[test]
fn by_hand_3() {
    by_hand(0x5eed_0003, 12);
}

#[test]
fn by_hand_4() {
    by_hand(0x5eed_0004, 12);
}

/// Any other seed, for longer: `SEED=7 cargo test … by_hand_more -- --ignored`.
#[test]
#[ignore = "takes minutes, and a seed"]
fn by_hand_more() {
    let n: u64 = std::env::var("SEED").unwrap().parse().unwrap();
    by_hand(n.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1, 60);
}
