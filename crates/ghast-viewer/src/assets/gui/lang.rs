//! The English texts of a version, for what a server sends as a key: names, chat, deaths, commands.

use std::collections::BTreeMap;
use std::io::Result;

use super::super::jar::Zip;

/// Key → text.
pub type Texts = BTreeMap<String, String>;

/// Beginnings of the keys only the client's own menus use.
const MENUS: [&str; 57] = [
    "accessibility.",
    "addServer.",
    "advMode.",
    "compliance.",
    "controls.",
    "createWorld.",
    "credits_and_attribution.",
    "dataPack.",
    "datapackFailure.",
    "debug.",
    "demo.",
    "editGamerule.",
    "flat_world_preset.",
    "generator.",
    "gui.abuseReport.",
    "gui.banned.",
    "gui.chatReport.",
    "gui.chatSelection.",
    "gui.friends.",
    "gui.player_interactions.",
    "gui.player_options.",
    "gui.recipebook.",
    "gui.socialInteractions.",
    "itemGroup.",
    "jigsaw_block.",
    "lanServer.",
    "language.",
    "manageServer.",
    "mco.",
    "menu.",
    "music.",
    "narration.",
    "narrator.",
    "optimizeWorld.",
    "options.",
    "outOfMemory.",
    "pack.",
    "quickplay.",
    "realms.",
    "recipe_book_category.",
    "recover_world.",
    "restrictions_screen.",
    "screenshot.",
    "selectServer.",
    "selectWorld.",
    "soundCategory.",
    "spectatorMenu.",
    "stream.",
    "structure_block.",
    "subtitles.",
    "symlink_warning.",
    "telemetry.",
    "telemetry_info.",
    "test_block.",
    "test_instance.",
    "test_instance_block.",
    "upgradeWorld.",
];

