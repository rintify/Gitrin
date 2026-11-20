use crate::git::Result;
use std::collections::HashSet;

struct Line<'a> {
    index: usize,
    text: &'a str,
    no_newline: bool,
}

fn start(field: &str) -> Option<usize> {
    field.get(1..)?.split(',').next()?.parse().ok()
}

fn range(start: usize, count: usize) -> String {
    format!(
        "{},{}",
        if count == 0 {
            start.saturating_sub(1)
        } else {
            start
        },
        count
    )
}

fn quoted(path: &str) -> String {
    let mut value = String::from("\"");
    for byte in path.bytes() {
        match byte {
            b'\\' | b'"' => {
                value.push('\\');
                value.push(byte as char);
            }
            32..=126 => value.push(byte as char),
            _ => value.push_str(&format!("\\{byte:03o}")),
        }
    }
    value.push('"');
    value
}

// A reverse selection uses the staged side as context. Recount each hunk
// against that side, then emit an ordinary forward patch for git apply.
pub fn select(patch: &str, path: &str, reverse: bool, selected: &[usize]) -> Result<String> {
    let selected: HashSet<_> = selected.iter().copied().collect();
    let mut seen = 0;
    let mut hunks = String::new();
    let mut shift: isize = 0;
    let mut total_before = 0;
    let mut total_after = 0;
    let mut source_absent = false;
    let mut target_absent = false;
    let mut mode = "100644";
    let mut lines = patch.split_terminator('\n').enumerate().peekable();
    while let Some((_, line)) = lines.next() {
        if let Some(value) = line.strip_prefix("new file mode ") {
            mode = value;
            if reverse {
                target_absent = true;
            } else {
                source_absent = true;
            }
        }
        if let Some(value) = line.strip_prefix("deleted file mode ") {
            mode = value;
            if reverse {
                source_absent = true;
            } else {
                target_absent = true;
            }
        }
        if !line.starts_with("@@ ") {
            continue;
        }
        let mut ranges = line.split_whitespace().skip(1);
        let old = ranges
            .next()
            .and_then(start)
            .ok_or("差分の位置が不正です")?;
        let new = ranges
            .next()
            .and_then(start)
            .ok_or("差分の位置が不正です")?;
        let mut body: Vec<Line<'_>> = Vec::new();
        while let Some(&(index, content)) = lines.peek() {
            match content.as_bytes().first() {
                Some(b' ' | b'+' | b'-') => body.push(Line {
                    index,
                    text: content,
                    no_newline: false,
                }),
                Some(b'\\') if !body.is_empty() => body.last_mut().unwrap().no_newline = true,
                _ => break,
            }
            lines.next();
        }

        let mut rendered = String::new();
        let mut before = 0;
        let mut after = 0;
        let previous = seen;
        for (line, marker) in ordered_changes(&body, reverse) {
            let keep = selected.contains(&line.index) && marker != b' ';
            seen += usize::from(keep);
            let marker = match (marker, keep) {
                (b'+', false) => continue,
                (b'-', false) => b' ',
                (marker, _) => marker,
            };
            before += usize::from(marker != b'+');
            after += usize::from(marker != b'-');
            rendered.push(marker as char);
            rendered.push_str(&line.text[1..]);
            rendered.push('\n');
            if line.no_newline {
                rendered.push_str("\\ No newline at end of file\n");
            }
        }
        total_before += before;
        total_after += after;
        if previous == seen {
            continue;
        }
        let source = if reverse { new } else { old };
        let original = line
            .split_whitespace()
            .nth(if reverse { 2 } else { 1 })
            .unwrap();
        let source = source + usize::from(original.ends_with(",0"));
        let dest = source.saturating_add_signed(shift);
        hunks.push_str(&format!(
            "@@ -{} +{} @@\n",
            range(source, before),
            range(dest, after)
        ));
        hunks.push_str(&rendered);
        shift += after as isize - before as isize;
    }
    if seen == 0 || seen != selected.len() {
        return Err("選択した変更行を現在の差分で確認できません".into());
    }

    let a = quoted(&format!("a/{path}"));
    let b = quoted(&format!("b/{path}"));
    let mut result = format!("diff --git {a} {b}\n");
    if source_absent && total_before == 0 {
        result.push_str(&format!("new file mode {mode}\n--- /dev/null\n+++ {b}\n"));
    } else if target_absent && total_after == 0 {
        result.push_str(&format!(
            "deleted file mode {mode}\n--- {a}\n+++ /dev/null\n"
        ));
    } else {
        result.push_str(&format!("--- {a}\n+++ {b}\n"));
    }
    result.push_str(&hunks);
    Ok(result)
}

// Pair old and new lines within each contiguous edit so staging one replacement
// keeps it in place even when a neighboring replacement is left unstaged.
fn ordered_changes<'a, 'text>(
    lines: &'a [Line<'text>],
    reverse: bool,
) -> Vec<(&'a Line<'text>, u8)> {
    let mut ordered = Vec::with_capacity(lines.len());
    let mut position = 0;
    while position < lines.len() {
        let line = &lines[position];
        if line.text.starts_with(' ') {
            ordered.push((line, b' '));
            position += 1;
            continue;
        }
        let end = lines[position..]
            .iter()
            .position(|line| line.text.starts_with(' '))
            .map_or(lines.len(), |length| position + length);
        let removed = if reverse { '+' } else { '-' };
        let (mut before, mut after): (Vec<_>, Vec<_>) = lines[position..end]
            .iter()
            .partition(|line| line.text.starts_with(removed));
        let length = before.len().max(after.len());
        before.reverse();
        after.reverse();
        for _ in 0..length {
            if let Some(line) = before.pop() {
                ordered.push((line, b'-'));
            }
            if let Some(line) = after.pop() {
                ordered.push((line, b'+'));
            }
        }
        position = end;
    }
    ordered
}
