//! The alignment check: every `tex.web:N` citation still names the module it
//! was written against.
//!
//! `refs/` is not always checked out; without `tex.web` there is nothing to
//! compare against and the test returns.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use prelum_webmap::{claims, digest, module_at, modules, Claim};

/// The directory that holds the workspace, which is also where `refs/` sits.
fn prelum_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the crate is inside the workspace")
}

fn tex_web_path() -> PathBuf {
    // PRELUM_TEX_WEB checks the engine against another copy, which is how a
    // newer tex.web is read before the vendored one is replaced.
    if let Some(path) = std::env::var_os("PRELUM_TEX_WEB") {
        return PathBuf::from(path);
    }
    prelum_root().join("../refs/engines/texlive-source/texk/web2c/tex.web")
}

fn lock_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("web.lock")
}

/// `tex.web:<line> <digest>`, one per cited line, sorted by line.
fn read_lock(path: &Path) -> BTreeMap<usize, u64> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(cited), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let (Ok(cited), Ok(value)) = (cited.parse(), u64::from_str_radix(value, 16)) {
            out.insert(cited, value);
        }
    }
    out
}

fn write_lock(path: &Path, lock: &BTreeMap<usize, u64>) {
    let mut out = String::from("# tex.web:<line> <digest>\n");
    out.push_str("# Regenerate with PRELUM_BLESS=1 cargo test -p prelum-webmap.\n");
    for (cited, value) in lock {
        out.push_str(&format!("{cited} {value:016x}\n"));
    }
    std::fs::write(path, out).expect("the lock is writable");
}

#[test]
fn every_citation_still_names_the_module_it_was_written_against() {
    let Ok(text) = std::fs::read_to_string(tex_web_path()) else {
        return;
    };
    let found = modules(&text);
    let cited = claims(&prelum_root().join("crates"));

    // The digest each cited line names now.
    let mut current = BTreeMap::new();
    for claim in &cited {
        let Some(index) = module_at(&found, claim.cited) else {
            panic!(
                "{}:{} cites tex.web:{}, past the end of the file",
                claim.file, claim.line, claim.cited
            );
        };
        current.insert(claim.cited, digest(found[index].body));
    }

    let lock = read_lock(&lock_path());
    if std::env::var_os("PRELUM_BLESS").is_some() {
        write_lock(&lock_path(), &current);
        return;
    }

    let mut problems: Vec<String> = Vec::new();
    for (line, value) in &current {
        match lock.get(line) {
            None => problems.push(format!(
                "tex.web:{line} is cited but not in web.lock ({})",
                who(&cited, *line)
            )),
            Some(old) if old != value => {
                // The module may have moved down the file: a digest that is
                // still somewhere means the text survived the edit.
                if found.iter().any(|module| digest(module.body) == *old) {
                    continue;
                }
                problems.push(format!("tex.web:{line} changed ({})", who(&cited, *line)));
            }
            Some(_) => {}
        }
    }
    for line in lock.keys() {
        if !current.contains_key(line) {
            problems.push(format!(
                "tex.web:{line} is in web.lock but nothing cites it"
            ));
        }
    }

    assert!(
        problems.is_empty(),
        "tex.web and the engine disagree:\n  {}\n\nRead the modules above.  When the engine agrees, run:\n  PRELUM_BLESS=1 cargo test -p prelum-webmap",
        problems.join("\n  ")
    );
}

/// Who cites a line, for the failure message.
fn who(claims: &[Claim], cited: usize) -> String {
    let mut names: Vec<String> = claims
        .iter()
        .filter(|claim| claim.cited == cited)
        .map(|claim| format!("{}:{} {}", claim.file, claim.line, claim.item))
        .collect();
    names.sort();
    names.dedup();
    names.join(", ")
}
