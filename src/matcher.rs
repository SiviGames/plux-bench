//! Decides which program each running process belongs to.
//!
//! Rules, in order:
//! 1. plux-bench itself is never a part of a measured program.
//! 2. A process whose own name matches a pattern belongs to that program
//!    (if several match, to the one with the longest pattern, so that
//!    `code` next to `code - insiders` counts two different programs).
//! 3. Any other process belongs to the same program as its parent. Only the
//!    Windows shell hands nothing down: it starts everything the user opens.
//!
//! So every process is counted at most once, and a helper started by a
//! measured program (WebView, crash handler, updater) is counted with it.

use std::collections::HashMap;

/// The desktop, the taskbar and the Start menu.
const SHELL: &str = "explorer";

/// A program to measure: a display name and one or more name patterns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSpec {
    pub label: String,
    pub patterns: Vec<String>,
}

impl AppSpec {
    /// Parses `discord`, `Discord.exe`, `disc*` or `Label=pattern,pattern`.
    /// Of a path only the file name is kept: that is all there is to match,
    /// and paths with user names do not belong in a report.
    pub fn parse(s: &str) -> Option<AppSpec> {
        let (label, list) = match s.split_once('=') {
            Some((l, p)) => (Some(l.trim()), p),
            None => (None, s),
        };
        let file_name = |s: &str| s.rsplit(['\\', '/']).next().unwrap_or(s).trim().to_string();
        let patterns: Vec<String> = list
            .split(',')
            .map(|p| normalize(&file_name(p)))
            .filter(|p| p.chars().any(|c| c != '*'))
            .collect();
        // No file can have such a name.
        if patterns
            .iter()
            .any(|p| p.contains([':', '?', '"', '<', '>', '|']))
        {
            return None;
        }
        let label = match label {
            Some(l) if !l.is_empty() => l.to_string(),
            Some(_) => return None,
            None => file_name(list.split(',').next()?),
        };
        (!patterns.is_empty()).then_some(AppSpec { label, patterns })
    }

    /// Adds the program to the list. One with the same patterns is there
    /// already; one with the same label is the same program with more names.
    pub fn add_to(self, list: &mut Vec<AppSpec>) {
        if list.iter().any(|s| s.patterns == self.patterns) {
            return;
        }
        match list.iter_mut().find(|s| s.label == self.label) {
            Some(same) => same.patterns.extend(self.patterns),
            None => list.push(self),
        }
    }

    /// Length of the longest pattern that matches, without wildcards.
    fn matches(&self, normalized: &str) -> Option<usize> {
        self.patterns
            .iter()
            .filter(|p| name_matches(p, normalized))
            .map(|p| p.chars().filter(|&c| c != '*').count())
            .max()
    }
}

/// Lower-cases an image name and drops the `.exe` suffix.
pub fn normalize(name: &str) -> String {
    let n = name.trim().to_lowercase();
    match n.strip_suffix(".exe") {
        Some(stem) => stem.to_string(),
        None => n,
    }
}

/// `pattern` and `name` are normalized. Without `*` the name must be equal to
/// the pattern or continue it with a separator: `discord` matches `discord`
/// and `discord-helper` but not `discordant`. With `*` it is a plain wildcard.
fn name_matches(pattern: &str, name: &str) -> bool {
    if pattern.contains('*') {
        return wildcard(pattern, name);
    }
    match name.strip_prefix(pattern) {
        // Not just any sign: Notepad++ is not a part of Notepad.
        Some(rest) => rest.is_empty() || rest.starts_with([' ', '-', '_', '.', '(']),
        None => false,
    }
}

fn wildcard(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if name.len() < first.len() + last.len() || !name.starts_with(first) || !name.ends_with(last) {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    true
}

/// The identity of a process as needed for matching. A process id can be
/// reused by Windows, so the creation time is a part of the identity.
#[derive(Clone, Copy, Debug)]
pub struct ProcId<'a> {
    pub pid: u32,
    pub parent: u32,
    pub created: u64,
    pub name: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// plux-bench itself.
    Own,
    /// Index of the program.
    App(usize),
    Other,
}

/// Remembers the decisions of the previous snapshot, so that a process keeps
/// its program after its parent has exited.
pub struct Tracker {
    specs: Vec<AppSpec>,
    own_pid: u32,
    known: HashMap<u32, Known>,
}

#[derive(Clone, Copy)]
struct Known {
    created: u64,
    owner: Owner,
    /// What its children get.
    passes_on: Owner,
}

impl Tracker {
    pub fn new(specs: Vec<AppSpec>, own_pid: u32) -> Self {
        Tracker {
            specs,
            own_pid,
            known: HashMap::new(),
        }
    }

    pub fn specs(&self) -> &[AppSpec] {
        &self.specs
    }

