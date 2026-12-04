use crate::{
    git::{decode, pathname, Result},
    model::ConflictSide,
    repository::check_path,
    Repository,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::PathBuf,
};

const MISSING_WORK_FILE: &str = "作業ファイルがありません";
const FILE_LEVEL_CONFLICT: &str = "ファイル単位で採用する版を選んでください";
const BINARY_CONFLICT: &str = "バイナリファイルです\n採用する版を選んでください";
const INVALID_CONFLICT_MARKERS: &str = "競合マーカーを解析できません\n外部エディタで編集してください";
const SOURCE_CONFLICT_MARKERS: &str = "元のファイルにも競合マーカーの記述があります\n外部エディタで確認してください";
const ORPHANED_CONFLICT_MARKERS: &str = "対応する行がない競合マーカーが残っています\n外部エディタで確認してください";
const MAX_CONFLICT_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Segment {
    Context {
        text: String,
    },
    Block {
        current: String,
        incoming: String,
        above: String,
        below: String,
        choice: Option<ConflictSide>,
    },
}

#[derive(Debug, Serialize)]
pub struct ConflictView {
    pub version: String,
    pub segments: Vec<Segment>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    identity: String,
    original: String,
    choices: Vec<Option<ConflictSide>>,
    // Git inserts a line ending before conflict markers even when the actual
    // last line of the side has none. Keep those bytes for separating "both".
    #[serde(default)]
    synthetic_eol: [usize; 2],
    #[serde(default)]
    marker_width: Option<usize>,
}

struct Block<'a> {
    start: usize,
    end: usize,
    current: &'a str,
    incoming: &'a str,
    above: &'a str,
    below: &'a str,
}

fn marker(line: &str, byte: u8, width: usize) -> Option<&str> {
    let line = line.trim_end_matches(['\r', '\n']);
    let count = line.bytes().take_while(|b| *b == byte).count();
    (count == width && (line.len() == width || line.as_bytes()[width] == b' '))
        .then(|| line[width..].trim())
}

fn blocks(text: &str, configured: Option<usize>) -> Result<Vec<Block<'_>>> {
    let mut offset = 0;
    let mut lines = text.split_inclusive('\n').map(|line| {
        let start = offset;
        offset += line.len();
        (start, line)
    });
    let invalid = INVALID_CONFLICT_MARKERS;
    let mut result = Vec::new();
    while let Some((start, line)) = lines.next() {
        let width = line.bytes().take_while(|b| *b == b'<').count();
        if !configured.map_or(width >= 3, |size| width == size) {
            continue;
        }
        let Some(above) = marker(line, b'<', width) else {
            continue;
        };
        let mut ancestor = None;
        let (split, separator) = loop {
            let (at, line) = lines.next().ok_or(invalid)?;
            if marker(line, b'=', width).is_some() {
                break (at, line);
            }
            if marker(line, b'<', width).is_some() || marker(line, b'>', width).is_some() {
                return Err(invalid.into());
            }
            if marker(line, b'|', width).is_some() && ancestor.replace(at).is_some() {
                return Err(invalid.into());
            }
        };
        let (end, last, below) = loop {
            let (at, line) = lines.next().ok_or(invalid)?;
            if let Some(label) = marker(line, b'>', width) {
                break (at, line, label);
            }
            if [b'<', b'=', b'|']
                .iter()
                .any(|&delimiter| marker(line, delimiter, width).is_some())
            {
                return Err(invalid.into());
            }
        };
        result.push(Block {
            start,
            end: end + last.len(),
            above,
            below,
            current: &text[start + line.len()..ancestor.unwrap_or(split)],
            incoming: &text[split + separator.len()..end],
        });
    }
    Ok(result)
}