/// Turns `%d`, `%.2f` and `%1$d` into `%s` and `%1$s`: the client treats all arguments as text.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..=at]);
        rest = &rest[at + 1..];
        let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let n = digits(rest);
        let which = if n > 0 && rest[n..].starts_with('$') {
            n + 1
        } else {
            0
        };
        let format = |b: &u8| b.is_ascii_digit() || *b == b'.';
        let end = which + rest[which..].bytes().take_while(format).count();
        if matches!(rest.as_bytes().get(end), Some(b'd' | b'f')) {
            out.push_str(&rest[..which]);
            out.push('s');
            rest = &rest[end + 1..];
        } else if rest.starts_with('%') {
            // (two of them are one, not the beginning of the next)
            out.push('%');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn wanted(key: &str) -> bool {
    !MENUS.iter().any(|m| key.starts_with(m))
}

/// What `deprecated.json` changes in every language: the language files still have old texts under keys that
/// mean something else now. One that is not as expected changes nothing.
#[derive(Default, serde::Deserialize)]
struct Deprecated {
    removed: Vec<String>,
    /// Old key → the key its text belongs to.
    renamed: BTreeMap<String, String>,
}

impl Deprecated {
    /// As the client does it: first the removals, then the renames. A text that is moved replaces the one
    /// that is there, and where there is none to move, the one that is there goes too.
    fn apply(&self, texts: &mut Texts) {
        for key in &self.removed {
            texts.remove(key);
        }
        for (from, to) in &self.renamed {
            match texts.remove(from) {
                Some(text) => texts.insert(to.clone(), text),
                None => texts.remove(to),
            };
        }
    }
}

/// The texts of a jar; empty when it has none.
pub fn texts(zip: &mut Zip) -> Result<Texts> {
    let folder = "assets/minecraft/lang/";
    if let Some(file) = zip.read(&format!("{folder}en_us.json"))? {
        let json: serde_json::Value = serde_json::from_slice(&file).unwrap_or_default();
        let entry = |(k, v): (&String, &serde_json::Value)| Some((k.clone(), plain(v.as_str()?)));
        let all = json.as_object().into_iter().flatten();
        let mut texts: Texts = all.filter_map(entry).collect();
        // (from 1.19.4 on)
        if let Some(file) = zip.read(&format!("{folder}deprecated.json"))? {
            let changes: Deprecated = serde_json::from_slice(&file).unwrap_or_default();
            changes.apply(&mut texts);
        }
        // (last: a rename may lead into the menus or out of them)
        texts.retain(|k, _| wanted(k));
        return Ok(texts);
    }
    // up to 1.12.2 lines of `key=text`
    let mut file = zip.read(&format!("{folder}en_us.lang"))?;
    if file.is_none() {
        file = zip.read(&format!("{folder}en_US.lang"))?;
    }
    let file = file.unwrap_or_default();
    let text = String::from_utf8_lossy(&file);
    let lines = text.lines().filter(|l| !l.starts_with('#'));
    Ok(lines
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| wanted(k))
        .map(|(k, v)| (k.to_string(), plain(v)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::super::super::jar::tests::{scratch, zip};
    use super::*;

    #[test]
    fn arguments_are_text() {
        for (from, to) in [
            ("%s was slain by %s", "%s was slain by %s"),
            ("Cost: %1$d", "Cost: %1$s"),
            ("%.2f of %d", "%s of %s"),
            ("100%% of %2$.1f%%", "100%% of %2$s%%"),
            ("%%d", "%%d"),
            ("hi %", "hi %"),
            ("50% done", "50% done"),
            ("%5$", "%5$"),
            ("é%dü", "é%sü"),
        ] {
            assert_eq!(plain(from), to, "{from}");
        }
    }

    #[test]
    fn deprecated_texts() {
        let dir = scratch("lang-deprecated");
        let en = r#"{"trim": "Smithing Template", "trim.new": "Dune Armor Trim", "gone": "x",
            "lost": "old", "same": "s", "both": "removed before it moves", "both.to": "stays not",
            "options.x": "moves out", "hud.y": "moves in", "count.new": "%d left", "kept": "k"}"#;
        let of = |deprecated: &str| -> Vec<(String, String)> {
            let path = dir.join("x.jar");
            let folder = "assets/minecraft/lang/";
            let files = [
                (format!("{folder}en_us.json"), en),
                (format!("{folder}deprecated.json"), deprecated),
            ];
            let files = files.each_ref().map(|(n, b)| (n.as_str(), b.as_bytes()));
            std::fs::write(&path, zip(&files)).unwrap();
            let texts = texts(&mut Zip::open(&path, |_| true).unwrap()).unwrap();
            texts.into_iter().collect()
        };
        let changed = of(r#"{"removed": ["gone", "both", "never"],
            "renamed": {"trim.new": "trim", "none": "lost", "same": "same", "both": "both.to",
                "options.x": "hud.x", "hud.y": "options.y", "count.new": "count"}}"#);
        let changed: Vec<(&str, &str)> = changed.iter().map(|(k, v)| (&k[..], &v[..])).collect();
        assert_eq!(
            changed,
            [
                ("count", "%s left"),
                ("hud.x", "moves out"),
                ("kept", "k"),
                ("same", "s"),
                ("trim", "Dune Armor Trim"),
            ]
        );
        for broken in [
            "{",
            "{}",
            r#"{"removed": ["gone"]}"#,
            r#"{"removed": [1], "renamed": {}}"#,
        ] {
            assert_eq!(of(broken).len(), 10, "all but the menu: {broken}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn both_kinds_of_files() {
        let dir = scratch("lang");
        let of = |name: &str, body: &str| {
            let path = dir.join("x.jar");
            let name = format!("assets/minecraft/lang/{name}");
            std::fs::write(&path, zip(&[(&name, body.as_bytes())])).unwrap();
            texts(&mut Zip::open(&path, |_| true).unwrap()).unwrap()
        };
        let old = of(
            "en_US.lang",
            "#comment=1\r\ntile.stone.name=Stone\r\nstat.kills=%d = %s\n\noptions.fov=FOV\nno line",
        );
        let texts: Vec<(&str, &str)> = old.iter().map(|(k, v)| (&k[..], &v[..])).collect();
        assert_eq!(
            texts,
            [("stat.kills", "%s = %s"), ("tile.stone.name", "Stone")]
        );
        let new = of(
            "en_us.json",
            r#"{"block.minecraft.stone": "Stone", "subtitles.x": "X", "a": 5}"#,
        );
        assert_eq!(
            new.into_keys().collect::<Vec<_>>(),
            ["block.minecraft.stone"]
        );
        assert!(of("en_us.json", "[").is_empty());
        assert!(of("tr_tr.json", "{}").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