    /// Owner of every process in the list, in the same order.
    pub fn assign(&mut self, procs: &[ProcId]) -> Vec<Owner> {
        let index: HashMap<u32, usize> =
            procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        let own_name = index.get(&self.own_pid).map(|&i| normalize(procs[i].name));
        let mut done: Vec<Option<Owner>> = procs
            .iter()
            .map(|p| self.decide_alone(p, own_name.as_deref()))
            .collect();

        let passes_on = |i: usize, owner: Owner| {
            if owner == Owner::Own || normalize(procs[i].name) == SHELL {
                Owner::Other
            } else {
                owner
            }
        };

        for start in 0..procs.len() {
            // Walk up to the nearest ancestor with a known owner, then give
            // that owner to the whole chain.
            let mut chain = Vec::new();
            let mut at = start;
            let owner = loop {
                if let Some(o) = done[at] {
                    break if at == start { o } else { passes_on(at, o) };
                }
                chain.push(at);
                let p = &procs[at];
                match index.get(&p.parent) {
                    Some(&up) if procs[up].created <= p.created && !chain.contains(&up) => at = up,
                    // The parent has exited; a younger process with its id is
                    // somebody else. It may be known from the last snapshot.
                    _ => {
                        break match self.known.get(&p.parent) {
                            Some(k) if k.created <= p.created => k.passes_on,
                            _ => Owner::Other,
                        }
                    }
                }
            };
            for i in chain {
                done[i] = Some(owner);
            }
        }

        let owners: Vec<Owner> = done
            .into_iter()
            .map(|o| o.unwrap_or(Owner::Other))
            .collect();
        self.known = procs
            .iter()
            .zip(&owners)
            .enumerate()
            .map(|(i, (p, &owner))| {
                let known = Known {
                    created: p.created,
                    owner,
                    passes_on: passes_on(i, owner),
                };
                (p.pid, known)
            })
            .collect();
        owners
    }

    /// The owner, if it can be told without looking at the parent.
    fn decide_alone(&self, p: &ProcId, own_name: Option<&str>) -> Option<Owner> {
        if p.pid == self.own_pid {
            return Some(Owner::Own);
        }
        if p.pid == 0 {
            return Some(Owner::Other);
        }
        if let Some(known) = self.known.get(&p.pid) {
            if known.created == p.created {
                return Some(known.owner);
            }
        }
        let name = normalize(p.name);
        if own_name == Some(name.as_str()) {
            return Some(Owner::Other);
        }
        let mut best = None;
        for (app, spec) in self.specs.iter().enumerate() {
            let length = spec.matches(&name);
            // The first one listed, if equal.
            if length > best.map(|(length, _)| length) {
                best = length.map(|l| (l, app));
            }
        }
        best.map(|(_, app)| Owner::App(app))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(s: &str) -> AppSpec {
        AppSpec::parse(s).unwrap()
    }

    fn p(pid: u32, parent: u32, created: u64, name: &str) -> ProcId<'_> {
        ProcId {
            pid,
            parent,
            created,
            name,
        }
    }

    const OWN: u32 = 999;