// Count marker-looking lines outside balanced blocks. The second count is the
// maximum number of identical literals in either of Git's source versions.
fn context_delimiters<'a>(
    text: &'a str,
    blocks: &[Block],
    configured: Option<usize>,
) -> HashMap<&'a str, (usize, usize)> {
    let mut counts = HashMap::new();
    let mut start = 0;
    for (end, next) in blocks
        .iter()
        .map(|b| (b.start, b.end))
        .chain([(text.len(), text.len())])
    {
        for line in text[start..end].lines() {
            let Some(&byte @ (b'<' | b'=' | b'|' | b'>')) = line.as_bytes().first() else {
                continue;
            };
            let width = line.bytes().take_while(|b| *b == byte).count();
            if (width >= 3 || configured == Some(width)) && marker(line, byte, width).is_some() {
                counts.entry(line).or_insert((0, 0)).0 += 1;
            }
        }
        start = next;
    }
    counts
}

fn trim_synthetic_eol(text: &str, width: usize) -> &str {
    match width {
        1 => text.strip_suffix('\n').unwrap_or(text),
        2 => text.strip_suffix("\r\n").unwrap_or(text),
        _ => text,
    }
}

fn render(
    original: &str,
    blocks: &[Block],
    choices: &[Option<ConflictSide>],
    synthetic_eol: [usize; 2],
) -> String {
    let mut result = String::new();
    let mut at = 0;
    for (block, choice) in blocks.iter().zip(choices) {
        result.push_str(&original[at..block.start]);
        let [current_eol, incoming_eol] = if block.end == original.len() {
            synthetic_eol
        } else {
            [0, 0]
        };
        let current = trim_synthetic_eol(block.current, current_eol);
        let incoming = trim_synthetic_eol(block.incoming, incoming_eol);
        match choice {
            Some(ConflictSide::Current) => result.push_str(current),
            Some(ConflictSide::Incoming) => result.push_str(incoming),
            Some(ConflictSide::Both) => {
                result.push_str(if block.incoming.is_empty() {
                    current
                } else {
                    block.current
                });
                result.push_str(incoming);
            }
            None => result.push_str(&original[block.start..block.end]),
        }
        at = block.end;
    }
    result.push_str(&original[at..]);
    result
}

pub fn resolve(text: &str, index: usize, side: ConflictSide) -> Result<String> {
    let blocks = blocks(text, None)?;
    let mut choices = vec![None; blocks.len()];
    *choices.get_mut(index).ok_or("競合箇所が見つかりません")? = Some(side);
    Ok(render(text, &blocks, &choices, [0, 0]))
}

