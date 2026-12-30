//! Development tool: scans a folder and prints totals, for timing and checking the scanner.
//!
//! `cargo run --release --example scan -- <path> [--threads N] [--audit N] [--json]`
//!
//! `--audit N` (Windows) looks up every Nth file directly and compares sizes.

use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::{Duration, Instant};
use std::{env, io};

use storr::listing::normalize_root;
use storr::scanner::{default_threads, scan};
use storr::tree::{NodeId, Tree};

struct Options {
    path: PathBuf,
    threads: usize,
    audit: Option<usize>,
    json: bool,
}

fn main() {
    let options = options().unwrap_or_else(|problem| {
        eprintln!("{problem}\nusage: scan <path> [--threads N] [--audit N] [--json]");
        exit(2);
    });
    let started = Instant::now();
    let (tree, first) = run(&options, started).unwrap_or_else(|error| {
        eprintln!("cannot scan {}: {error}", options.path.display());
        exit(1);
    });
    let took = started.elapsed();
    let audit = options.audit.map(|every| Audit::run(&tree, every));

    if options.json {
        print_json(&tree, first, took, audit.as_ref());
    } else {
        print_text(&tree, first, took, audit.as_ref());
    }
}

fn options() -> Result<Options, String> {
    let mut path = None;
    let mut options = Options {
        path: PathBuf::new(),
        threads: default_threads(),
        audit: None,
        json: false,
    };
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |name: &str| {
            let value = args
                .next()
                .and_then(|v| v.to_str()?.parse().ok())
                .filter(|n| *n > 0);
            value.ok_or(format!("{name} needs a number above 0"))
        };
        match arg.to_str() {
            Some("--threads") => options.threads = number("--threads")?,
            Some("--audit") if cfg!(windows) => options.audit = Some(number("--audit")?),
            Some("--json") => options.json = true,
            Some(other) if other.starts_with("--") => {
                return Err(format!("unknown option {other}"));
            }
            _ if path.is_none() => path = Some(PathBuf::from(arg)),
            _ => return Err("only one path can be scanned".into()),
        }
    }
    options.path = path.ok_or("no path given")?;
    Ok(options)
}

/// Scans to the end. Also returns how long the first folder took to arrive.
fn run(options: &Options, started: Instant) -> io::Result<(Tree, Duration)> {
    let root = normalize_root(&options.path)?;
    let scan = scan(&root, options.threads)?;
    let mut tree = Tree::new(root);
    let mut first = None;
    for message in &scan.messages {
        first.get_or_insert_with(|| started.elapsed());
        tree.apply(message);
    }
    Ok((tree, first.unwrap_or_default()))
}

fn everything(tree: &Tree) -> impl Iterator<Item = NodeId> {
    let mut waiting = vec![tree.root()];
    std::iter::from_fn(move || {
        let id = waiting.pop()?;
        waiting.extend(tree.children(id));
        Some(id)
    })
}

/// How listed sizes compare with looking files up one by one.
#[derive(Default)]
struct Audit {
    checked: u64,
    differ: u64,
    unopened: u64,
    /// Space used by the checked files, as looked up.
    actual: u64,
    /// Listed minus actual, over all checked files.
    net: i64,
    largest: Vec<(i64, PathBuf)>,
    /// Repeat links checked, and how many of those turned out to have only one name.
    links: u64,
    false_links: u64,
}

impl Audit {
    #[cfg(windows)]
    fn run(tree: &Tree, every: usize) -> Self {
        use storr::entry::EntryKind;
        let mut audit = Self::default();
        let files = everything(tree).filter(|id| tree.kind(*id) == EntryKind::File);
        for id in files.step_by(every) {
            let path = tree.path(id);
            let Ok(actual) = storr::listing::windows::file_sizes(&path) else {
                audit.unopened += 1;
                continue;
            };
            if tree.is_repeat_link(id) {
                audit.links += 1;
                audit.false_links += u64::from(actual.links < 2);
                continue;
            }
            let difference = tree.sizes(id).on_disk as i64 - actual.on_disk as i64;
            audit.checked += 1;
            audit.actual += actual.on_disk;
            audit.net += difference;
            if difference != 0 {
                audit.differ += 1;
                audit.largest.push((difference, path));
            }
        }
        audit
            .largest
            .sort_by_key(|(difference, _)| std::cmp::Reverse(difference.abs()));
        audit.largest.truncate(10);
        audit
    }

    #[cfg(not(windows))]
    fn run(_: &Tree, _: usize) -> Self {
        unreachable!("--audit is only accepted on Windows")
    }

    fn percent(&self) -> f64 {
        self.net as f64 * 100.0 / self.actual.max(1) as f64
    }
}

fn print_json(tree: &Tree, first: Duration, took: Duration, audit: Option<&Audit>) {
    let sizes = tree.sizes(tree.root());
    let (files, folders) = tree.counts();
    let mut line = format!(
        r#"{{"on_disk":{},"apparent":{},"files":{files},"folders":{folders},"unread":{},"repeat_links":{},"ms":{},"first_ms":{}"#,
        sizes.on_disk,
        sizes.apparent,
        tree.unread().len(),
        repeat_links(tree),
        took.as_millis(),
        first.as_millis(),
    );
    if let Some(a) = audit {
        line += &format!(
            r#","audited":{},"audit_differ":{},"audit_unopened":{},"audit_net":{},"audit_percent":{:.4},"audit_links":{},"audit_false_links":{}"#,
            a.checked,
            a.differ,
            a.unopened,
            a.net,
            a.percent(),
            a.links,
            a.false_links
        );
    }
    println!("{line}}}");
}

fn print_text(tree: &Tree, first: Duration, took: Duration, audit: Option<&Audit>) {
    let sizes = tree.sizes(tree.root());
    let (files, folders) = tree.counts();
    let mut top: Vec<NodeId> = tree.children(tree.root()).collect();
    top.sort_by_key(|id| std::cmp::Reverse(tree.sizes(*id).on_disk));
    for id in top.into_iter().take(10) {
        println!(
            "{:>10}  {}",
            human(tree.sizes(id).on_disk),
            Path::new(tree.name(id)).display()
        );
    }
    println!(
        "\nspace used    {} ({} bytes)",
        human(sizes.on_disk),
        sizes.on_disk
    );
    println!(
        "file sizes    {} ({} bytes)",
        human(sizes.apparent),
        sizes.apparent
    );
    println!(
        "files         {files}, of which {} are repeat links",
        repeat_links(tree)
    );
    println!(
        "folders       {folders}, of which {} could not be read",
        tree.unread().len()
    );
    println!(
        "time          {} ms, first folder after {} ms",
        took.as_millis(),
        first.as_millis()
    );
    if let Some(a) = audit {
        println!(
            "\naudit         {} files checked, {} could not be opened",
            a.checked, a.unopened
        );
        println!(
            "differences   {} files, {} bytes net, {:.4}%",
            a.differ,
            a.net,
            a.percent()
        );
        println!("repeat links  {} checked, {} wrong", a.links, a.false_links);
        for (difference, path) in &a.largest {
            println!("{difference:>+14}  {}", path.display());
        }
    }
}

fn repeat_links(tree: &Tree) -> usize {
    everything(tree)
        .filter(|id| tree.is_repeat_link(*id))
        .count()
}

fn human(bytes: u64) -> String {
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < 4 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", ["B", "KB", "MB", "GB", "TB"][unit])
}
