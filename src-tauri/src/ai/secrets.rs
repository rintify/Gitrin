use gitrin_core::repository::CommitMessageInput;
use regex::Regex;
use std::sync::LazyLock;

static DETECTORS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("秘密鍵", r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----"),
        ("サービスのトークンやキー", r"(?-u:\b)(?:gh[pousr]_[a-zA-Z0-9]{24,}|github_pat_[a-zA-Z0-9_]{25,}|sk-(?:proj-|ant-api\d+-)?[a-zA-Z0-9_-]{24,}|AKIA[A-Z0-9]{16}|ASIA[A-Z0-9]{16}|AIza[a-zA-Z0-9_-]{35}|xox[baprs]-[a-zA-Z0-9-]{12,}|glpat-[a-zA-Z0-9_-]{16,}|npm_[a-zA-Z0-9]{24,})"),
        ("Bearer トークンや JWT", r"(?i:\bbearer[ \t]+)[a-zA-Z0-9._~+/-]{12,}|\beyJ[a-zA-Z0-9_-]{5,}\.[a-zA-Z0-9_-]{5,}\.[a-zA-Z0-9_-]{8,}"),
        ("認証情報を含む URL", r"(?i)\b(?:https?|postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqps?)://[^/\s:@]+:[^/\s@]+@"),
        ("トークン・キー・パスワードの設定値", r#"(?i)\b(?:[a-z0-9]+[-_.])*(?:api[-_.]?key|access[-_.]?key(?:[-_.]?id)?|private[-_.]?key|client[-_.]?secret|secret(?:[-_.]?key)?|access[-_.]?token|auth[-_.]?token|refresh[-_.]?token|token|password|passwd|pwd)["']?[ \t]*[:=][ \t]*["'\x60]?(?:\\.|[^\s"'\x60,;{}\[\]$]){4,}"#),
    ].into_iter().map(|(name, pattern)| (name, Regex::new(pattern).expect("valid secret detector"))).collect()
});

#[derive(Clone, serde::Serialize)]
pub struct Finding {
    kind: &'static str,
    location: String,
    parts: Vec<LinePart>,
}

#[derive(Clone, serde::Serialize)]
struct LinePart {
    text: String,
    matched: bool,
}

fn safe_path(path: &str) -> String {
    let mut safe = std::borrow::Cow::Borrowed(path);
    for (_, pattern) in DETECTORS.iter() {
        if pattern.is_match(&safe) {
            safe = std::borrow::Cow::Owned(pattern.replace_all(&safe, "［伏字］").into_owned());
        }
    }
    safe.into_owned()
}

fn scan(text: &str, location: impl Fn() -> String, findings: &mut Vec<Finding>) {
    for (kind, pattern) in DETECTORS.iter() {
        let mut matches = pattern.find_iter(text).peekable();
        if matches.peek().is_none() {
            continue;
        }
        let mut parts = Vec::new();
        let mut end = 0;
        for hit in matches {
            if end < hit.start() {
                parts.push(LinePart {
                    text: text[end..hit.start()].to_owned(),
                    matched: false,
                });
            }
            parts.push(LinePart {
                text: hit.as_str().to_owned(),
                matched: true,
            });
            end = hit.end();
        }
        if end < text.len() {
            parts.push(LinePart {
                text: text[end..].to_owned(),
                matched: false,
            });
        }
        findings.push(Finding {
            kind,
            location: location(),
            parts,
        });
    }
}

fn hunk_start(range: &str, prefix: char) -> Option<usize> {
    range.strip_prefix(prefix)?.split(',').next()?.parse().ok()
}

fn scan_patch(patch: &str, old: &str, new: &str, findings: &mut Vec<Finding>) {
    let mut cursor = None;
    for (index, text) in patch.lines().enumerate() {
        if let Some(header) = text.strip_prefix("@@ ") {
            let mut ranges = header.split_whitespace();
            cursor = ranges
                .next()
                .and_then(|r| hunk_start(r, '-'))
                .zip(ranges.next().and_then(|r| hunk_start(r, '+')));
        }
        let mut position = None;
        if let Some((before, after)) = &mut cursor {
            match text.as_bytes().first() {
                Some(b'-') => {
                    position = Some((old, *before, "変更前"));
                    *before += 1;
                }
                Some(b'+') => {
                    position = Some((new, *after, "変更後"));
                    *after += 1;
                }
                Some(b' ') => {
                    position = Some((new, *after, "共通行"));
                    *before += 1;
                    *after += 1;
                }
                _ => {}
            }
        }
        scan(
            text,
            || match position {
                Some((path, line, side)) => format!("{} · {side} {line} 行目", safe_path(path)),
                None => format!("{} · 差分ヘッダー {} 行目", safe_path(new), index + 1),
            },
            findings,
        );
    }
}

pub fn detect(input: &CommitMessageInput) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (patch, old, new) in input.patches() {
        scan_patch(patch, old, new, &mut findings);
    }
    for (name, path) in input.filenames() {
        scan(
            name,
            || format!("{} · ファイル名", safe_path(path)),
            &mut findings,
        );
    }
    for (message, id) in input.messages() {
        for (index, text) in message.lines().enumerate() {
            scan(
                text,
                || {
                    format!(
                        "コミット {} のメッセージ · {} 行目",
                        id.chars().take(8).collect::<String>(),
                        index + 1
                    )
                },
                &mut findings,
            );
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_source_lines_and_matches_across_hunks() {
        let patch = format!("@@ -7,2 +9,2 @@\n context\n-OLD=ghp_{}\n+Authorization: Bearer sample.test.value\n@@ -40 +51 @@\n-----BEGIN OPENSSH PRIVATE KEY-----\n+export SERVICE_PASSWORD='sample-value'", "0".repeat(36));
        let mut found = Vec::new();
        scan_patch(&patch, "old/file", "new/file", &mut found);
        assert_eq!(
            found
                .iter()
                .map(|f| f.location.as_str())
                .collect::<Vec<_>>(),
            [
                "old/file · 変更前 8 行目",
                "new/file · 変更後 10 行目",
                "old/file · 変更前 40 行目",
                "new/file · 変更後 51 行目"
            ]
        );
        scan(
            "Previous message referenced https://test:sample-value@example.test",
            || "message".into(),
            &mut found,
        );
        assert_eq!(found.len(), 5);
        let source: String = found[3]
            .parts
            .iter()
            .map(|part| part.text.as_str())
            .collect();
        assert_eq!(source, "+export SERVICE_PASSWORD='sample-value'");
        assert_eq!(
            found[1]
                .parts
                .iter()
                .find(|part| part.matched)
                .unwrap()
                .text,
            "Bearer sample.test.value"
        );
        assert_eq!(safe_path("a/password=sample-value"), "a/［伏字］");
        scan("+API_TOKEN=$API_TOKEN", String::new, &mut found);
        assert_eq!(found.len(), 5);
    }
    #[test]
    fn preserves_unicode_and_highlights_each_occurrence() {
        let line = "  🧪 設定 password=demo-one と password=demo-two // 保持";
        let mut findings = Vec::new();
        scan(line, || "test".to_owned(), &mut findings);
        let parts = &findings[0].parts;
        assert_eq!(
            parts.iter().map(|p| p.text.as_str()).collect::<String>(),
            line
        );
        assert_eq!(
            parts
                .iter()
                .filter(|p| p.matched)
                .map(|p| p.text.as_str())
                .collect::<Vec<_>>(),
            ["password=demo-one", "password=demo-two"]
        );
    }
}
