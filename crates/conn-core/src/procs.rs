//! What the Processes page shows about one process, how it is searched and how
//! processes form a tree.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Counted by Windows for every process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// Milliseconds spent in the program's own code.
    pub user_time: u64,
    /// Times its threads were switched in, since each started.
    pub switches: u64,
    pub virtual_size: u64,
    /// Memory it has asked Windows to back.
    pub commit: u64,
    /// Memory in RAM it shares with other programs.
    pub shared: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub hard_faults: u32,
    pub read_ops: u64,
    pub write_ops: u64,
    pub other_ops: u64,
    pub other_bytes: u64,
    pub peak_threads: u32,
    /// Every thread is waiting because someone suspended it.
    pub suspended: bool,
}

/// Facts read only while the Processes page is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub pid: u32,
    pub parent: u32,
    /// Seconds since 1970.
    pub started: u64,
    pub path: String,
    pub command: String,
    pub user: String,
    pub session: u32,
    pub priority: &'static str,
    pub threads: u32,
    pub handles: u32,
    /// Memory that is this process's alone.
    pub private: u64,
    /// Processor time used since it started, in milliseconds.
    pub cpu_time: u64,
    /// `None` when Windows will not say.
    pub elevated: Option<bool>,
    pub arch: &'static str,
    /// The title of its front window, empty when it has none.
    pub title: String,
    pub description: String,
    pub company: String,
    pub version: String,
    pub kernel_time: u64,
    pub peak: u64,
    pub page_faults: u32,
    /// Bytes since it started.
    pub read: u64,
    pub written: u64,
    /// Bytes a second, since the last look.
    pub read_rate: u64,
    pub write_rate: u64,
    /// The kind of graphics engine it keeps busiest ("3D"), empty when idle.
    pub gpu_engine: String,
    /// The same for the neural processor.
    pub npu_engine: String,
    /// Its window has stopped answering.
    pub hung: bool,
    /// Use of the neural processor, percent, on PCs that have one.
    pub npu: Option<f32>,
    /// What Windows counts for every process without it being opened.
    pub counters: Counters,
    /// Thread switches a second since the last look.
    pub switch_rate: u64,
    /// Cores it may run on, 0 when not said.
    pub cores: u32,
    /// "Very low", "Low", "Normal" or "High"; empty when not said.
    pub io_priority: &'static str,
    /// Windows is saving power on it.
    pub efficiency: bool,
    /// "Signed", "Unsigned" or "Bad signature"; empty while unknown.
    pub signed: &'static str,
    /// Who signed it, empty when unknown.
    pub signer: String,
    /// The titles of all its windows.
    pub windows: Vec<String>,
    /// "Very low" to "Normal"; empty when not said.
    pub memory_priority: &'static str,
    /// Graphics memory of its own, bytes.
    pub gpu_memory: Option<u64>,
}

/// The words a search can be matched against.
pub struct Fields<'a> {
    pub name: &'a str,
    pub pid: Option<u32>,
    pub info: Option<&'a Info>,
}

fn term(word: &str, fields: &Fields) -> bool {
    let has = |value: &str, part: &str| value.to_lowercase().contains(part);
    let info = fields.info;
    let pid = |part: &str| fields.pid.is_some_and(|p| p.to_string() == part);
    let text = |get: fn(&Info) -> &str, part: &str| info.is_some_and(|i| has(get(i), part));
    match word.split_once(':') {
        Some(("name", part)) => has(fields.name, part),
        Some(("pid", part)) => pid(part),
        Some(("path", part)) => text(|i| &i.path, part),
        Some(("cmd", part)) => text(|i| &i.command, part),
        Some(("user", part)) => text(|i| &i.user, part),
        Some(("title", part)) => text(|i| &i.title, part),
        Some(("company", part)) => text(|i| &i.company, part),
        // A drive letter and the like: search it as plain text.
        _ => {
            has(fields.name, word)
                || pid(word)
                || text(|i| &i.path, word)
                || text(|i| &i.command, word)
                || text(|i| &i.title, word)
        }
    }
}

/// Words must all match; `|` between them means either side.
pub fn matches(query: &str, fields: &Fields) -> bool {
    let query = query.to_lowercase();
    let mut groups = query
        .split('|')
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .peekable();
    if groups.peek().is_none() {
        return true;
    }
    groups.any(|group| group.split_whitespace().all(|word| term(word, fields)))
}