    #[test]
    fn parses_names_labels_and_lists() {
        assert_eq!(spec("discord").patterns, ["discord"]);
        assert_eq!(spec("Discord.EXE").label, "Discord.EXE");
        assert_eq!(spec("Discord.EXE").patterns, ["discord"]);
        let s = spec("My chat = chat*, helper.exe");
        assert_eq!(s.label, "My chat");
        assert_eq!(s.patterns, ["chat*", "helper"]);
        for bad in ["", "=", "a=", "=a", "*", " , ", "a:b", "C:\\", "what?"] {
            assert!(AppSpec::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn only_the_file_name_of_a_path_is_kept() {
        for path in [
            r"C:\Users\Someone\My App.exe",
            r".\My App.exe",
            "D:/My App.exe",
        ] {
            let s = spec(path);
            assert_eq!((&*s.label, &*s.patterns[0]), ("My App.exe", "my app"));
        }
    }

    #[test]
    fn the_same_program_is_added_once() {
        let mut list = Vec::new();
        for s in ["app", "App.exe", "A=app", "Chat=one", "Chat=two"] {
            spec(s).add_to(&mut list);
        }
        assert_eq!(list, [spec("app"), spec("Chat=one,two")]);
    }

    #[test]
    fn name_patterns() {
        let yes = |a: &str, b: &str| assert!(name_matches(&normalize(a), &normalize(b)), "{a} {b}");
        let no = |a: &str, b: &str| assert!(!name_matches(&normalize(a), &normalize(b)), "{a} {b}");
        yes("discord", "Discord.exe");
        yes("discord", "discord-helper.exe");
        yes("discord", "Discord Helper.exe");
        no("discord", "discordant.exe");
        no("discord", "my-discord.exe");
        yes("notepad", "Notepad (2).exe");
        no("notepad", "notepad++.exe");
        yes("notepad++", "notepad++.exe");
        yes("disc*", "DiscordPTB.exe");
        yes("*disc*", "my-discord.exe");
        yes("a*b*c", "a1b2c.exe");
        no("a*b*c", "ab.exe");
        no("ab*ba", "aba.exe");
        yes("чат", "Чат.exe");
    }

    #[test]
    fn programs_started_from_the_shell_are_not_a_part_of_it() {
        use Owner::{App, Other};
        let mut t = Tracker::new(vec![spec("explorer"), spec("game")], OWN);
        let shell = p(10, 4, 10, "explorer.exe");
        let game = p(20, 10, 20, "game.exe");
        let helper = p(21, 20, 21, "helper.exe");
        let editor = p(30, 10, 30, "editor.exe");
        let window = p(11, 10, 11, "explorer.exe");
        let owners = t.assign(&[shell, game, helper, editor, window]);
        assert_eq!(owners, [App(0), App(1), App(1), Other, App(0)]);
        // Also after the shell has crashed and is gone.
        assert_eq!(t.assign(&[p(31, 10, 31, "late.exe")]), [Other]);
    }

    #[test]
    fn a_reused_id_does_not_hide_the_parent() {
        let mut t = Tracker::new(vec![spec("app")], OWN);
        t.assign(&[p(100, 4, 5, "app.exe")]);
        let owners = t.assign(&[p(200, 100, 10, "helper.exe"), p(100, 4, 11, "other.exe")]);
        assert_eq!(owners, [Owner::App(0), Owner::Other]);
    }

    #[test]
    fn the_longest_matching_name_wins() {
        let specs = ["code", "co*", "code - insiders", "Again=code"];
        let mut t = Tracker::new(specs.map(spec).to_vec(), OWN);
        let owners = t.assign(&[
            p(10, 4, 10, "Code.exe"),
            p(11, 4, 11, "Code - Insiders.exe"),
            p(12, 4, 12, "Code Helper.exe"),
            p(13, 4, 13, "conhost.exe"),
            p(14, 4, 14, "other.exe"),
        ]);
        use Owner::{App, Other};
        assert_eq!(owners, [App(0), App(2), App(0), App(1), Other]);
    }

    #[test]
    fn children_and_grandchildren_belong_to_the_program() {
        let mut t = Tracker::new(vec![spec("app"), spec("other")], OWN);
        let owners = t.assign(&[
            // Deliberately listed before its ancestors.
            p(30, 20, 30, "renderer.exe"),
            p(20, 10, 20, "webview.exe"),
            p(10, 4, 10, "App.exe"),
            p(4, 0, 1, "System"),
            p(40, 4, 11, "other.exe"),
            p(50, 4, 11, "unrelated.exe"),
        ]);
        use Owner::*;
        assert_eq!(owners, [App(0), App(0), App(0), Other, App(1), Other]);
    }

    #[test]
    fn own_name_match_wins_over_the_parent() {
        let mut t = Tracker::new(vec![spec("shell"), spec("game")], OWN);
        let owners = t.assign(&[
            p(1, 0, 1, "shell.exe"),
            p(2, 1, 2, "game.exe"),
            p(3, 2, 3, "helper.exe"),
        ]);
        assert_eq!(owners, [Owner::App(0), Owner::App(1), Owner::App(1)]);
    }

    #[test]
    fn itself_is_never_counted_in_a_program() {
        // "plux" matches "plux-bench" by name, and it is started by the program.
        let mut t = Tracker::new(vec![spec("plux")], OWN);
        let owners = t.assign(&[
            p(1, 0, 1, "plux.exe"),
            p(OWN, 1, 2, "plux-bench.exe"),
            p(3, OWN, 3, "browser.exe"),
            p(4, 1, 3, "plux-bench.exe"),
        ]);
        use Owner::*;
        assert_eq!(owners, [App(0), Own, Other, Other]);
    }

    #[test]
    fn a_reused_parent_id_is_not_a_parent() {
        let mut t = Tracker::new(vec![spec("app")], OWN);
        let owners = t.assign(&[p(10, 0, 100, "app.exe"), p(20, 10, 50, "old-orphan.exe")]);
        assert_eq!(owners, [Owner::App(0), Owner::Other]);
    }

    #[test]
    fn child_keeps_its_program_after_the_parent_exits() {
        let mut t = Tracker::new(vec![spec("app")], OWN);
        t.assign(&[p(10, 0, 1, "app.exe"), p(20, 10, 2, "a.exe")]);
        // The parent is gone; one child is old, another was started just before.
        let owners = t.assign(&[p(20, 10, 2, "a.exe"), p(21, 10, 3, "b.exe")]);
        assert_eq!(owners, [Owner::App(0), Owner::App(0)]);
        // Later the id 20 is reused by something unrelated.
        let owners = t.assign(&[p(20, 0, 9, "new.exe"), p(21, 10, 3, "b.exe")]);
        assert_eq!(owners, [Owner::Other, Owner::App(0)]);
    }

    #[test]
    fn parent_loops_end() {
        let mut t = Tracker::new(vec![spec("app")], OWN);
        let owners = t.assign(&[p(1, 2, 5, "a"), p(2, 1, 5, "b"), p(3, 3, 5, "c")]);
        assert_eq!(owners, [Owner::Other; 3]);
    }
}
