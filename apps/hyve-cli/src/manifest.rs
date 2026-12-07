//! Edits to a workspace's root `Cargo.toml` for `hyve add` and `hyve remove`
//! (`docs/01-dx-and-dsl.md` §2, "모노레포와 `hyve add`/`hyve remove`").
//!
//! Only the tables hyve owns there are read, each on its own: a line scan
//! finds the table's header and the next header, and hyve-parser reads that
//! slice alone, so syntax it does not take elsewhere in the file (`[[bin]]`,
//! multi-line strings) never matters. Every key and array element keeps its
//! span, and the edits are made with them on the original text: a whole line
//! where an element has a line of its own, a few characters where it shares
//! one. Everything outside the edited span stays byte for byte, comments and
//! line endings included.
//!
//! When the slice cannot be read the edit is refused with [`Unreadable`],
//! which says where, so that the line can be added by hand.

use std::ops::Range;

use hyve_parser::{Spanned, TomlTable, TomlValue, parse_toml};

/// Why a table of the root manifest cannot be edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unreadable {
    /// The 1-based line in the file; 0 when it is about the file as a whole.
    pub(crate) line: usize,
    /// What hyve does not read there, in a few words.
    pub(crate) why: String,
}

impl Unreadable {
    /// "line 9: multi-line strings", or what it is about.
    pub(crate) fn place(&self) -> String {
        if self.line == 0 {
            self.why.clone()
        } else {
            format!("line {}: {}", self.line, self.why)
        }
    }
}

/// The line ending the file uses.
fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// The 1-based line of byte `at`.
fn line_of(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].matches('\n').count() + 1
}

/// Where the line holding byte `at` starts.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// Where the line holding byte `at` ends: its `\n` (or the end of the text).
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// The line after the one holding `at`: past its `\n`.
fn next_line(text: &str, at: usize) -> usize {
    (line_end(text, at) + 1).min(text.len())
}

/// A table header's dotted name (`workspace.dependencies`), if `line` is a
/// header: `[name]` or `[[name]]`, then nothing or a comment.
fn header(line: &str) -> Option<(String, bool)> {
    let t = line.trim();
    let (inner, rest, array) = if let Some(t) = t.strip_prefix("[[") {
        let close = t.find("]]")?;
        (&t[..close], &t[close + 2..], true)
    } else {
        let t = t.strip_prefix('[')?;
        let close = t.find(']')?;
        (&t[..close], &t[close + 1..], false)
    };
    let rest = rest.trim();
    if inner.trim().is_empty() || !(rest.is_empty() || rest.starts_with('#')) {
        return None;
    }
    let name: Vec<&str> = inner.split('.').map(str::trim).collect();
    Some((name.join("."), array))
}

/// Where the first line starts: after a byte order mark, which Cargo
/// accepts and some Windows editors write. It stays in the file; no edit
/// reaches it.
fn first_line(text: &str) -> usize {
    if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    }
}

/// The byte range of table `name`: its header line through the line before
/// the next header (or the end of the file).
fn table(text: &str, name: &str) -> Option<Range<usize>> {
    let mut at = first_line(text);
    let mut start = None;
    while at < text.len() {
        let end = next_line(text, at);
        let line = &text[at..end];
        if let Some((found, array)) = header(line) {
            if start.is_some() {
                return start.map(|s| s..at);
            }
            if !array && found == name {
                start = Some(at);
            }
        }
        at = end;
    }
    start.map(|s| s..text.len())
}

/// The tables below `parent` that have a header of their own
/// (`[workspace.dependencies.common]`): each one's dotted name and range.
fn sub_tables(text: &str, parent: &str) -> Vec<(String, Range<usize>)> {
    let prefix = format!("{parent}.");
    let mut names: Vec<String> = Vec::new();
    let mut at = first_line(text);
    while at < text.len() {
        let end = next_line(text, at);
        if let Some((found, false)) = header(&text[at..end]) {
            if found.starts_with(&prefix) && !names.contains(&found) {
                names.push(found);
            }
        }
        at = end;
    }
    names
        .into_iter()
        .filter_map(|name| table(text, &name).map(|range| (name, range)))
        .collect()
}

/// The line holding byte `at` in backticks, without its indentation and
/// line end, and cut short when it is long: an inline table on one line can
/// run on past the window.
fn quoted_line(text: &str, at: usize) -> String {
    const SHOWN: usize = 60;
    let line = text[line_start(text, at)..line_end(text, at)].trim();
    match line.char_indices().nth(SHOWN) {
        Some((cut, _)) => format!(
            "`{} {}`",
            line[..cut].trim_end(),
            crate::brand::glyphs().ellipsis
        ),
        None => format!("`{line}`"),
    }
}

/// The table `name` (dotted) of the slice `range`, parsed on its own. Its
/// spans are relative to `range.start`.
fn parse(text: &str, range: &Range<usize>, name: &str) -> Result<TomlTable, Unreadable> {
    let slice = &text[range.clone()];
    let root = parse_toml(slice).map_err(|d| {
        let at = range.start + d.primary_span().map_or(0, |s| s.start);
        // The parser words its messages for hyve.toml; keep what it means.
        let why = d.message();
        let why = why
            .split_once(" are not supported")
            .map_or(why, |(what, _)| what);
        Unreadable {
            line: line_of(text, at),
            why: why.to_owned(),
        }
    })?;
    let mut table = &root;
    for key in name.split('.') {
        match table.get(key) {
            Some(Spanned {
                value: TomlValue::Table(t),
                ..
            }) => table = t,
            _ => {
                return Err(Unreadable {
                    line: line_of(text, range.start),
                    why: format!("[{name}] is not a table hyve can read"),
                });
            }
        }
    }
    Ok(table.clone())
}

/// `text` with `range` replaced by `with`.
fn splice(text: &str, range: Range<usize>, with: &str) -> String {
    let mut out = String::with_capacity(text.len() + with.len());
    out.push_str(&text[..range.start]);
    out.push_str(with);
    out.push_str(&text[range.end..]);
    out
}

/// Whether two member paths name the same folder: `./apps/web/` is
/// `apps/web`.
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        p.replace('\\', "/")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_owned()
    };
    norm(a) == norm(b)
}

/// An array of strings, each with its span relative to the file, and the
/// array's own span (`[` through `]`).
struct Strings {
    items: Vec<(String, Range<usize>)>,
    span: Range<usize>,
}