/// What can be done to a process's windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Front,
    Restore,
    Minimize,
    Maximize,
    Close,
}

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub pid: u32,
    pub parent: u32,
    pub started: u64,
}

/// The parent of each process, where it is one. Windows reuses process ids, so
/// a "parent" that started after its child is not one.
fn parents(nodes: &[Node]) -> HashMap<u32, u32> {
    let started: HashMap<u32, u64> = nodes.iter().map(|n| (n.pid, n.started)).collect();
    nodes
        .iter()
        .filter(|n| {
            n.parent != n.pid
                && started
                    .get(&n.parent)
                    .is_some_and(|parent| *parent <= n.started)
        })
        .map(|n| (n.pid, n.parent))
        .collect()
}

/// The processes below one, nearest first.
pub fn descendants(nodes: &[Node], root: u32) -> Vec<u32> {
    let parents = parents(nodes);
    let mut found = vec![root];
    let mut seen = HashSet::from([root]);
    let mut at = 0;
    while at < found.len() {
        let above = found[at];
        for node in nodes {
            if parents.get(&node.pid) == Some(&above) && seen.insert(node.pid) {
                found.push(node.pid);
            }
        }
        at += 1;
    }
    found.remove(0);
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub pid: u32,
    pub depth: u16,
    pub children: bool,
}

/// The tree in the order shown, siblings sorted by `order`, leaving out what is
/// under a closed process.
pub fn tree(
    nodes: &[Node],
    order: impl Fn(u32, u32) -> Ordering,
    closed: &BTreeSet<u32>,
) -> Vec<Line> {
    let parents = parents(nodes);
    let mut below: HashMap<Option<u32>, Vec<u32>> = HashMap::new();
    for node in nodes {
        below
            .entry(parents.get(&node.pid).copied())
            .or_default()
            .push(node.pid);
    }
    for list in below.values_mut() {
        list.sort_by(|a, b| order(*a, *b).then(a.cmp(b)));
    }
    let mut lines = Vec::with_capacity(nodes.len());
    let mut seen = HashSet::new();
    let mut stack: Vec<(u32, u16)> = below
        .get(&None)
        .into_iter()
        .flatten()
        .rev()
        .map(|pid| (*pid, 0))
        .collect();
    while let Some((pid, depth)) = stack.pop() {
        if !seen.insert(pid) {
            continue;
        }
        let under = below.get(&Some(pid));
        lines.push(Line {
            pid,
            depth,
            children: under.is_some(),
        });
        if !closed.contains(&pid) {
            for child in under.into_iter().flatten().rev() {
                stack.push((*child, depth + 1));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_words_fields_and_either() {
        let info = Info {
            path: r"C:\Games\Fortnite\game.exe".to_owned(),
            user: "me".to_owned(),
            title: "Battle".to_owned(),
            ..Info::default()
        };
        let fields = Fields {
            name: "Fortnite",
            pid: Some(42),
            info: Some(&info),
        };
        for yes in [
            "",
            "fort",
            "42",
            "pid:42",
            "path:games user:me",
            "chrome | title:batt",
            r"c:\games",
            "name:fort battle",
        ] {
            assert!(matches(yes, &fields), "{yes}");
        }
        for no in ["chrome", "pid:4", "user:you", "fort chrome"] {
            assert!(!matches(no, &fields), "{no}");
        }
    }

    #[test]
    fn a_tree_ignores_reused_ids() {
        let node = |pid, parent, started| Node {
            pid,
            parent,
            started,
        };
        // 4 claims 3 as parent but is older than 3: the id was reused.
        let nodes = [
            node(1, 0, 10),
            node(2, 1, 11),
            node(3, 2, 12),
            node(4, 3, 5),
        ];
        let lines = tree(&nodes, |a, b| a.cmp(&b), &BTreeSet::new());
        let shape: Vec<(u32, u16)> = lines.iter().map(|l| (l.pid, l.depth)).collect();
        assert_eq!(shape, [(1, 0), (2, 1), (3, 2), (4, 0)]);
        assert_eq!(descendants(&nodes, 1), [2, 3]);
        let closed = tree(&nodes, |a, b| a.cmp(&b), &BTreeSet::from([2]));
        assert_eq!(closed.len(), 3);
    }
}
