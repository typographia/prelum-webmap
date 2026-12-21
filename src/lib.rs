//! The map from this engine back to the WEB sources.
//!
//! Every function in the engine cites the WEB line it transcribes, as
//! `tex.web:19552` or `pdftex.web:37518` in a comment.  Those citations are
//! the alignment with the reference: when a source changes, the text a
//! citation points into changes with it, and this crate is what notices.
//!
//! The unit of review is the *module*, not the line: a WEB module is the chunk
//! that starts at a line beginning with `@ `, `@d`, `@f`, `@p`, `@*` or
//! `@<name@>=`.  A citation points into the prose of a module and the code
//! below it, so the module is what a reviewer reads when it changes.
//!
//! The check is content addressed.  Each reference file has its own lock of
//! module digests, so `pdftex.web:37518` is checked against `pdftex.web` and
//! never against `tex.web`'s line 37518: a citation can only be verified
//! against the file it names.  Inserting a module above a citation does not
//! raise a false alarm, and editing the module does.
//!
//! Only `.web` files are parsed ([`REFERENCES`]).  Change files such as
//! `etex.ch` and the LuaTeX C sources have their own module structure, so a
//! citation of theirs is recorded in the comment and not checked here; they
//! are never silently compared against another file.

/// The reference files whose citations are checked, in report order.
///
/// A `.web` file name is also the word a citation starts with, so `pdftex.web`
/// cites as `pdftex.web:123`.
pub const REFERENCES: [&str; 3] = ["tex.web", "pdftex.web", "xetex.web"];

/// One WEB module: the line it starts on and its text.
#[derive(Debug)]
pub struct Module<'a> {
    /// The 1-based line the module starts on.
    pub start: usize,
    /// The module's text, including its starting line.
    pub body: &'a str,
}

/// One citation: where it is and what it names.
#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    /// The Rust file, relative to the directory that was scanned.  Empty for
    /// a claim read from a string rather than a file.
    pub file: String,
    /// The 1-based line in that file.
    pub line: usize,
    /// The reference file the citation names, one of [`REFERENCES`].
    pub source: &'static str,
    /// The line of that reference the citation names.
    pub cited: usize,
    /// The function the citation is in, when one was found above it.
    pub item: String,
}

/// The first module of the file, then every line that opens a new one.
#[must_use]
pub fn modules(text: &str) -> Vec<Module<'_>> {
    let mut out = Vec::new();
    let mut start = 1;
    let mut begin = 0;
    let mut offset = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        if index > 0 && opens_module(line) {
            out.push(Module {
                start,
                body: &text[begin..offset],
            });
            start = index + 1;
            begin = offset;
        }
        offset += line.len();
    }
    if begin < text.len() {
        out.push(Module {
            start,
            body: &text[begin..],
        });
    }
    out
}

/// Whether a line starts a new module.
///
/// `@!` (a Pascal line that `stat` may drop), `@.`, `@^`, `@:`, `@t`, `@#`,
/// `@+`, `@'` and `@{` are control texts inside a module, not boundaries.
fn opens_module(line: &str) -> bool {
    let mut chars = line.chars();
    if chars.next() != Some('@') {
        return false;
    }
    matches!(chars.next(), Some(' ' | 'd' | 'f' | 'p' | '*' | '<'))
}

/// The module a 1-based line falls in, if the line is inside the file.
#[must_use]
pub fn module_at(modules: &[Module<'_>], line: usize) -> Option<usize> {
    modules.iter().rposition(|module| module.start <= line)
}

/// A digest of a module's text, with whitespace runs collapsed.
///
/// FNV-1a, so the lock is a hex number rather than a dependency.  Collapsing
/// whitespace means reflowing a comment does not look like an edit.
#[must_use]
pub fn digest(body: &str) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    let mut space = false;
    for byte in body.trim().bytes() {
        if byte.is_ascii_whitespace() {
            space = true;
            continue;
        }
        if space {
            hash ^= u64::from(b' ');
            hash = hash.wrapping_mul(PRIME);
            space = false;
        }
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Every citation under `root` of any reference in [`REFERENCES`], sorted.
#[must_use]
pub fn claims(root: &std::path::Path) -> Vec<Claim> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let skip = path
                    .file_name()
                    .is_some_and(|name| name == "target" || name == ".git");
                if !skip {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let file = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                for mut claim in claims_in(&text) {
                    claim.file = file.clone();
                    out.push(claim);
                }
            }
        }
    }
    out.sort_by(|a, b| {
        (a.source, a.file.as_str(), a.line, a.cited).cmp(&(b.source, b.file.as_str(), b.line, b.cited))
    });
    out
}

/// The citations in one chunk of Rust source, with `file` left empty.
///
/// A citation is `<file>.web:<line>`, and the name must stand on its own:
/// the character before it may not be a letter, a digit, a dot or a dash, so
/// `pdftex.web:37518` cites pdftex and never tex, and `mypdftex.web:1` cites
/// nothing.
#[must_use]
pub fn claims_in(text: &str) -> Vec<Claim> {
    let mut out = Vec::new();
    let mut item = String::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(name) = function_name(line) {
            item = name;
        }
        for source in REFERENCES {
            for (cited, _) in citations_of(line, source) {
                out.push(Claim {
                    file: String::new(),
                    line: index + 1,
                    source,
                    cited,
                    item: item.clone(),
                });
            }
        }
    }
    out
}

/// Every `<source>:<digits>` in a line whose name stands on its own.
fn citations_of(line: &str, source: &'static str) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = line[from..].find(source) {
        let start = from + at;
        from = start + source.len();
        // The name stands on its own: `mypdftex.web` and `xpdftex.web` are
        // different words, and so is a path segment ending in the name.
        let stands_alone = start == 0
            || !line.as_bytes()[start - 1].is_ascii_alphanumeric()
                && !matches!(line.as_bytes()[start - 1], b'.' | b'-' | b'_');
        if !stands_alone {
            continue;
        }
        let Some(rest) = line[from..].strip_prefix(':') else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let Ok(cited) = digits.parse() else {
            continue;
        };
        out.push((cited, source));
        from += 1 + digits.len();
    }
    out
}

/// The name of the function a line declares, if it declares one.
fn function_name(line: &str) -> Option<String> {
    let at = line.find("fn ")?;
    let rest = &line[at + 3..];
    let name: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}
