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

pub fn detect(input: &CommitMessageInput) -> Vec<&'static str> {
    find(input.text_parts())
}

fn find<'a>(parts: impl Iterator<Item = &'a str> + Clone) -> Vec<&'static str> {
    DETECTORS
        .iter()
        .filter_map(|(name, pattern)| {
            parts
                .clone()
                .any(|text| pattern.is_match(text))
                .then_some(*name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn matches_added_removed_and_previous_text_without_returning_secret_values() {
        let samples = [
            String::from("+-----BEGIN OPENSSH PRIVATE KEY-----"),
            format!("-OLD=ghp_{}", "0".repeat(36)),
            String::from("+Authorization: Bearer sample.test.value"),
            String::from("Previous message referenced https://test:sample-value@example.test"),
            String::from("+export SERVICE_PASSWORD='sample-value'"),
        ];
        assert_eq!(find(samples.iter().map(String::as_str)).len(), 5);
        assert!(find(
            [
                "+const tokens = parser.read()",
                "+API_TOKEN=$API_TOKEN",
                "Update tests"
            ]
            .into_iter()
        )
        .is_empty());
    }
}
