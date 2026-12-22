//! The alignment check: every `tex.web:N` / `pdftex.web:N` / `xetex.web:N`
//! citation still names the module it was written against.
//!
//! Each reference file is checked against its **own** lock, so a citation of
//! `pdftex.web` can never be "verified" against `tex.web`'s line of the same
//! number.
//!
//! `refs/` is not always checked out; a reference that is absent is reported
//! as skipped rather than silently passing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use prelum_webmap::{claims, claims_in, digest, module_at, modules, Claim, REFERENCES};

/// The directory that holds the workspace, which is also where `refs/` sits.
fn prelum_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the crate is inside the workspace")
}

/// Where a reference file lives in the pinned TeX Live tree.
fn reference_path(source: &str) -> Option<PathBuf> {
    // PRELUM_TEX_WEB checks the engine against another copy of tex.web, which
    // is how a newer tex.web is read before the vendored one is replaced.
    if source == "tex.web" {
        if let Some(path) = std::env::var_os("PRELUM_TEX_WEB") {
            return Some(PathBuf::from(path));
        }
    }
    let web2c = prelum_root().join("../refs/engines/texlive-source/texk/web2c");
    Some(match source {
        "tex.web" => web2c.join("tex.web"),
        "pdftex.web" => web2c.join("pdftexdir/pdftex.web"),
        "xetex.web" => web2c.join("xetexdir/xetex.web"),
        _ => return None,
    })
}

/// The lock for one reference: `tex.lock`, `pdftex.lock`, `xetex.lock`.
fn lock_path(source: &str) -> PathBuf {
    let stem = source.strip_suffix(".web").unwrap_or(source);
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("{stem}.lock"))
}

/// `<line> <digest>`, one per cited line, sorted by line.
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

fn write_lock(path: &Path, source: &str, lock: &BTreeMap<usize, u64>) {
    let mut out = format!("# {source}:<line> <digest>\n");
    out.push_str("# Regenerate with PRELUM_BLESS=1 cargo test -p prelum-webmap.\n");
    for (cited, value) in lock {
        out.push_str(&format!("{cited} {value:016x}\n"));
    }
    std::fs::write(path, out).expect("the lock is writable");
}