fn strings(
    text: &str,
    offset: usize,
    key: &str,
    value: &Spanned<TomlValue>,
) -> Result<Strings, Unreadable> {
    let not_paths = || Unreadable {
        line: line_of(text, offset + value.span.start),
        why: format!("`{key}` is not a list of paths"),
    };
    let TomlValue::Array(items) = &value.value else {
        return Err(not_paths());
    };
    let items = items
        .iter()
        .map(|item| match &item.value {
            TomlValue::String(s) => {
                Ok((s.clone(), offset + item.span.start..offset + item.span.end))
            }
            _ => Err(not_paths()),
        })
        .collect::<Result<_, _>>()?;
    Ok(Strings {
        items,
        span: offset + value.span.start..offset + value.span.end,
    })
}

/// The `[workspace]` table and its slice's start.
fn workspace(text: &str) -> Result<(TomlTable, usize, Range<usize>), Unreadable> {
    let range = table(text, "workspace").ok_or_else(|| Unreadable {
        line: 0,
        why: "no [workspace] header line".into(),
    })?;
    let ws = parse(text, &range, "workspace")?;
    Ok((ws, range.start, range))
}

/// Whether the file has a `[workspace]` header line: a workspace's root.
pub(crate) fn has_workspace(text: &str) -> bool {
    table(text, "workspace").is_some()
}

/// The paths `[workspace] members` lists, as written.
pub(crate) fn members(text: &str) -> Result<Vec<String>, Unreadable> {
    paths(text, "members")
}

/// The paths `[workspace] exclude` lists, as written.
pub(crate) fn excluded(text: &str) -> Result<Vec<String>, Unreadable> {
    paths(text, "exclude")
}

