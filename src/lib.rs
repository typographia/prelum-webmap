//! The map from this engine back to `tex.web`.
//!
//! Every function in the engine cites the `tex.web` line it transcribes, as
//! `tex.web:19552` in a comment.  Those citations are the alignment with the
//! reference: when `tex.web` changes, the text a citation points into changes
//! with it, and this crate is what notices.
//!
//! The unit of review is the *module*, not the line: a WEB module is the chunk
//! that starts at a line beginning with `@ `, `@d`, `@f`, `@p`, `@*` or
//! `@<name@>=`.  A citation points into the prose of a module and the code
//! below it, so the module is what a reviewer reads when it changes.
//!
//! The check is content addressed.  The lock stores a digest of the module
//! each citation names, so inserting a module above it does not raise a false
//! alarm, and editing the module does.

/// One WEB module: the line it starts on and its text.
#[derive(Debug)]
pub struct Module<'a> {
    /// The 1-based line the module starts on.
    pub start: usize,
    /// The module's text, including its starting line.
    pub body: &'a str,
}

/// One `tex.web:N` citation: where it is and what it names.
#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    /// The Rust file, relative to the directory that was scanned.
    pub file: String,
    /// The 1-based line in that file.
    pub line: usize,
    /// The `tex.web` line the citation names.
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

/// Every `tex.web:N` citation under `root`, sorted by file and line.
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
                scan(&path, root, &text, &mut out);
            }
        }
    }
    out.sort_by(|a, b| (a.file.as_str(), a.line, a.cited).cmp(&(b.file.as_str(), b.line, b.cited)));
    out
}

/// The citations of one file, with the function each one sits in.
fn scan(path: &std::path::Path, root: &std::path::Path, text: &str, out: &mut Vec<Claim>) {
    let file = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned();
    let mut item = String::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(name) = function_name(line) {
            item = name;
        }
        let mut rest = line;
        while let Some(at) = rest.find("tex.web:") {
            rest = &rest[at + "tex.web:".len()..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                continue;
            }
            let Ok(cited) = digits.parse() else {
                continue;
            };
            out.push(Claim {
                file: file.clone(),
                line: index + 1,
                cited,
                item: item.clone(),
            });
            rest = &rest[digits.len()..];
        }
    }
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
