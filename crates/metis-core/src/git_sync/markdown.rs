//! Zero-dependency, span-preserving Markdown task-list parser and surgical
//! line patcher (`doc/GIT-SYNC.md` §5).
//!
//! Why span-preserving?
//! Regenerating `TODO.md` from SQLite would wipe introductory prose, tables,
//! links, comments, and blank lines on every push. Instead we record exact
//! line/byte spans when parsing, and on push we patch only the changed
//! checkbox/title/lines—producing clean 1-line Git diffs.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Open,
    Done,
    InProgress,
}

impl TaskState {
    pub fn marker(self) -> &'static str {
        match self {
            Self::Open => "[ ]",
            Self::Done => "[x]",
            Self::InProgress => "[~]",
        }
    }

    pub fn is_checked(self) -> bool {
        matches!(self, Self::Done)
    }

    pub fn is_in_progress(self) -> bool {
        matches!(self, Self::InProgress)
    }

    pub fn from_flags(checked: bool, in_progress: bool) -> Self {
        if checked {
            Self::Done
        } else if in_progress {
            Self::InProgress
        } else {
            Self::Open
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSection {
    pub name: String,
    pub level: u8,
    /// 0-based line index of the heading line.
    pub header_line: usize,
    /// 0-based exclusive end line of this section (start of next heading or EOF).
    pub end_line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTask {
    /// 0-based line index in the source file.
    pub line_idx: usize,
    /// Leading indentation width (spaces; tabs count as 2).
    pub indent: usize,
    /// Bullet character (`'-'` or `'*'`).
    pub bullet: char,
    pub state: TaskState,
    /// Clean title (with any trailing `<!-- metis:... -->` anchor stripped).
    pub title: String,
    /// Explicit anchor id if present in `<!-- metis:<id> -->`.
    pub explicit_anchor: Option<String>,
    /// Stable task identity key (`explicit_anchor` or hash of section + normalized title).
    pub task_key: String,
    /// Enclosing `##` / `###` section name, if any.
    pub section: Option<String>,
    /// Index into `ParsedDoc::tasks` for the parent task if indented.
    pub parent_idx: Option<usize>,
    /// Indented non-task continuation lines directly beneath this task.
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct ParsedDoc {
    pub h1_title: Option<String>,
    pub sections: Vec<ParsedSection>,
    pub tasks: Vec<ParsedTask>,
    /// Detected dominant bullet character (`'-'` by default).
    pub default_bullet: char,
    /// Whether the file uses CRLF (`\r\n`) line endings.
    pub uses_crlf: bool,
}

/// Compute a stable deterministic key for a task from its section and title.
pub fn compute_task_key(section: Option<&str>, title: &str) -> String {
    let sec = section.map(normalize_key_part).unwrap_or_default();
    let norm = normalize_key_part(title);
    let mut h = Sha256::new();
    h.update(sec.as_bytes());
    h.update(b"\0");
    h.update(norm.as_bytes());
    let digest = h.finalize();
    // 16 hex chars (64 bits) — compact and collision-free within a TODO file.
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn normalize_key_part(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Split lines preserving exact line count without stripping trailing empty lines weirdly.
fn split_lines(content: &str) -> (Vec<String>, bool, bool) {
    let uses_crlf = content.contains("\r\n");
    let trailing_newline = content.ends_with('\n');
    let mut lines: Vec<String> = content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    if trailing_newline && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    (lines, uses_crlf, trailing_newline)
}

fn join_lines(lines: &[String], uses_crlf: bool, trailing_newline: bool) -> String {
    let sep = if uses_crlf { "\r\n" } else { "\n" };
    let mut out = lines.join(sep);
    if trailing_newline && !lines.is_empty() {
        out.push_str(sep);
    }
    out
}

/// Parse a Markdown document into sections and checkbox tasks.
///
/// Ignores fenced code blocks (```` ``` ```` and `~~~`).
pub fn parse(content: &str) -> ParsedDoc {
    let (lines, uses_crlf, _) = split_lines(content);
    let mut h1_title: Option<String> = None;
    let mut sections: Vec<ParsedSection> = Vec::new();
    let mut tasks: Vec<ParsedTask> = Vec::new();
    let mut current_section: Option<String> = None;
    let mut in_fence: Option<char> = None;
    let mut dash_count = 0usize;
    let mut star_count = 0usize;
    // Stack of (indent, task_index) for nesting subtasks.
    let mut indent_stack: Vec<(usize, usize)> = Vec::new();
    // Track duplicate keys inside the same file so two identical lines still get distinct keys.
    let mut seen_keys: BTreeMap<String, usize> = BTreeMap::new();

    for (line_idx, raw_line) in lines.iter().enumerate() {
        let trimmed = raw_line.trim_start();

        // Toggle fenced code blocks.
        if let Some(fence_ch) = in_fence {
            if trimmed.starts_with(&fence_ch.to_string().repeat(3)) {
                in_fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            in_fence = Some('`');
            continue;
        }
        if trimmed.starts_with("~~~") {
            in_fence = Some('~');
            continue;
        }

        // ATX headings (`#`, `##`, `###`).
        if let Some((level, heading)) = parse_heading(trimmed) {
            indent_stack.clear();
            if level == 1 && h1_title.is_none() {
                h1_title = Some(heading.to_string());
            } else if (2..=3).contains(&level) {
                if let Some(prev) = sections.last_mut() {
                    prev.end_line = line_idx;
                }
                sections.push(ParsedSection {
                    name: heading.to_string(),
                    level,
                    header_line: line_idx,
                    end_line: lines.len(),
                });
                current_section = Some(heading.to_string());
            }
            continue;
        }

        // Checkbox task line: `<indent>(-|*) [( |x|X|~)] <title>`.
        if let Some(parsed) = parse_task_line(raw_line) {
            if parsed.bullet == '-' {
                dash_count += 1;
            } else {
                star_count += 1;
            }

            while let Some(&(top_indent, _)) = indent_stack.last() {
                if top_indent >= parsed.indent {
                    indent_stack.pop();
                } else {
                    break;
                }
            }
            let parent_idx = indent_stack.last().map(|&(_, idx)| idx);

            let (clean_title, explicit_anchor) = strip_anchor(&parsed.title);
            let base_key = explicit_anchor
                .clone()
                .unwrap_or_else(|| compute_task_key(current_section.as_deref(), &clean_title));
            let count = seen_keys.entry(base_key.clone()).or_insert(0);
            *count += 1;
            let task_key = if *count == 1 {
                base_key
            } else {
                format!("{base_key}#{}", *count)
            };

            let task_idx = tasks.len();
            tasks.push(ParsedTask {
                line_idx,
                indent: parsed.indent,
                bullet: parsed.bullet,
                state: parsed.state,
                title: clean_title,
                explicit_anchor,
                task_key,
                section: current_section.clone(),
                parent_idx,
                description: String::new(),
            });
            indent_stack.push((parsed.indent, task_idx));
            continue;
        }

        // Indented continuation paragraph directly under a task.
        if !trimmed.is_empty()
            && let Some(&(top_indent, top_idx)) = indent_stack.last()
        {
            let indent = leading_indent(raw_line);
            if indent > top_indent && !trimmed.starts_with("- ") && !trimmed.starts_with("* ") {
                let desc = &mut tasks[top_idx].description;
                if !desc.is_empty() {
                    desc.push('\n');
                }
                desc.push_str(trimmed);
                continue;
            }
        }

        // Non-indented prose resets task nesting stack.
        if !trimmed.is_empty() && leading_indent(raw_line) == 0 {
            indent_stack.clear();
        }
    }

    if let Some(prev) = sections.last_mut() {
        prev.end_line = lines.len();
    }

    let default_bullet = if star_count > dash_count { '*' } else { '-' };
    ParsedDoc {
        h1_title,
        sections,
        tasks,
        default_bullet,
        uses_crlf,
    }
}

fn leading_indent(line: &str) -> usize {
    let mut n = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => n += 1,
            '\t' => n += 2,
            _ => break,
        }
    }
    n
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if !rest.starts_with(' ') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        None
    } else {
        Some((hashes as u8, title))
    }
}

struct TaskLineParts {
    indent: usize,
    bullet: char,
    state: TaskState,
    checkbox_byte_start: usize,
    title_byte_start: usize,
    title: String,
}

fn parse_task_line(line: &str) -> Option<TaskLineParts> {
    let indent = leading_indent(line);
    let prefix_bytes = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &line[prefix_bytes..];
    let bullet = rest.chars().next()?;
    if bullet != '-' && bullet != '*' {
        return None;
    }
    let after_bullet = rest.get(1..)?;
    if !after_bullet.starts_with(' ') {
        return None;
    }
    let after_space = after_bullet.get(1..)?;
    let checkbox_byte_start = prefix_bytes + 2;
    let state = if after_space.starts_with("[ ] ") || after_space == "[ ]" {
        TaskState::Open
    } else if after_space.starts_with("[x] ")
        || after_space.starts_with("[X] ")
        || after_space == "[x]"
        || after_space == "[X]"
    {
        TaskState::Done
    } else if after_space.starts_with("[~] ") || after_space == "[~]" {
        TaskState::InProgress
    } else {
        return None;
    };
    let title_byte_start = (checkbox_byte_start + 4).min(line.len());
    let title = line.get(title_byte_start..).unwrap_or("").trim_end().to_string();
    Some(TaskLineParts {
        indent,
        bullet,
        state,
        checkbox_byte_start,
        title_byte_start,
        title,
    })
}

/// Extract optional trailing `<!-- metis:<id> -->` HTML comment anchor.
pub fn strip_anchor(title: &str) -> (String, Option<String>) {
    let trimmed = title.trim_end();
    if let Some(start) = trimmed.rfind("<!-- metis:")
        && trimmed.ends_with("-->")
    {
        let inner = &trimmed[start + "<!-- metis:".len()..trimmed.len() - 3];
        let id = inner.trim();
        if !id.is_empty() && !id.contains(char::is_whitespace) {
            let clean = trimmed[..start].trim_end().to_string();
            return (clean, Some(id.to_string()));
        }
    }
    (trimmed.to_string(), None)
}

/// Surgical edit operations applied to an existing Markdown file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchOp {
    /// Flip `[ ]` / `[x]` / `[~]` on an existing task line without touching the rest of the line.
    SetState { line_idx: usize, state: TaskState },
    /// Replace only the title span on an existing task line (preserving indent, bullet, checkbox, anchor).
    SetTitle { line_idx: usize, new_title: String },
    /// Remove an existing task line.
    DeleteLine { line_idx: usize },
    /// Insert a new task line into a section (or immediately after `after_line` for a subtask).
    InsertTask {
        section: Option<String>,
        state: TaskState,
        title: String,
        indent: usize,
        after_line: Option<usize>,
        anchor: Option<String>,
    },
}

/// Apply surgical edits to `content`, returning the patched Markdown text.
///
/// Only touched lines change; unrelated prose, headings, tables, comments, and
/// blank lines stay byte-for-byte identical.
pub fn apply_patches(content: &str, ops: &[PatchOp]) -> String {
    if ops.is_empty() {
        return content.to_string();
    }
    let doc = parse(content);
    let (mut lines, uses_crlf, had_trailing_nl) = split_lines(content);
    let trailing_nl = if lines.is_empty() { true } else { had_trailing_nl };

    // 1. In-place line mutations (SetState, SetTitle) while original line indices are still valid.
    for op in ops {
        match op {
            PatchOp::SetState { line_idx, state } => {
                if let Some(line) = lines.get_mut(*line_idx)
                    && let Some(parts) = parse_task_line(line)
                {
                    let start = parts.checkbox_byte_start;
                    if start + 3 <= line.len() {
                        line.replace_range(start..start + 3, state.marker());
                    }
                }
            }
            PatchOp::SetTitle {
                line_idx,
                new_title,
            } => {
                if let Some(line) = lines.get_mut(*line_idx)
                    && let Some(parts) = parse_task_line(line)
                {
                    let (_, anchor) = strip_anchor(&parts.title);
                    let mut replacement = new_title.trim().to_string();
                    if let Some(a) = anchor {
                        replacement.push_str(&format!(" <!-- metis:{a} -->"));
                    }
                    let start = parts.title_byte_start;
                    if start <= line.len() {
                        // Ensure a space after `[x]` if the old title was empty.
                        if start == parts.checkbox_byte_start + 3 {
                            line.push(' ');
                            line.push_str(&replacement);
                        } else {
                            line.replace_range(start.., &replacement);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // 2. Collect deletions (mark lines for removal after insertions or handle via tombstones).
    let mut deleted: Vec<bool> = vec![false; lines.len()];
    for op in ops {
        if let PatchOp::DeleteLine { line_idx } = op
            && *line_idx < deleted.len()
        {
            deleted[*line_idx] = true;
        }
    }

    // 3. Collect insertions keyed by target original line index or section name.
    // We build output line-by-line so multiple insertions never corrupt earlier indices.
    let mut after_line_inserts: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut section_inserts: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();

    for op in ops {
        if let PatchOp::InsertTask {
            section,
            state,
            title,
            indent,
            after_line,
            anchor,
        } = op
        {
            let mut formatted = format!(
                "{}{} {} {}",
                " ".repeat(*indent),
                doc.default_bullet,
                state.marker(),
                title.trim()
            );
            if let Some(a) = anchor {
                formatted.push_str(&format!(" <!-- metis:{a} -->"));
            }
            if let Some(idx) = after_line {
                after_line_inserts.entry(*idx).or_default().push(formatted);
            } else {
                section_inserts
                    .entry(section.clone())
                    .or_default()
                    .push(formatted);
            }
        }
    }

    // Map existing sections to the last non-blank line inside each section so new
    // tasks append cleanly right after the last task in that section.
    let mut section_insert_after: BTreeMap<String, usize> = BTreeMap::new();
    for sec in &doc.sections {
        let mut target = sec.header_line;
        for idx in (sec.header_line..sec.end_line).rev() {
            if !lines[idx].trim().is_empty() && !deleted[idx] {
                target = idx;
                break;
            }
        }
        section_insert_after.insert(sec.name.clone(), target);
    }

    // Attach section inserts for existing sections to `after_line_inserts`.
    let mut new_sections: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for (sec_opt, new_lines) in section_inserts {
        match sec_opt {
            Some(ref sec_name) => {
                if let Some(&target_line) = section_insert_after.get(sec_name) {
                    after_line_inserts
                        .entry(target_line)
                        .or_default()
                        .extend(new_lines);
                } else {
                    new_sections.push((Some(sec_name.clone()), new_lines));
                }
            }
            None => {
                // Append before the first `##` heading if one exists, else EOF.
                if let Some(first_sec) = doc.sections.first() {
                    let mut target = None;
                    for idx in (0..first_sec.header_line).rev() {
                        if !lines[idx].trim().is_empty() && !deleted[idx] {
                            target = Some(idx);
                            break;
                        }
                    }
                    if let Some(t) = target {
                        after_line_inserts.entry(t).or_default().extend(new_lines);
                    } else {
                        new_sections.push((None, new_lines));
                    }
                } else {
                    new_sections.push((None, new_lines));
                }
            }
        }
    }

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 8);
    for (idx, line) in lines.drain(..).enumerate() {
        if !deleted[idx] {
            out.push(line);
        }
        if let Some(extra) = after_line_inserts.remove(&idx) {
            out.extend(extra);
        }
    }

    // Append brand-new sections (or unsectioned EOF tasks).
    for (sec_opt, new_lines) in new_sections {
        if let Some(sec_name) = sec_opt {
            if !out.is_empty() && !out.last().is_some_and(String::is_empty) {
                out.push(String::new());
            }
            out.push(format!("## {sec_name}"));
            out.push(String::new());
            out.extend(new_lines);
        } else {
            out.extend(new_lines);
        }
    }

    join_lines(&out, uses_crlf, trailing_nl)
}

/// Produce a compact human-readable diff between `old` and `new` for `--dry-run`.
pub fn format_line_diff(old: &str, new: &str) -> String {
    let (a, _, _) = split_lines(old);
    let (b, _, _) = split_lines(new);
    let mut out = String::new();
    let max = a.len().max(b.len());
    let mut i = 0usize;
    let mut j = 0usize;
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j < b.len() && (i >= a.len() || (i + 1 < a.len() && a[i + 1] == b[j])) {
            if i < a.len() {
                out.push_str(&format!("- {}\n", a[i]));
                i += 1;
            } else {
                out.push_str(&format!("+ {}\n", b[j]));
                j += 1;
            }
        } else if i < a.len() && j + 1 < b.len() && a[i] == b[j + 1] {
            out.push_str(&format!("+ {}\n", b[j]));
            j += 1;
        } else {
            if i < a.len() {
                out.push_str(&format!("- {}\n", a[i]));
                i += 1;
            }
            if j < b.len() {
                out.push_str(&format!("+ {}\n", b[j]));
                j += 1;
            }
        }
        if i + j > max * 2 + 4 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Metis — Remaining Work & Roadmap

Legend: `[x]` done · `[~]` in progress · `[ ]` to do

```markdown
- [ ] Not a real task inside code fence
```

## Phase 1 — Setup
- [x] Verify `git status`
  - [x] Subtask one
- [~] Work in progress item
- [ ] Open item with [a link](https://example.com)

## Phase 2 — Release
- [ ] Cut v0.3.0
";

    #[test]
    fn parses_sections_states_subtasks_and_ignores_code_fences() {
        let doc = parse(SAMPLE);
        assert_eq!(doc.h1_title.as_deref(), Some("Metis — Remaining Work & Roadmap"));
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(doc.sections[0].name, "Phase 1 — Setup");
        assert_eq!(doc.sections[1].name, "Phase 2 — Release");
        assert_eq!(doc.tasks.len(), 5);
        assert_eq!(doc.tasks[0].state, TaskState::Done);
        assert_eq!(doc.tasks[1].parent_idx, Some(0));
        assert_eq!(doc.tasks[2].state, TaskState::InProgress);
        assert_eq!(doc.tasks[3].state, TaskState::Open);
        assert_eq!(doc.tasks[4].section.as_deref(), Some("Phase 2 — Release"));
    }

    #[test]
    fn toggle_produces_exact_one_line_diff() {
        let doc = parse(SAMPLE);
        let open_line = doc.tasks[3].line_idx;
        let patched = apply_patches(
            SAMPLE,
            &[PatchOp::SetState {
                line_idx: open_line,
                state: TaskState::Done,
            }],
        );
        let diff = format_line_diff(SAMPLE, &patched);
        assert_eq!(
            diff,
            "- - [ ] Open item with [a link](https://example.com)\n+ - [x] Open item with [a link](https://example.com)\n"
        );
    }

    #[test]
    fn insert_into_existing_and_new_sections_preserves_prose() {
        let patched = apply_patches(
            SAMPLE,
            &[
                PatchOp::InsertTask {
                    section: Some("Phase 2 — Release".into()),
                    state: TaskState::Open,
                    title: "Announce release".into(),
                    indent: 0,
                    after_line: None,
                    anchor: None,
                },
                PatchOp::InsertTask {
                    section: Some("Phase 3 — Post-launch".into()),
                    state: TaskState::Open,
                    title: "Collect feedback".into(),
                    indent: 0,
                    after_line: None,
                    anchor: None,
                },
            ],
        );
        assert!(patched.contains("Legend: `[x]` done"));
        assert!(patched.contains("- [ ] Not a real task inside code fence"));
        assert!(patched.contains("- [ ] Cut v0.3.0\n- [ ] Announce release\n"));
        assert!(patched.contains("## Phase 3 — Post-launch\n\n- [ ] Collect feedback\n"));
    }

    #[test]
    fn edit_title_preserves_anchor_and_crlf() {
        let crlf = "## Work\r\n* [ ] Old title <!-- metis:abc123 -->\r\n";
        let doc = parse(crlf);
        assert!(doc.uses_crlf);
        assert_eq!(doc.tasks[0].explicit_anchor.as_deref(), Some("abc123"));
        assert_eq!(doc.tasks[0].title, "Old title");

        let patched = apply_patches(
            crlf,
            &[PatchOp::SetTitle {
                line_idx: doc.tasks[0].line_idx,
                new_title: "New title".into(),
            }],
        );
        assert_eq!(
            patched,
            "## Work\r\n* [ ] New title <!-- metis:abc123 -->\r\n"
        );
    }
}