/// The list `key` of `[workspace]` (`members`, `exclude`) as written, read
/// on its own when the table cannot be read as a whole: Cargo reads a
/// multi-line string or a date elsewhere in it, which hyve does not, and
/// the list alone still tells what the workspace takes in. The table's
/// other values are stepped over whole (strings, nested arrays, inline
/// tables), so nothing in them is taken for a key or a header; the key may
/// be quoted (`"members"`). Empty when the table has no such key; an error
/// when the table cannot be stepped through.
pub(crate) fn listed(text: &str, key: &str) -> Result<Vec<String>, Unreadable> {
    let whole = match paths(text, key) {
        Ok(found) => return Ok(found),
        Err(e) => e,
    };
    let Some(range) = table(text, "workspace") else {
        return Err(whole);
    };
    let b = text.as_bytes();
    let mut at = next_line(text, range.start);
    loop {
        at = significant(text, at, text.len());
        if at >= text.len() || b[at] == b'[' {
            // The end of the file, or the next table's header.
            return Ok(Vec::new());
        }
        // The key, as written, up to its `=`.
        let after_key = match b[at] {
            b'"' | b'\'' => string_end(text, at).ok_or_else(|| whole.clone())?,
            _ => at,
        };
        let eq = after_key
            + text[after_key..line_end(text, after_key)]
                .find('=')
                .ok_or_else(|| whole.clone())?;
        let name = text[at..eq].trim();
        let name = name
            .strip_prefix('"')
            .and_then(|n| n.strip_suffix('"'))
            .or_else(|| name.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')))
            .unwrap_or(name);
        let after_eq = &text[eq + 1..];
        let value = eq + 1 + after_eq.len() - after_eq.trim_start_matches([' ', '\t']).len();
        let end = written_value_end(text, value).ok_or_else(|| whole.clone())?;
        if name == key {
            let alone = parse_toml(&text[at..end]).map_err(|_| whole.clone())?;
            let (_, found) = alone.entries().next().ok_or_else(|| whole.clone())?;
            return Ok(strings(text, at, key, found)?
                .items
                .into_iter()
                .map(|(s, _)| s)
                .collect());
        }
        at = end;
    }
}

/// Just past the string that starts at `at` (`"…"`, `'…'`, or either
/// tripled for several lines); none when it does not end.
fn string_end(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at..];
    for triple in ["\"\"\"", "'''"] {
        if let Some(inner) = rest.strip_prefix(triple) {
            // A closing run may hold up to two more quotes of the string.
            let close = inner.find(triple)?;
            let extra = inner[close + 3..]
                .bytes()
                .take(2)
                .take_while(|&c| c == triple.as_bytes()[0])
                .count();
            return Some(at + 3 + close + 3 + extra);
        }
    }
    let b = text.as_bytes();
    let quote = b[at];
    let mut i = at + 1;
    while i < b.len() && b[i] != b'\n' {
        if b[i] == b'\\' && quote == b'"' {
            i += 2;
            continue;
        }
        if b[i] == quote {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// Just past the value that starts at `at`: a string, an array or inline
/// table with all it holds, or a bare value (a number, a date) to the end
/// of its line.
fn written_value_end(text: &str, at: usize) -> Option<usize> {
    let b = text.as_bytes();
    match b.get(at)? {
        b'"' | b'\'' => string_end(text, at),
        b'[' | b'{' => {
            let mut depth = 0usize;
            let mut i = at;
            while i < b.len() {
                match b[i] {
                    b'"' | b'\'' => {
                        i = string_end(text, i)?;
                        continue;
                    }
                    b'#' => i = line_end(text, i),
                    b'[' | b'{' => depth += 1,
                    b']' | b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => Some(line_end(text, at)),
    }
}

/// The `name` of the `[package]` a manifest has, if hyve can read it.
pub(crate) fn package_name(text: &str) -> Option<String> {
    let range = table(text, "package")?;
    match parse(text, &range, "package").ok()?.get("name") {
        Some(Spanned {
            value: TomlValue::String(name),
            ..
        }) => Some(name.clone()),
        _ => None,
    }
}

/// Whether a member path is a pattern (`apps/*`) rather than a folder.
pub(crate) fn is_pattern(path: &str) -> bool {
    path.contains(['*', '?', '['])
}

/// The list `key` of `[workspace]`; empty when it has none.
fn paths(text: &str, key: &str) -> Result<Vec<String>, Unreadable> {
    let (ws, offset, _) = workspace(text)?;
    match ws.get(key) {
        None => Ok(Vec::new()),
        Some(value) => Ok(strings(text, offset, key, value)?
            .items
            .into_iter()
            .map(|(s, _)| s)
            .collect()),
    }
}

/// The keys of table `name` (`workspace.dependencies`, `workspace.package`);
/// none when the file has no such table.
pub(crate) fn keys(text: &str, name: &str) -> Result<Vec<String>, Unreadable> {
    match table(text, name) {
        None => Ok(Vec::new()),
        Some(range) => Ok(parse(text, &range, name)?
            .entries()
            .map(|(k, _)| k.value.clone())
            .collect()),
    }
}

/// Every key `text` sets below the dotted table `name`, as dotted paths
/// from it (`opt-level`, `package.notes.opt-level`), however the file writes
/// them: under `[name]`, under headers below it (`[name.package.notes]`),
/// as dotted keys in a table above it (`[profile]` with
/// `release.opt-level = 1`) or before the first header. Each table is read
/// on its own, so what hyve cannot read elsewhere in the file (`[[bin]]`,
/// a multi-line string) does not matter; an error when one of these
/// tables cannot be read.
pub(crate) fn keys_under(text: &str, name: &str) -> Result<Vec<String>, Unreadable> {
    let unquoted = |part: &str| part.trim().trim_matches('"').trim_matches('\'').to_owned();
    let path: Vec<String> = name.split('.').map(unquoted).collect();
    // Each part of the file: before the first header, then one per header.
    let mut parts: Vec<(Option<Vec<String>>, Range<usize>)> = Vec::new();
    let mut at = first_line(text);
    let mut start = at;
    let mut current: Option<Option<Vec<String>>> = Some(None);
    while at < text.len() {
        let end = next_line(text, at);
        if let Some((found, array)) = header(&text[at..end]) {
            if let Some(head) = current.take() {
                parts.push((head, start..at));
            }
            // An array of tables holds nothing below a plain table's name.
            current = (!array).then(|| Some(found.split('.').map(unquoted).collect()));
            start = at;
        }
        at = end;
    }
    if let Some(head) = current {
        parts.push((head, start..text.len()));
    }
    let mut keys = Vec::new();
    for (head, range) in parts {
        let head = head.unwrap_or_default();
        // Where `name` is, from this part's table: below it, or the part is
        // below `name` and adds its own path.
        let (down, prefix): (&[String], Vec<String>) =
            if head.len() <= path.len() && head[..] == path[..head.len()] {
                (&path[head.len()..], Vec::new())
            } else if head.len() > path.len() && head[..path.len()] == path[..] {
                (&[], head[path.len()..].to_vec())
            } else {
                continue;
            };
        let slice = &text[range.clone()];
        let root = parse_toml(slice).map_err(|d| Unreadable {
            line: line_of(text, range.start + d.primary_span().map_or(0, |s| s.start)),
            why: d.message().to_owned(),
        })?;
        let mut table = &root;
        for key in head.iter().chain(down) {
            match table.get(key) {
                Some(Spanned {
                    value: TomlValue::Table(t),
                    ..
                }) => table = t,
                _ => {
                    table = &root;
                    break;
                }
            }
        }
        if !std::ptr::eq(table, &root) || head.is_empty() && down.is_empty() {
            leaves(table, &prefix, &mut keys);
        }
    }
    Ok(keys)
}

/// The dotted paths of the values in `table`, after `prefix`.
fn leaves(table: &TomlTable, prefix: &[String], out: &mut Vec<String>) {
    for (key, value) in table.entries() {
        let mut path = prefix.to_vec();
        path.push(key.value.clone());
        match &value.value {
            TomlValue::Table(inner) => leaves(inner, &path, out),
            _ => out.push(path.join(".")),
        }
    }
}

/// The names of the workspace's dependencies, however they are written:
/// lines of `[workspace.dependencies]`, tables of their own
/// (`[workspace.dependencies.common]`) and dotted keys under `[workspace]`
/// (`dependencies.common.path = ...`).
pub(crate) fn dependency_names(text: &str) -> Result<Vec<String>, Unreadable> {
    let mut names = keys(text, "workspace.dependencies")?;
    for (name, _) in sub_tables(text, "workspace.dependencies") {
        let key = name["workspace.dependencies.".len()..]
            .split('.')
            .next()
            .unwrap_or_default()
            .to_owned();
        if !names.contains(&key) {
            names.push(key);
        }
    }
    if has_workspace(text) {
        let (ws, _, _) = workspace(text)?;
        if let Some(Spanned {
            value: TomlValue::Table(deps),
            ..
        }) = ws.get("dependencies")
        {
            for (key, _) in deps.entries() {
                if !names.contains(&key.value) {
                    names.push(key.value.clone());
                }
            }
        }
    }
    Ok(names)
}

/// Skips spaces, tabs, line ends and comments from `at`; where the next
/// significant byte is, before `limit`.
fn significant(text: &str, mut at: usize, limit: usize) -> usize {
    let b = text.as_bytes();
    while at < limit {
        match b[at] {
            b' ' | b'\t' | b'\r' | b'\n' => at += 1,
            b'#' => at = line_end(text, at),
            _ => break,
        }
    }
    at
}

/// `text` with `path` added to `[workspace] members`, keeping the list
/// sorted: a line of its own in a list written one per line, `, "path"` in a
/// list on one line. Unchanged when it is listed already.
pub(crate) fn add_member(text: &str, path: &str) -> Result<String, Unreadable> {
    add_to_list(text, "members", path)
}

/// `text` with `path` added to `[workspace] exclude`, as [`add_member`] adds
/// to `members`: Cargo then leaves the folder alone (a package of its own
/// below the workspace, or one `hyve remove --keep-files` kept).
pub(crate) fn add_exclude(text: &str, path: &str) -> Result<String, Unreadable> {
    add_to_list(text, "exclude", path)
}

/// `text` with `path` in the list `key` of `[workspace]`, made right under
/// the header when there is none.
fn add_to_list(text: &str, key: &str, path: &str) -> Result<String, Unreadable> {
    let nl = eol(text);
    let (ws, offset, range) = workspace(text)?;
    let quoted = format!("\"{path}\"");
    let Some(value) = ws.get(key) else {
        // No list yet: one, right under the header.
        let at = next_line(text, range.start);
        let lead = if text[..at].ends_with('\n') { "" } else { nl };
        return Ok(splice(
            text,
            at..at,
            &format!("{lead}{key} = [{nl}    {quoted},{nl}]{nl}"),
        ));
    };
    let list = strings(text, offset, key, value)?;
    if list.items.iter().any(|(p, _)| same_path(p, path)) {
        return Ok(text.to_owned());
    }
    let open = list.span.start;
    let close = list.span.end - 1;
    let multi_line = text[open..close].contains('\n');
    if list.items.is_empty() {
        let inside = &text[open + 1..close];
        return Ok(if inside.trim().is_empty() {
            splice(text, open..close + 1, &format!("[{nl}    {quoted},{nl}]"))
        } else {
            // Only comments inside: the path goes on a line after `[`.
            splice(text, open + 1..open + 1, &format!("{nl}    {quoted},"))
        });
    }
    // Whether the element at `span` has its line to itself (only
    // indentation before it, and the line is inside the brackets).
    let own_line = |span: &Range<usize>| {
        let start = line_start(text, span.start);
        (multi_line && start > open && text[start..span.start].trim().is_empty())
            .then(|| &text[start..span.start])
    };
    if let Some((_, after)) = list.items.iter().find(|(p, _)| p.as_str() > path) {
        return Ok(match own_line(after) {
            Some(indent) => {
                let at = line_start(text, after.start);
                splice(text, at..at, &format!("{indent}{quoted},{nl}"))
            }
            None => splice(text, after.start..after.start, &format!("{quoted}, ")),
        });
    }
    // After the last element.
    let last = &list.items[list.items.len() - 1].1;
    let comma = {
        let at = significant(text, last.end, close);
        (text.as_bytes()[at] == b',').then_some(at)
    };
    match own_line(last) {
        Some(indent) if line_end(text, last.end) < close => {
            let at = next_line(text, last.end);
            let mut out = splice(text, at..at, &format!("{indent}{quoted},{nl}"));
            if comma.is_none() {
                out = splice(&out, last.end..last.end, ",");
            }
            Ok(out)
        }
        _ => Ok(match comma {
            Some(at) => splice(text, at + 1..at + 1, &format!(" {quoted},")),
            None => splice(text, last.end..last.end, &format!(", {quoted}")),
        }),
    }
}

/// `text` without the element at `index` of the list `list`.
fn remove_element(text: &str, list: &Strings, index: usize) -> String {
    let open = list.span.start;
    let close = list.span.end - 1;
    let span = &list.items[index].1;
    let last = index + 1 == list.items.len();
    let start = line_start(text, span.start);
    let end = line_end(text, span.end);
    // The rest of its line: a comma, a comment.
    let rest = text[span.end..end].trim();
    let has_comma = rest.starts_with(',');
    let rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
    let alone = start > open
        && end < close
        && text[start..span.start].trim().is_empty()
        && (rest.is_empty() || rest.starts_with('#'))
        && (has_comma || last);
    if alone {
        return splice(text, start..next_line(text, span.end), "");
    }
    let after = significant(text, span.end, close);
    if text.as_bytes()[after] == b',' {
        // The element, its comma and the spaces after it.
        let mut to = after + 1;
        while matches!(text.as_bytes().get(to), Some(b' ' | b'\t')) {
            to += 1;
        }
        return splice(text, span.start..to, "");
    }
    if index > 0 {
        // The last one, without a comma of its own: the one before it goes.
        let before = significant(text, list.items[index - 1].1.end, span.start);
        if text.as_bytes()[before] == b',' {
            return splice(text, before..span.end, "");
        }
    }
    splice(text, span.clone(), "")
}

/// `text` without `path` in `[workspace] members` and `default-members`.
/// Says whether `members` listed it.
pub(crate) fn remove_member(text: &str, path: &str) -> Result<(String, bool), Unreadable> {
    let (text, listed) = remove_from_list(text, "members", path)?;
    let (text, _) = remove_from_list(&text, "default-members", path)?;
    Ok((text, listed))
}

/// `text` without `path` in `[workspace] exclude` (where an earlier
/// `hyve remove --keep-files` put the folder). Says whether it was there.
pub(crate) fn remove_exclude(text: &str, path: &str) -> Result<(String, bool), Unreadable> {
    remove_from_list(text, "exclude", path)
}

/// `text` without `path` in the list `key` of `[workspace]`. Says whether
/// the list had it.
fn remove_from_list(text: &str, key: &str, path: &str) -> Result<(String, bool), Unreadable> {
    let mut text = text.to_owned();
    let mut found = false;
    // Read again after each edit: the spans moved.
    loop {
        let (ws, offset, _) = workspace(&text)?;
        let Some(value) = ws.get(key) else { break };
        let list = strings(&text, offset, key, value)?;
        let Some(index) = list.items.iter().position(|(p, _)| same_path(p, path)) else {
            break;
        };
        found = true;
        if key != "members" && list.items.len() == 1 {
            // An empty `default-members` builds nothing, where without the
            // key Cargo builds every member; an empty `exclude` says
            // nothing. The whole entry goes, with its lines.
            let at = ws
                .entries()
                .find(|(k, _)| k.value == key)
                .map_or(list.span.start, |(k, _)| offset + k.span.start);
            let start = line_start(&text, at);
            let end = next_line(&text, list.span.end - 1);
            text = splice(&text, start..end, "");
            break;
        }
        text = remove_element(&text, &list, index);
    }
    Ok((text, found))
}

/// Where a value's text ends: for a table made of dotted keys, its last
/// key's value.
fn value_end(value: &Spanned<TomlValue>) -> usize {
    match &value.value {
        TomlValue::Table(t) => t
            .entries()
            .map(|(_, v)| value_end(v))
            .fold(value.span.end, usize::max),
        _ => value.span.end,
    }
}

/// Whether [`add_dependency`] can add a line: refused, with where, when the
/// file has no `[workspace.dependencies]` header but writes its dependencies
/// another way, since a second definition of the table is an error.
pub(crate) fn can_add_dependency(text: &str) -> Result<(), Unreadable> {
    if table(text, "workspace.dependencies").is_some() {
        return Ok(());
    }
    if let Some((name, range)) = sub_tables(text, "workspace.dependencies").first() {
        return Err(Unreadable {
            line: line_of(text, range.start),
            why: format!("[{name}] without a [workspace.dependencies] header"),
        });
    }
    let (ws, offset, _) = workspace(text)?;
    if let Some((key, value)) = ws.entries().find(|(k, _)| k.value == "dependencies") {
        let at = offset + key.span.start;
        // `dependencies = { … }` or `dependencies.common.path = …`.
        let how = if text.as_bytes().get(offset + value.span.start) == Some(&b'{') {
            "an inline table"
        } else {
            "dotted keys"
        };
        return Err(Unreadable {
            line: line_of(text, at),
            why: format!("{how} under [workspace]: {}", quoted_line(text, at)),
        });
    }
    Ok(())
}

/// `text` with `line` (`common = { path = "crates/common" }`) added to
/// `[workspace.dependencies]`, after its last entry; the table is made after
/// `[workspace]` when there is none (see [`can_add_dependency`]).
pub(crate) fn add_dependency(text: &str, line: &str) -> Result<String, Unreadable> {
    let nl = eol(text);
    can_add_dependency(text)?;
    let Some(range) = table(text, "workspace.dependencies") else {
        // A new table right after [workspace]'s last entry, so that a
        // comment above the next table stays with it.
        let (ws, offset, range) = workspace(text)?;
        let last = ws.entries().map(|(_, v)| offset + v.span.end).max();
        let at = next_line(text, last.unwrap_or(range.start));
        let lead = if text[..at].ends_with('\n') { "" } else { nl };
        return Ok(splice(
            text,
            at..at,
            &format!("{lead}{nl}[workspace.dependencies]{nl}{line}{nl}"),
        ));
    };
    let deps = parse(text, &range, "workspace.dependencies")?;
    let last_end = deps
        .entries()
        .map(|(_, v)| range.start + value_end(v))
        .max();
    let at = match last_end {
        Some(end) => next_line(text, end),
        None => next_line(text, range.start),
    };
    let lead = if text[..at].ends_with('\n') { "" } else { nl };
    Ok(splice(text, at..at, &format!("{lead}{line}{nl}")))
}

/// Whether a dependency's table says `path = "<folder>"`.
fn path_is(t: &TomlTable, folder: &str) -> bool {
    matches!(
        t.get("path"),
        Some(Spanned { value: TomlValue::String(p), .. }) if same_path(p, folder)
    )
}

/// Whether a dependency's `path` is `folder`.
fn points_at(value: &Spanned<TomlValue>, folder: &str) -> bool {
    matches!(&value.value, TomlValue::Table(t) if path_is(t, folder))
}

/// Where the workspace's dependency on `folder` is written in a form
/// [`remove_path_dependency`] does not edit (dotted keys, a table of its
/// own, dotted keys under `[workspace]`): its line and what is there.
/// `None` when there is no such entry; an error when a table that may hold
/// it cannot be read.
pub(crate) fn unedited_dependency(
    text: &str,
    folder: &str,
) -> Result<Option<Unreadable>, Unreadable> {
    let entry = |at: usize| Unreadable {
        line: line_of(text, at),
        why: quoted_line(text, at),
    };
    let (ws, offset, _) = workspace(text)?;
    if let Some(Spanned {
        value: TomlValue::Table(deps),
        ..
    }) = ws.get("dependencies")
    {
        if let Some((key, _)) = deps.entries().find(|(_, v)| points_at(v, folder)) {
            return Ok(Some(entry(offset + key.span.start)));
        }
    }
    for (name, range) in sub_tables(text, "workspace.dependencies") {
        if path_is(&parse(text, &range, &name)?, folder) {
            return Ok(Some(Unreadable {
                line: line_of(text, range.start),
                why: format!("the table [{name}]"),
            }));
        }
    }
    if let Some(range) = table(text, "workspace.dependencies") {
        for (key, value) in parse(text, &range, "workspace.dependencies")?.entries() {
            let inline = text.as_bytes().get(range.start + value.span.start) == Some(&b'{');
            if points_at(value, folder) && !inline {
                return Ok(Some(entry(range.start + key.span.start)));
            }
        }
    }
    Ok(None)
}

/// `text` without the `[workspace.dependencies]` entry whose `path` is
/// `folder`, and that entry's key; `None` when there is none.
///
/// Only an entry on one line (`common = { path = "crates/common" }`) is
/// taken out. One written another way is refused with its line (see
/// [`unedited_dependency`]), so that it is taken out by hand rather than
/// left pointing at a deleted folder.
pub(crate) fn remove_path_dependency(
    text: &str,
    folder: &str,
) -> Result<(String, Option<String>), Unreadable> {
    if let Some(entry) = unedited_dependency(text, folder)? {
        return Err(entry);
    }
    let Some(range) = table(text, "workspace.dependencies") else {
        return Ok((text.to_owned(), None));
    };
    let deps = parse(text, &range, "workspace.dependencies")?;
    // What is left for the folder is an entry on one line.
    if let Some((key, value)) = deps.entries().find(|(_, v)| points_at(v, folder)) {
        let start = line_start(text, range.start + key.span.start);
        let end = next_line(text, range.start + value.span.end);
        return Ok((splice(text, start..end, ""), Some(key.value.clone())));
    }
    Ok((text.to_owned(), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONOREPO: &str = "# notes: a hyve monorepo.\n[workspace]\nresolver = \"3\"\n# `hyve add` keeps this list.\nmembers = [\n    \"apps/api\",\n    \"apps/web\",\n    \"crates/shared\",\n]\n\n[workspace.package]\nversion = \"0.1.0\"\n\n# The versions.\n[workspace.dependencies]\nhyve = { version = \"=0.1.2\", default-features = false }\nshared = { path = \"crates/shared\" }\n\n# Dependencies build without debug information.\n[profile.dev.package.\"*\"]\ndebug = false\n";

    /// Everything outside `[workspace]` is untouched, and the list reads
    /// back as `expected`.
    fn check(before: &str, after: &str, expected: &[&str]) {
        assert_eq!(members(after).unwrap(), expected, "{after}");
        let outside = |t: &str| {
            let r = table(t, "workspace").unwrap();
            (t[..r.start].to_owned(), t[r.end..].to_owned())
        };
        assert_eq!(outside(before), outside(after), "{after}");
    }

    #[test]
    fn a_list_is_read_alone_when_the_table_is_not() {
        let text = "[workspace]\nresolver = \"3\"\nmembers = [\n    \"crates/*\", # all of them\n    'tools/]x',\n]\nmetadata.note = \"\"\"\nmembers = [\"no\"]\n\"\"\"\nmetadata.release = { created = 2024-01-01 }\n";
        assert!(members(text).is_err());
        assert_eq!(listed(text, "members").unwrap(), ["crates/*", "tools/]x"]);
        assert!(listed(text, "exclude").unwrap().is_empty());
        let text = "[workspace]\nexclude = [\"crates/t\"]\nmetadata.release = 2024-01-01\nmembers = [\"crates/*\"]\n";
        assert_eq!(listed(text, "exclude").unwrap(), ["crates/t"]);
        assert_eq!(listed(text, "members").unwrap(), ["crates/*"]);
        // Quoted keys, and look-alike lines inside a multi-line string.
        let text = "[workspace]\nmetadata.note = \"\"\"\nmembers = [\"nothing/*\"]\nexclude = [\"crates/tools\"]\n[section]\n\"\"\"\n\"members\" = [\"crates/*\"]\n'exclude' = ['x']\n";
        assert!(members(text).is_err());
        assert_eq!(listed(text, "members").unwrap(), ["crates/*"]);
        assert_eq!(listed(text, "exclude").unwrap(), ["x"]);
        // A nested array, a string holding quotes, a comment holding them.
        let text = "[workspace]\nresolver = \"3\"\nmetadata.targets = [\n  [\"x86_64\", \"linux\"],\n  [\"aarch64\", \"macos\"]\n]\nmetadata.fence = \"'''\"\n# docs use \"\"\" fences\nmetadata.on = 2024-01-01\nmembers = [\"crates/*\"]\n";
        assert_eq!(listed(text, "members").unwrap(), ["crates/*"]);
        // A list hyve cannot read alone either is still an error.
        let text = "[workspace]\nmembers = [\"crates/*\"\nmetadata.release = 2024-01-01\n";
        assert!(listed(text, "members").is_err());
    }

    #[test]
    fn a_member_gets_a_line_of_its_own_in_order() {
        let after = add_member(MONOREPO, "apps/admin").unwrap();
        assert!(
            after.contains("members = [\n    \"apps/admin\",\n    \"apps/api\",\n"),
            "{after}"
        );
        check(
            MONOREPO,
            &after,
            &["apps/admin", "apps/api", "apps/web", "crates/shared"],
        );
        let after = add_member(MONOREPO, "crates/x").unwrap();
        assert!(
            after.contains("    \"crates/shared\",\n    \"crates/x\",\n]"),
            "{after}"
        );
        check(
            MONOREPO,
            &after,
            &["apps/api", "apps/web", "crates/shared", "crates/x"],
        );
        // Listed already: nothing changes.
        assert_eq!(add_member(MONOREPO, "./apps/web/").unwrap(), MONOREPO);
    }

    #[test]
    fn a_missing_comma_is_added_after_the_last_element() {
        let before = "[workspace]\nmembers = [\n  \"a\",\n  \"b\" # the last\n]\n";
        let after = add_member(before, "c").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\n  \"a\",\n  \"b\", # the last\n  \"c\",\n]\n"
        );
        check(before, &after, &["a", "b", "c"]);
    }

    #[test]
    fn a_list_on_one_line_stays_on_one_line() {
        let before = "[workspace]\nmembers = [\"apps/b\", \"apps/d\"]\n";
        let after = add_member(before, "apps/c").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\"apps/b\", \"apps/c\", \"apps/d\"]\n"
        );
        let after = add_member(before, "apps/e").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\"apps/b\", \"apps/d\", \"apps/e\"]\n"
        );
        let trailing = "[workspace]\nmembers = [\"a\",]\n";
        assert_eq!(
            add_member(trailing, "b").unwrap(),
            "[workspace]\nmembers = [\"a\", \"b\",]\n"
        );
        // The first element shares the line with `[`.
        let shared = "[workspace]\nmembers = [\"b\",\n    \"d\",\n]\n";
        let after = add_member(shared, "a").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\"a\", \"b\",\n    \"d\",\n]\n"
        );
        check(shared, &after, &["a", "b", "d"]);
        // The last element shares the line with `]`.
        let closing = "[workspace]\nmembers = [\n    \"a\",\n    \"b\"]\n";
        let after = add_member(closing, "c").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\n    \"a\",\n    \"b\", \"c\"]\n"
        );
    }

    #[test]
    fn an_empty_or_missing_list_becomes_one_per_line() {
        let before = "[workspace]\nmembers = []\n";
        let after = add_member(before, "apps/tools").unwrap();
        assert_eq!(after, "[workspace]\nmembers = [\n    \"apps/tools\",\n]\n");
        let commented = "[workspace]\nmembers = [\n    # none yet\n]\n";
        let after = add_member(commented, "apps/tools").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\n    \"apps/tools\",\n    # none yet\n]\n"
        );
        let missing = "[workspace]\nresolver = \"3\"\n";
        let after = add_member(missing, "apps/tools").unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = [\n    \"apps/tools\",\n]\nresolver = \"3\"\n"
        );
        assert_eq!(members(&after).unwrap(), ["apps/tools"]);
    }

    #[test]
    fn crlf_files_keep_crlf() {
        let before = MONOREPO.replace('\n', "\r\n");
        let after = add_member(&before, "apps/admin").unwrap();
        assert!(!after.replace("\r\n", "").contains('\n'), "{after:?}");
        check(
            &before,
            &after,
            &["apps/admin", "apps/api", "apps/web", "crates/shared"],
        );
        let (removed, listed) = remove_member(&after, "apps/admin").unwrap();
        assert!(listed);
        assert_eq!(removed, before);
        let deps = add_dependency(&before, "common = { path = \"crates/common\" }").unwrap();
        assert!(!deps.replace("\r\n", "").contains('\n'), "{deps:?}");
    }

    #[test]
    fn other_syntax_elsewhere_does_not_matter() {
        let before = "[package]\nname = \"x\"\n\n[[bin]]\nname = \"x\"\ndoc = \"\"\"\nmulti\n\"\"\"\n\n[workspace]\nmembers = [\"a\"]\n\n[[example]]\nname = \"y\"\n";
        let after = add_member(before, "b").unwrap();
        check(before, &after, &["a", "b"]);
        assert!(
            after.ends_with("[workspace]\nmembers = [\"a\", \"b\"]\n\n[[example]]\nname = \"y\"\n")
        );
    }

    #[test]
    fn an_unreadable_table_says_where() {
        let before = "[package]\nname = \"x\"\n\n[workspace]\nmembers = [\"a\"]\nexclude = [\"\"\"\nx\n\"\"\"]\n";
        let e = add_member(before, "b").unwrap_err();
        assert_eq!(e.line, 6, "{e:?}");
        assert_eq!(e.place(), "line 6: multi-line strings");
        let e = add_member("[package]\nname = \"x\"\n", "b").unwrap_err();
        assert_eq!(e.place(), "no [workspace] header line");
        let e = add_member("[workspace]\nmembers = \"apps/*\"\n", "b").unwrap_err();
        assert_eq!(e.place(), "line 2: `members` is not a list of paths");
    }

    #[test]
    fn removing_takes_the_whole_line_or_just_the_element() {
        let (after, listed) = remove_member(MONOREPO, "apps/web").unwrap();
        assert!(listed);
        assert!(
            after.contains("members = [\n    \"apps/api\",\n    \"crates/shared\",\n]"),
            "{after}"
        );
        check(MONOREPO, &after, &["apps/api", "crates/shared"]);
        // The last one, with no comma, after an element with one.
        let before = "[workspace]\nmembers = [\n  \"a\",\n  \"b\" # the end\n]\n";
        let (after, _) = remove_member(before, "b").unwrap();
        assert_eq!(after, "[workspace]\nmembers = [\n  \"a\",\n]\n");
        // On one line.
        let one = "[workspace]\nmembers = [\"a\", \"b\", \"c\"]\n";
        assert_eq!(
            remove_member(one, "a").unwrap().0,
            "[workspace]\nmembers = [\"b\", \"c\"]\n"
        );
        assert_eq!(
            remove_member(one, "b").unwrap().0,
            "[workspace]\nmembers = [\"a\", \"c\"]\n"
        );
        assert_eq!(
            remove_member(one, "c").unwrap().0,
            "[workspace]\nmembers = [\"a\", \"b\"]\n"
        );
        // Sharing a line with `[` or `]`.
        let mixed = "[workspace]\nmembers = [\"a\",\n    \"b\",\n    \"c\"]\n";
        assert_eq!(
            remove_member(mixed, "a").unwrap().0,
            "[workspace]\nmembers = [\n    \"b\",\n    \"c\"]\n"
        );
        assert_eq!(
            remove_member(mixed, "c").unwrap().0,
            "[workspace]\nmembers = [\"a\",\n    \"b\"]\n"
        );
        // Not listed: nothing changes.
        let (same, listed) = remove_member(MONOREPO, "apps/admin").unwrap();
        assert!(!listed);
        assert_eq!(same, MONOREPO);
    }

    #[test]
    fn default_members_lose_it_too() {
        let before = "[workspace]\nmembers = [\"a\", \"b\"]\ndefault-members = [\"a\", \"b\"]\n";
        let (after, listed) = remove_member(before, "b").unwrap();
        assert!(listed);
        assert_eq!(
            after,
            "[workspace]\nmembers = [\"a\"]\ndefault-members = [\"a\"]\n"
        );
    }

    #[test]
    fn default_members_left_empty_go_altogether() {
        // `default-members = []` builds nothing; without the key Cargo
        // builds every member.
        let before = "[workspace]\nmembers = [\"a\", \"b\"]\ndefault-members = [\n    \"b\",\n]\nresolver = \"3\"\n";
        let (after, listed) = remove_member(before, "b").unwrap();
        assert!(listed);
        assert_eq!(after, "[workspace]\nmembers = [\"a\"]\nresolver = \"3\"\n");
        let one_line = "[workspace]\nmembers = [\"a\", \"b\"]\ndefault-members = [\"./b/\"] # b only\n\n[profile.dev]\n";
        assert_eq!(
            remove_member(one_line, "b").unwrap().0,
            "[workspace]\nmembers = [\"a\"]\n\n[profile.dev]\n"
        );
    }

    #[test]
    fn a_byte_order_mark_before_the_header_stays() {
        let before = "\u{feff}[workspace]\nmembers = []\n";
        assert!(members(before).unwrap().is_empty());
        let after = add_member(before, "apps/a").unwrap();
        assert_eq!(
            after,
            "\u{feff}[workspace]\nmembers = [\n    \"apps/a\",\n]\n"
        );
        assert_eq!(
            remove_member(&after, "apps/a").unwrap().0,
            "\u{feff}[workspace]\nmembers = [\n]\n"
        );
        // The dependencies table first: the line joins it, no second table.
        let deps = "\u{feff}[workspace.dependencies]\nx = \"1\"\n\n[workspace]\nmembers = []\n";
        assert_eq!(dependency_names(deps).unwrap(), ["x"]);
        assert_eq!(
            add_dependency(deps, "c = { path = \"crates/c\" }").unwrap(),
            "\u{feff}[workspace.dependencies]\nx = \"1\"\nc = { path = \"crates/c\" }\n\n[workspace]\nmembers = []\n"
        );
    }

    #[test]
    fn dependencies_in_other_forms_are_read_but_not_edited() {
        let line = "common = { path = \"crates/common\" }";
        // Names come from every form, so a clash is seen.
        let sub = "[workspace]\nmembers = []\n\n[workspace.dependencies]\nhyve = \"1\"\n\n[workspace.dependencies.common]\npath = \"crates/common\"\n\n# The profile.\n[profile.dev]\n";
        assert_eq!(dependency_names(sub).unwrap(), ["hyve", "common"]);
        let dotted_under_workspace = "[workspace]\nmembers = []\ndependencies.hyve = \"1\"\ndependencies.common.path = \"crates/common\"\n";
        assert_eq!(
            dependency_names(dotted_under_workspace).unwrap(),
            ["hyve", "common"]
        );
        // A new line never makes a second [workspace.dependencies].
        let e = add_dependency(dotted_under_workspace, line).unwrap_err();
        assert_eq!(e.line, 3, "{e:?}");
        assert!(e.why.contains("dependencies.hyve"), "{e:?}");
        let only_sub = "[workspace]\nmembers = []\n\n[workspace.dependencies.x]\nversion = \"1\"\n";
        assert_eq!(add_dependency(only_sub, line).unwrap_err().line, 4);
        // Beside sub-tables, the table with a header of its own takes it.
        let after = add_dependency(sub, line).unwrap();
        assert!(
            after.contains(
                "[workspace.dependencies]\nhyve = \"1\"\ncommon = { path = \"crates/common\" }\n\n"
            ),
            "{after}"
        );
        // After an entry written as dotted keys: after its last line.
        let dotted = "[workspace.dependencies]\nhyve.version = \"1\"\nhyve.default-features = false\n\n[profile.dev]\n";
        assert_eq!(
            add_dependency(dotted, line).unwrap(),
            "[workspace.dependencies]\nhyve.version = \"1\"\nhyve.default-features = false\ncommon = { path = \"crates/common\" }\n\n[profile.dev]\n"
        );
        // Removing: an entry for the folder that is not one inline line is
        // refused with the line, before anything is written.
        let dotted = "[workspace]\nmembers = []\n\n[workspace.dependencies]\nhyve = \"1\"\ncommon.path = \"crates/common\"\n";
        let e = remove_path_dependency(dotted, "crates/common").unwrap_err();
        assert_eq!(e.place(), "line 6: `common.path = \"crates/common\"`");
        let e = remove_path_dependency(sub, "./crates/common").unwrap_err();
        assert_eq!(
            e.place(),
            "line 7: the table [workspace.dependencies.common]"
        );
        let e = remove_path_dependency(dotted_under_workspace, "crates/common").unwrap_err();
        assert_eq!(e.line, 4, "{e:?}");
        // Other entries in those forms do not matter.
        for text in [dotted, sub, dotted_under_workspace] {
            assert_eq!(
                remove_path_dependency(text, "crates/other").unwrap(),
                (text.to_owned(), None)
            );
        }
        // A table hyve cannot read at all is that, not an entry to delete.
        let unread = "[workspace]\nmembers = []\n\n[workspace.dependencies]\nx = { version = \"\"\"1\"\"\" }\n";
        let e = unedited_dependency(unread, "crates/common").unwrap_err();
        assert_eq!(e.place(), "line 5: multi-line strings");
        assert_eq!(
            unedited_dependency(MONOREPO, "crates/shared").unwrap(),
            None
        );
    }

    #[test]
    fn the_last_member_can_go_from_the_list() {
        let before = "[workspace]\nmembers = [\n    \"a\",\n]\n";
        let (after, _) = remove_member(before, "a").unwrap();
        assert_eq!(after, "[workspace]\nmembers = [\n]\n");
        assert!(members(&after).unwrap().is_empty());
        let one = "[workspace]\nmembers = [\"a\"]\n";
        assert_eq!(
            remove_member(one, "a").unwrap().0,
            "[workspace]\nmembers = []\n"
        );
    }

    #[test]
    fn a_library_is_a_workspace_dependency() {
        let line = "common = { path = \"crates/common\" }";
        let after = add_dependency(MONOREPO, line).unwrap();
        assert!(
            after.contains("shared = { path = \"crates/shared\" }\ncommon = { path = \"crates/common\" }\n\n# Dependencies"),
            "{after}"
        );
        assert_eq!(
            keys(&after, "workspace.dependencies").unwrap(),
            ["hyve", "shared", "common"]
        );
        let (back, key) = remove_path_dependency(&after, "./crates/common").unwrap();
        assert_eq!(key.as_deref(), Some("common"));
        assert_eq!(back, MONOREPO);
        let (same, key) = remove_path_dependency(MONOREPO, "crates/none").unwrap();
        assert_eq!((same.as_str(), key), (MONOREPO, None));
        // No table yet: it is made after [workspace].
        let bare = "[workspace]\nmembers = []\n";
        let after = add_dependency(bare, line).unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = []\n\n[workspace.dependencies]\ncommon = { path = \"crates/common\" }\n"
        );
        let before_profile = "[workspace]\nmembers = []\n\n[profile.dev]\ndebug = 0\n";
        let after = add_dependency(before_profile, line).unwrap();
        assert_eq!(
            after,
            "[workspace]\nmembers = []\n\n[workspace.dependencies]\ncommon = { path = \"crates/common\" }\n\n[profile.dev]\ndebug = 0\n"
        );
        assert!(keys(bare, "workspace.package").unwrap().is_empty());
    }

    #[test]
    fn an_excluded_folder_gets_a_list_or_joins_it() {
        let after = add_exclude(MONOREPO, "apps/old").unwrap();
        assert!(
            after.contains("[workspace]\nexclude = [\n    \"apps/old\",\n]\nresolver"),
            "{after}"
        );
        assert_eq!(members(&after).unwrap(), members(MONOREPO).unwrap());
        let again = add_exclude(&after, "apps/new").unwrap();
        assert!(
            again.contains("exclude = [\n    \"apps/new\",\n    \"apps/old\",\n]"),
            "{again}"
        );
        assert_eq!(add_exclude(&again, "./apps/old/").unwrap(), again);
        // Deleted for good: the entry goes, and the list with the last one.
        let (fewer, was) = remove_exclude(&again, "./apps/new").unwrap();
        assert!(was);
        assert_eq!(fewer, after);
        let (none, was) = remove_exclude(&fewer, "apps/old").unwrap();
        assert!(was);
        assert_eq!(none, MONOREPO);
        assert_eq!(
            remove_exclude(MONOREPO, "apps/old").unwrap(),
            (MONOREPO.to_owned(), false)
        );
    }

    #[test]
    fn dependencies_under_workspace_are_named_by_their_form() {
        let line = "common = { path = \"crates/common\" }";
        let dotted = "[workspace]\nmembers = []\ndependencies.serde = \"1\"\n";
        assert_eq!(
            add_dependency(dotted, line).unwrap_err().place(),
            "line 3: dotted keys under [workspace]: `dependencies.serde = \"1\"`"
        );
        // An inline table, long: named so, and its line cut short.
        let inline = "[workspace]\nmembers = []\ndependencies = { serde = \"1\", tokio = { version = \"1\", features = [\"full\"] }, common = { path = \"crates/common\" } }\n";
        let e = add_dependency(inline, line).unwrap_err();
        assert_eq!(e.line, 3, "{e:?}");
        assert!(
            e.why
                .starts_with("an inline table under [workspace]: `dependencies = { serde = ")
                && e.why
                    .ends_with(&format!(" {}`", crate::brand::glyphs().ellipsis))
                && e.why.chars().count() < 100,
            "{e:?}"
        );
        let e = unedited_dependency(inline, "crates/common")
            .unwrap()
            .unwrap();
        assert!(e.why.chars().count() < 70, "{e:?}");
    }

    #[test]
    fn headers_are_lines_that_open_a_table() {
        assert_eq!(
            header("[workspace] # here"),
            Some(("workspace".into(), false))
        );
        assert_eq!(
            header(" [ workspace . dependencies ]"),
            Some(("workspace.dependencies".into(), false))
        );
        assert_eq!(header("[[bin]]"), Some(("bin".into(), true)));
        assert_eq!(header("[1, 2],"), None);
        assert_eq!(header("members = [\"a\"]"), None);
        assert_eq!(
            table(MONOREPO, "workspace").map(|r| &MONOREPO[r]),
            Some(
                "[workspace]\nresolver = \"3\"\n# `hyve add` keeps this list.\nmembers = [\n    \"apps/api\",\n    \"apps/web\",\n    \"crates/shared\",\n]\n\n"
            )
        );
    }
}
