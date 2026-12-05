use crate::{
    git::{decode, Result},
    repository::{check_path, Repository},
};
use std::{fs, io::Write, path::Path};

impl Repository {
    /// Stop tracking `path` and add an anchored rule for it to the root `.gitignore`.
    /// A path ending with `/` is a directory. The working files stay untouched.
    pub(super) fn ignore_path(&self, root: &str, path: &str) -> Result<()> {
        if Path::new(root) != self.root {
            return Err("ワークツリーが切り替わりました".into());
        }
        self.idle()?;
        let directory = path.ends_with('/');
        let target = path.strip_suffix('/').unwrap_or(path);
        let pattern = ignore_pattern(target, directory)?;
        let file = self.root.join(".gitignore");
        let current = match fs::symlink_metadata(&file) {
            Ok(info) if info.is_file() => fs::read(&file).map_err(|error| error.to_string())?,
            Ok(_) => return Err(".gitignore が通常のファイルではありません".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.to_string()),
        };
        let indexed = self.git.read(&["ls-files", "--stage", "-z", "--", target])?;
        for entry in indexed.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()) {
            let entry = decode(entry);
            if entry.starts_with("160000 ") {
                return Err("サブモジュールは追跡から除外できません".into());
            }
        }
        if !indexed.is_empty() {
            self.git.write(&["rm", "--cached", "-r", "-f", "-q", "--ignore-unmatch", "--", target])?;
        }
        let text = decode(&current);
        if text.lines().any(|line| line.trim_end_matches('\r') == pattern) {
            return Ok(());
        }
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let separator = if current.is_empty() || current.ends_with(b"\n") { "" } else { newline };
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut out| out.write_all(format!("{separator}{pattern}{newline}").as_bytes()))
            .map_err(|error| format!(".gitignore を更新できませんでした\n{error}"))
    }
}

/// A `.gitignore` rule that matches exactly `path` from the repository root.
fn ignore_pattern(path: &str, directory: bool) -> Result<String> {
    check_path(path)?;
    if path.contains(['\n', '\r']) {
        return Err("改行を含むパスは無視ルールに追加できません".into());
    }
    let mut pattern = String::from("/");
    for ch in path.chars() {
        if matches!(ch, '\\' | '*' | '?' | '[') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    // Git drops unescaped trailing spaces from a rule.
    let trimmed = pattern.trim_end_matches(' ').len();
    let spaces = pattern.len() - trimmed;
    pattern.truncate(trimmed);
    pattern.push_str(&"\\ ".repeat(spaces));
    if directory {
        pattern.push('/');
    }
    Ok(pattern)
}

#[cfg(test)]
mod tests {
    use super::ignore_pattern;

    #[test]
    fn ignore_pattern_matches_only_the_literal_path() {
        assert_eq!(ignore_pattern("build", true).unwrap(), "/build/");
        assert_eq!(ignore_pattern("a/#b!.txt", false).unwrap(), "/a/#b!.txt");
        assert_eq!(ignore_pattern("x*[1]?\\.log", false).unwrap(), "/x\\*\\[1]\\?\\\\.log");
        assert_eq!(ignore_pattern("trail  ", false).unwrap(), "/trail\\ \\ ");
        assert!(ignore_pattern("a\nb", false).is_err());
        assert!(ignore_pattern("../a", false).is_err());
    }
}