// Compare the last working-tree line, including the optional CR, with the
// checkout representation of the original blob. External edits keep their own EOF.
fn synthetic_eol(side: &str, blob: &[u8]) -> usize {
    let Some(before_lf) = side.strip_suffix('\n') else {
        return 0;
    };
    if blob.ends_with(b"\n") {
        return 0;
    }
    let last = blob
        .rsplit(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    let line = before_lf.rsplit('\n').next().unwrap_or_default();
    if line.as_bytes() == last {
        return 1;
    }
    if line
        .strip_suffix('\r')
        .is_some_and(|s| s.as_bytes() == last)
    {
        return 2;
    }
    0
}

impl Repository {
    pub(crate) fn restore_conflict_markers(&self, path: &str) -> Result<()> {
        let target = self.root.join(path);
        let parent = target.parent().ok_or(MISSING_WORK_FILE)?;
        let version = self.versioned_changes()?.1;
        let preview = tempfile::tempdir_in(&self.git_dir).map_err(|error| error.to_string())?;
        for ancestor in parent.ancestors().take_while(|dir| dir.starts_with(&self.root)) {
            let attributes = ancestor.join(".gitattributes");
            if attributes.symlink_metadata().is_ok_and(|metadata| metadata.is_file()) {
                let relative = attributes.strip_prefix(&self.root).map_err(|error| error.to_string())?;
                let copy = preview.path().join(relative);
                fs::create_dir_all(copy.parent().ok_or(MISSING_WORK_FILE)?).map_err(|error| error.to_string())?;
                fs::copy(attributes, copy).map_err(|error| error.to_string())?;
            }
        }
        let worktree = format!("--work-tree={}", pathname(preview.path())?);
        self.git.write(&[&worktree, "restore", "--worktree", "--merge", "--no-recurse-submodules", "--", path])?;
        let generated = preview.path().join(path);
        let metadata = generated.symlink_metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.len() > MAX_CONFLICT_BYTES {
            return Err("競合マーカーを復元できません".into());
        }
        let text = fs::read_to_string(&generated).map_err(|error| error.to_string())?;
        if text.contains('\0') || blocks(&text, self.conflict_marker_width(path)?)?.is_empty() {
            return Err("競合マーカーを復元できません".into());
        }
        if self.versioned_changes()?.1 != version {
            return Err("競合の内容が変わりました\n更新された差分を確認してください".into());
        }
        let mut output = tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
        output.write_all(text.as_bytes()).map_err(|error| error.to_string())?;
        output.as_file().set_permissions(metadata.permissions()).map_err(|error| error.to_string())?;
        output.persist(target).map_err(|error| error.to_string())?;
        Ok(())
    }

    fn conflict_marker_width(&self, path: &str) -> Result<Option<usize>> {
        let attr = self.git.read(&["check-attr", "-z", "conflict-marker-size", "--", path])?;
        Ok(attr.split(|&b| b == 0).nth(2)
            .and_then(|value| std::str::from_utf8(value).ok()?.parse::<usize>().ok())
            .filter(|width| *width > 0))
    }

    pub(crate) fn clear_conflict_records(&self) {
        let dir = self.git_dir.join("gitrin-resolutions");
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let _ = fs::remove_dir(dir);
        }
    }

    fn digest(&self, data: &[u8]) -> Result<String> {
        Ok(decode(&self.git.input(&["hash-object", "--stdin"], data)?)
            .trim()
            .into())
    }

    fn conflict_record(&self, path: &str) -> Result<Option<(Record, PathBuf, String)>> {
        check_path(path)?;
        let unresolved = self.git.read(&["ls-files", "-u", "-z", "--", path])?;
        let resolved = unresolved.is_empty();
        if resolved && self.operation().is_none() {
            return Ok(None);
        }
        let stages = if resolved {
            self.resolve_undo(Some(path))?
        } else {
            unresolved
        };
        if stages.is_empty() {
            return Ok(None);
        }
        let file = self.root.join(path);
        let metadata = fs::symlink_metadata(&file).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound { MISSING_WORK_FILE.into() } else { error.to_string() }
        })?;
        if !metadata.is_file()
            || metadata.len() > MAX_CONFLICT_BYTES
            || !file.canonicalize().is_ok_and(|p| p.starts_with(&self.root))
        {
            return Err(FILE_LEVEL_CONFLICT.into());
        }
        let text =
            fs::read_to_string(&file).map_err(|error| {
                if error.kind() == std::io::ErrorKind::InvalidData { FILE_LEVEL_CONFLICT.into() } else { error.to_string() }
            })?;
        if text.contains('\0') {
            return Err(BINARY_CONFLICT.into());
        }
        let operation = self.operation_marker().map(|(marker, name)| {
            let modified = fs::metadata(self.git_dir.join(marker))
                .and_then(|m| m.modified())
                .ok();
            (name, modified)
        });
        let identity = format!("{:?}/{operation:?}/{}", self.head(), self.digest(&stages)?);
        let storage = self
            .git_dir
            .join("gitrin-resolutions")
            .join(self.digest(path.as_bytes())?);
        if let Ok(bytes) = fs::read(&storage) {
            if let Ok(record) = serde_json::from_slice::<Record>(&bytes) {
                if record.identity == identity {
                    let blocks = blocks(&record.original, record.marker_width)?;
                    if blocks.len() == record.choices.len()
                        && render(
                            &record.original,
                            &blocks,
                            &record.choices,
                            record.synthetic_eol,
                        ) == text
                    {
                        if !resolved
                            || (record.choices.iter().all(Option::is_some)
                                && self
                                    .git
                                    .read(&["diff-files", "--name-only", "--", path])?
                                    .is_empty())
                        {
                            return Ok(Some((record, storage, text)));
                        }
                    }
                }
            }
        }
        if resolved {
            return Ok(None);
        }
        let mut oids = [None; 2];
        for row in stages.split(|&b| b == 0).filter(|row| !row.is_empty()) {
            let header = row.split(|&b| b == b'\t').next().unwrap_or_default();
            let mut fields = std::str::from_utf8(header)
                .map_err(|e| e.to_string())?
                .split_whitespace();
            let _mode = fields.next();
            let oid = fields.next();
            match fields.next() {
                Some("2") => oids[0] = oid,
                Some("3") => oids[1] = oid,
                _ => {}
            }
        }
        let [Some(ours), Some(theirs)] = oids else {
            return Err("ファイルの変更と削除が競合しています".into());
        };
        let marker_width = self.conflict_marker_width(path)?;
        let parsed = blocks(&text, marker_width)?;
        let mut delimiters = context_delimiters(&text, &parsed, marker_width);
        let mut eol = [0, 0];
        if !parsed.is_empty() || !delimiters.is_empty() {
            let openings: HashSet<_> = parsed
                .iter()
                .filter_map(|b| text[b.start..].lines().next())
                .collect();
            for (i, oid) in [ours, theirs].into_iter().enumerate() {
                let blob =
                    self.git
                        .read(&["cat-file", "--filters", &format!("--path={path}"), oid])?;
                // Source text can contain Git tutorials or Markdown underlines.
                // Only newly introduced unmatched delimiters indicate an incomplete edit.
                let mut counts = HashMap::new();
                for bytes in blob.split(|&b| b == b'\n') {
                    if !matches!(bytes.first(), Some(b'<' | b'>' | b'|' | b'=')) {
                        continue;
                    }
                    let Ok(line) = std::str::from_utf8(bytes) else {
                        continue;
                    };
                    let line = line.trim_end_matches('\r');
                    if openings.contains(line) {
                        return Err(SOURCE_CONFLICT_MARKERS.into());
                    }
                    if let Some(info) = delimiters.get_mut(line) {
                        let count = counts.entry(line).or_insert(0usize);
                        *count += 1;
                        info.1 = info.1.max(*count);
                    }
                }
                if let Some(last) = parsed.last().filter(|b| b.end == text.len()) {
                    eol[i] =
                        synthetic_eol(if i == 0 { last.current } else { last.incoming }, &blob);
                }
            }
        }
        if delimiters
            .values()
            .any(|(working, source)| working > source)
        {
            return Err(ORPHANED_CONFLICT_MARKERS.into());
        }
        let count = parsed.len();
        Ok(Some((
            Record {
                identity,
                original: text.clone(),
                choices: vec![None; count],
                synthetic_eol: eol,
                marker_width,
            },
            storage,
            text,
        )))
    }

    fn version(&self, record: &Record) -> Result<String> {
        self.digest(&serde_json::to_vec(record).map_err(|e| e.to_string())?)
    }

    pub fn conflict_view(&self, path: &str) -> Result<Option<ConflictView>> {
        let Some((record, _, _)) = self.conflict_record(path)? else {
            return Ok(None);
        };
        let version = self.version(&record)?;
        let mut segments = Vec::new();
        let mut at = 0;
        for (block, choice) in blocks(&record.original, record.marker_width)?
            .into_iter()
            .zip(record.choices)
        {
            if at < block.start {
                segments.push(Segment::Context {
                    text: record.original[at..block.start].into(),
                });
            }
            segments.push(Segment::Block {
                current: block.current.into(),
                incoming: block.incoming.into(),
                above: block.above.into(),
                below: block.below.into(),
                choice,
            });
            at = block.end;
        }
        if at < record.original.len() {
            segments.push(Segment::Context {
                text: record.original[at..].into(),
            });
        }
        Ok(Some(ConflictView { version, segments }))
    }

    pub(crate) fn choose_conflict(
        &self,
        path: &str,
        version: &str,
        index: usize,
        side: ConflictSide,
    ) -> Result<()> {
        let stale = "競合の内容が変わりました\n更新された差分を確認してください";
        let (mut record, storage, expected) = self.conflict_record(path)?.ok_or(stale)?;
        if self.version(&record)? != version {
            return Err(stale.into());
        }
        *record.choices.get_mut(index).ok_or(stale)? = Some(side);
        self.save_conflict_record(path, record, storage, &expected, None)
    }

    /// With `staged`, a fully resolved path is collected for one later `git add` instead of staged now.
    pub(crate) fn accept_remaining_conflict_blocks(&self, path: &str, side: ConflictSide, staged: Option<&mut Vec<String>>) -> Result<bool> {
        let (mut record, storage, expected) = match self.conflict_record(path) {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(false),
            Err(error) if matches!(error.as_str(),
                MISSING_WORK_FILE | FILE_LEVEL_CONFLICT | BINARY_CONFLICT |
                INVALID_CONFLICT_MARKERS | SOURCE_CONFLICT_MARKERS | ORPHANED_CONFLICT_MARKERS
            ) => return Ok(false),
            Err(error) => return Err(error),
        };
        if record.choices.is_empty() {
            return Ok(false);
        }
        for choice in &mut record.choices {
            choice.get_or_insert(side);
        }
        self.save_conflict_record(path, record, storage, &expected, staged)?;
        Ok(true)
    }

    fn save_conflict_record(&self, path: &str, record: Record, storage: PathBuf, expected: &str,
        staged: Option<&mut Vec<String>>) -> Result<()> {
        let stale = "競合の内容が変わりました\n更新された差分を確認してください";
        let result = render(
            &record.original,
            &blocks(&record.original, record.marker_width)?,
            &record.choices,
            record.synthetic_eol,
        );
        let parent = storage.parent().unwrap();
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut temp, &record).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        let file = self.root.join(path);
        let directory = file.parent().ok_or(stale)?;
        if !directory
            .canonicalize()
            .is_ok_and(|p| p.starts_with(&self.root))
        {
            return Err(stale.into());
        }
        let permissions = fs::symlink_metadata(&file)
            .map_err(|e| e.to_string())?
            .permissions();
        let mut working = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
        working
            .write_all(result.as_bytes())
            .map_err(|e| e.to_string())?;
        working
            .as_file()
            .set_permissions(permissions)
            .map_err(|e| e.to_string())?;
        if fs::read(&file).map_err(|e| e.to_string())? != expected.as_bytes() {
            return Err(stale.into());
        }
        working.persist(file).map_err(|e| e.to_string())?;
        temp.persist(storage).map_err(|e| e.to_string())?;
        if record.choices.iter().all(Option::is_some) {
            match staged {
                Some(paths) => paths.push(path.to_owned()),
                None => self.git.write(&["add", "--", path]).map(drop)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn divergent(ours: &str, theirs: &str, base: &str) -> (tempfile::TempDir, Repository) {
        let temp = tempfile::tempdir().unwrap();
        let git = crate::git::Git::new(temp.path());
        git.write(&["init", "-b", "main"]).unwrap();
        git.write(&["config", "user.name", "Test"]).unwrap();
        git.write(&["config", "user.email", "test@example.invalid"])
            .unwrap();
        git.write(&["config", "commit.gpgsign", "false"]).unwrap();
        git.write(&["config", "core.autocrlf", "false"]).unwrap();
        let commit = |data: &str| {
            fs::write(temp.path().join("file"), data).unwrap();
            git.write(&["add", "file"]).unwrap();
            git.write(&["commit", "-m", "edit"]).unwrap();
        };
        commit(base);
        git.write(&["switch", "-c", "topic"]).unwrap();
        commit(theirs);
        git.write(&["switch", "main"]).unwrap();
        commit(ours);
        assert!(git.write(&["merge", "topic"]).is_err());
        let repo = Repository::open(temp.path()).unwrap();
        (temp, repo)
    }

    #[test]
    fn adopting_the_last_block_preserves_the_real_eof_of_each_side() {
        for (ours, theirs, both) in [
            ("ours", "theirs", "ours\ntheirs"),
            ("ours", "theirs\n", "ours\ntheirs\n"),
            ("ours\n", "theirs", "ours\ntheirs"),
            ("ours\r", "theirs", "ours\r\ntheirs"),
        ] {
            let (_temp, repo) = divergent(ours, theirs, "base");
            for (side, expected) in [
                (ConflictSide::Both, both),
                (ConflictSide::Incoming, theirs),
                (ConflictSide::Current, ours),
            ] {
                let view = repo.conflict_view("file").unwrap().unwrap();
                repo.choose_conflict("file", &view.version, 0, side)
                    .unwrap();
                assert_eq!(
                    fs::read(repo.root.join("file")).unwrap(),
                    expected.as_bytes()
                );
                assert_eq!(
                    repo.git.read(&["show", ":file"]).unwrap(),
                    expected.as_bytes()
                );
            }
        }
    }

    #[test]
    fn literal_markers_in_a_document_cannot_be_staged_as_merge_decisions() {
        let example = "<<<<<<< HEAD\nexample A\n=======\nexample B\n>>>>>>> topic\n1\n2\n3\n4\n5\n";
        let (_temp, repo) = divergent(
            &format!("{example}ours\n"),
            &format!("{example}theirs\n"),
            &format!("{example}base\n"),
        );
        assert!(repo
            .conflict_view("file")
            .unwrap_err()
            .contains("元のファイル"));
        assert!(!repo.git.read(&["ls-files", "-u"]).unwrap().is_empty());
        assert!(fs::read_to_string(repo.root.join("file"))
            .unwrap()
            .contains(example));
    }

    #[test]
    fn configured_marker_size_distinguishes_documentation_from_the_actual_conflict() {
        let sample = "<<<<<<< HEAD\nexample A\n=======\nexample B\n>>>>>>> topic\n1\n2\n3\n4\n5\n";
        let (_temp, repo) = divergent(
            &format!("{sample}ours"),
            &format!("{sample}theirs"),
            &format!("{sample}base"),
        );
        repo.git.write(&["merge", "--abort"]).unwrap();
        fs::write(
            repo.git_dir.join("info/attributes"),
            "file conflict-marker-size=2\n",
        )
        .unwrap();
        assert!(repo.git.write(&["merge", "topic"]).is_err());
        let view = repo.conflict_view("file").unwrap().unwrap();
        assert_eq!(
            view.segments
                .iter()
                .filter(|s| matches!(s, Segment::Block { .. }))
                .count(),
            1
        );
        repo.choose_conflict("file", &view.version, 0, ConflictSide::Incoming)
            .unwrap();
        assert_eq!(
            fs::read_to_string(repo.root.join("file")).unwrap(),
            format!("{sample}theirs")
        );
    }

    #[test]
    fn orphaned_delimiters_need_review_but_original_literal_lines_do_not() {
        let (_temp, repo) = divergent(
            "Title\n=======\nours\n",
            "Title\n=======\ntheirs\n",
            "Title\n=======\nbase\n",
        );
        let file = repo.root.join("file");
        let merged = fs::read_to_string(&file).unwrap();
        fs::write(&file, merged.replace("<<<<<<< HEAD\n", "")).unwrap();
        assert!(repo
            .conflict_view("file")
            .unwrap_err()
            .contains("競合マーカーが残って"));
        fs::write(&file, "Title\n=======\nchosen\n").unwrap();
        let view = repo.conflict_view("file").unwrap().unwrap();
        assert!(matches!(
            view.segments.as_slice(),
            [Segment::Context { .. }]
        ));

        // Two spans of the same marker text should not hide one extra separator.
        fs::write(&file, "Title\n=======\nchosen\n=======\n").unwrap();
        assert!(repo.conflict_view("file").is_err());
    }

    #[test]
    fn diff3_and_custom_markers_preserve_context_and_crlf() {
        let original = "before\r\n<<<<<<<<< HEAD\r\nours\r\n||||||||| base\r\nold\r\n=========\r\ntheirs\r\n>>>>>>>>> topic\r\nafter";
        assert_eq!(
            resolve(original, 0, ConflictSide::Both).unwrap(),
            "before\r\nours\r\ntheirs\r\nafter"
        );
        assert!(resolve(
            "<<<<<<< HEAD\nTitle\n=======\nbody\n=======\ntheirs\n>>>>>>> topic\n",
            0,
            ConflictSide::Current
        )
        .is_err());
        assert!(resolve("<<<<<<< HEAD\nunterminated", 0, ConflictSide::Both).is_err());
    }
}