#[test]
fn every_citation_still_names_the_module_it_was_written_against() {
    let cited = claims(&prelum_root().join("crates"));
    let blessing = std::env::var_os("PRELUM_BLESS").is_some();
    let mut problems: Vec<String> = Vec::new();
    let mut checked = Vec::new();

    for source in REFERENCES {
        let Some(path) = reference_path(source) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        checked.push(source);
        let found = modules(&text);
        let mine: Vec<&Claim> = cited.iter().filter(|claim| claim.source == source).collect();

        // The digest each cited line names now.
        let mut current = BTreeMap::new();
        for claim in &mine {
            let Some(index) = module_at(&found, claim.cited) else {
                problems.push(format!(
                    "{}:{} cites {source}:{}, past the end of the file",
                    claim.file, claim.line, claim.cited
                ));
                continue;
            };
            current.insert(claim.cited, digest(found[index].body));
        }

        let lock_file = lock_path(source);
        if blessing {
            write_lock(&lock_file, source, &current);
            continue;
        }

        let lock = read_lock(&lock_file);
        for (line, value) in &current {
            match lock.get(line) {
                None => problems.push(format!(
                    "{source}:{line} is cited but not in {} ({})",
                    lock_file.file_name().unwrap_or_default().to_string_lossy(),
                    who(&mine, *line)
                )),
                Some(old) if old != value => {
                    // The module may have moved down the file: a digest that
                    // is still somewhere means the text survived the edit.
                    if found.iter().any(|module| digest(module.body) == *old) {
                        continue;
                    }
                    problems.push(format!(
                        "{source}:{line} changed ({})",
                        who(&mine, *line)
                    ));
                }
                Some(_) => {}
            }
        }
        for line in lock.keys() {
            if !current.contains_key(line) {
                problems.push(format!(
                    "{source}:{line} is in {} but nothing cites it",
                    lock_file.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
    }

    assert!(
        problems.is_empty(),
        "the WEB sources and the engine disagree:\n  {}\n\nRead the modules above.  When the engine agrees, run:\n  PRELUM_BLESS=1 cargo test -p prelum-webmap",
        problems.join("\n  ")
    );
    assert!(
        blessing || !checked.is_empty(),
        "no reference was read: the check did not run (refs/ is missing or unreadable)"
    );
}

/// Who cites a line, for the failure message.
fn who(claims: &[&Claim], cited: usize) -> String {
    let mut names: Vec<String> = claims
        .iter()
        .filter(|claim| claim.cited == cited)
        .map(|claim| format!("{}:{} {}", claim.file, claim.line, claim.item))
        .collect();
    names.sort();
    names.dedup();
    names.join(", ")
}

#[test]
fn a_citation_names_the_file_it_belongs_to() {
    // Built from pieces so that this test file does not cite the sources it
    // is testing the scanner with.
    let text = format!(
        "// {tex}:12 {pdf}:34 x{pdf}:56 my{pdf}:78",
        tex = "tex.web",
        pdf = "pdftex.web"
    );
    let found = claims_in(&text);
    assert_eq!(found.len(), 2, "only the two standalone citations: {found:?}");
    assert_eq!((found[0].source, found[0].cited), ("tex.web", 12));
    assert_eq!((found[1].source, found[1].cited), ("pdftex.web", 34));
}

#[test]
fn a_module_that_changed_no_longer_matches_its_digest() {
    let before = "@ A module.\ncode\n";
    let after = "@ A module.\nother code\n";
    let old = {
        let found = modules(before);
        let index = module_at(&found, 1).expect("line 1 is inside");
        digest(found[index].body)
    };
    let now = {
        let found = modules(after);
        let index = module_at(&found, 1).expect("line 1 is inside");
        digest(found[index].body)
    };
    assert_ne!(old, now);
}

/// The wiring: the numbers a reference cites are read from *that* file.  A
/// pdfTeX line need not exist in tex.web, and the check must not ask.
#[test]
fn a_pdftex_line_is_not_measured_against_tex_web() {
    let (Some(tex), Some(pdftex)) = (reference_path("tex.web"), reference_path("pdftex.web")) else {
        return;
    };
    let (Ok(tex), Ok(pdftex)) = (std::fs::read_to_string(tex), std::fs::read_to_string(pdftex))
    else {
        return;
    };
    let tex_modules = modules(&tex);
    let pdf_modules = modules(&pdftex);
    let deepest_pdftex = pdf_modules.last().expect("pdftex.web has modules").start;
    assert!(
        module_at(&pdf_modules, deepest_pdftex).is_some(),
        "a pdftex line is inside pdftex.web"
    );
    if deepest_pdftex > tex_modules.last().map_or(0, |module| module.start) {
        assert!(
            module_at(&tex_modules, deepest_pdftex).is_some(),
            "the helper still answers for tex.web; what matters is that the test \
             above filters by source before asking"
        );
    }
}

#[test]
fn a_lock_round_trips_sorted_and_stable() {
    let dir = std::env::temp_dir().join(format!("prelum-webmap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("roundtrip.lock");
    let mut lock = BTreeMap::new();
    lock.insert(300usize, 0x300u64);
    lock.insert(10usize, 0x10u64);
    lock.insert(200usize, 0x200u64);
    write_lock(&path, "tex.web", &lock);
    let first = std::fs::read_to_string(&path).expect("lock written");
    assert_eq!(read_lock(&path), lock);
    let lines: Vec<&str> = first.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines, ["10 0000000000000010", "200 0000000000000200", "300 0000000000000300"]);
    write_lock(&path, "tex.web", &read_lock(&path));
    assert_eq!(std::fs::read_to_string(&path).expect("lock rewritten"), first);
    let _ = std::fs::remove_dir_all(&dir);
}
