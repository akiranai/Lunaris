//! The "Game leftovers" rows: one per game folder found by `gameleft`, handed to the same preview, confirm and
//! removal flow as every other row. Nothing here removes anything.

use super::store::{Act, GameFolder, Stored};
use super::{Detail, ItemPreview, Tier};
use crate::gameleft::{Found, Kind, Leftover, State};
use std::collections::HashSet;

pub const PREFIX: &str = "game:";
const MAX_ROWS: usize = 200;

fn kind_word(k: Kind) -> &'static str {
    match k {
        Kind::Shader => "shader",
        Kind::Proton => "proton",
    }
}

fn explain(l: &Leftover) -> String {
    let what = match l.kind {
        Kind::Shader => "Shader cache: compiled graphics code that Steam builds again when the game starts.",
        Kind::Proton => "Proton data: the folder Steam uses to run a Windows game, with its settings and saves.",
    };
    let end = match l.kind {
        Kind::Shader => " Removed for good (it is built again).",
        Kind::Proton => " Goes to the trash, so you can get it back.",
    };
    let why = match (l.state, l.kind) {
        (State::Removed, _) => " The game is no longer installed.",
        (State::Installed, Kind::Shader) => " The game is installed, so its first launch may stutter while it builds this again.",
        (State::Installed, Kind::Proton) => " The game is installed, so this is only listed.",
        (State::Shortcut, Kind::Shader) => " A shortcut you added to Steam; its first launch may stutter while this is built again.",
        (State::Shortcut, Kind::Proton) => " A shortcut you added to Steam, so this is only listed.",
        (State::ShortcutUnknown, _) => " It belongs to a shortcut Lunaris cannot name.",
        (State::Unknown, _) => " Lunaris cannot tell which game this is.",
    };
    format!("{what}{why}{end}")
}

/// A reason the row can only be looked at: the owner's own data lives here.
fn info_only(l: &Leftover) -> Option<&'static str> {
    if l.linked {
        return Some("This library's folder is a link, so Lunaris only lists it.");
    }
    match (l.state, l.kind) {
        (State::Unknown | State::ShortcutUnknown, _) => Some("Lunaris cannot tell which game this is, so it only lists it."),
        (State::Installed | State::Shortcut, Kind::Proton) => Some("Settings and saves of a game you still have. Listed only; Lunaris does not offer to remove it."),
        _ => None,
    }
}

/// Rows and what may later be acted on. `game_open`: a game session is open, so nothing here may be ticked.
pub(crate) fn rows(found: &Found, game_open: bool) -> Vec<(ItemPreview, Stored)> {
    let mut ls: Vec<&Leftover> = found.leftovers.iter().collect();
    ls.sort_by(|a, b| b.size.cmp(&a.size).then(a.appid.cmp(&b.appid)));
    ls.truncate(MAX_ROWS);
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for l in ls {
        let mut id = format!("{PREFIX}{}:{}", kind_word(l.kind), l.appid);
        let mut n = 1;
        while !used.insert(id.clone()) {
            n += 1;
            id = format!("{PREFIX}{}:{}:{n}", kind_word(l.kind), l.appid);
        }
        let removed = l.state == State::Removed;
        let has_saves = l.saves.is_some();
        // Proton folders are opt-in: never ticked, whatever the saves look-over says.
        let tier = if removed && !has_saves && l.kind == Kind::Shader { Tier::Leftover } else { Tier::Optional };
        let mut it = ItemPreview {
            id: id.clone(),
            label: l.name.clone(),
            explain: explain(l),
            tier,
            size: Some(l.size),
            upper_bound: false,
            at_least: l.size_at_least,
            to_trash: l.kind == Kind::Proton,
            held: super::Held::No,
            details: vec![],
            kept: vec![],
            commands: vec![],
            prompts: 0,
            disabled_reason: None,
            ticked_by_default: false,
        };
        if let Some(s) = &l.saves {
            it.details.push(Detail { name: format!("Looks like saves or settings: {} {}{}", s.files, if s.files == 1 { "file" } else { "files" }, if s.at_least { " or more" } else { "" }), size: s.bytes });
            it.explain.push_str(" It holds files that look like saves or settings.");
        }
        it.details.push(Detail { name: l.folder.file_name().map(|n| format!("{}/{}", if l.kind == Kind::Shader { "shadercache" } else { "compatdata" }, n.to_string_lossy())).unwrap_or_default(), size: l.size });
        it.disabled_reason = if game_open { Some("A game is open right now. Try again when you have closed it.".to_string()) } else { l.busy.clone().or_else(|| info_only(l).map(String::from)) };
        it.ticked_by_default = it.disabled_reason.is_none() && removed && l.kind == Kind::Shader && !found.unticked_because_missing && l.size > 0;
        let verb = if l.kind == Kind::Proton { "Move to the trash" } else { "Remove for good" };
        it.commands = vec![format!("{verb}: {}", l.folder.display())];
        let mut st = Stored::new(&it, &[]);
        st.disabled = it.disabled_reason.clone();
        st.act = Act::Games { folders: vec![GameFolder { appid: l.appid.clone(), folder: l.folder.clone(), base: l.base.clone(), manifest: l.manifest.clone(), to_trash: l.kind == Kind::Proton, expect_removed: removed }] };
        out.push((it, st));
    }
    out
}
