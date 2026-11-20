use crate::{git::decode, model::*};

pub fn changes(bytes: &[u8]) -> Vec<FileChange> {
    let mut fields = bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let Some(field) = fields.next() {
        let field = decode(field);
        let kind = field.as_bytes()[0];
        let (mut status, mut path, mut old_path, mut submodule) = ("..", "", None, false);
        let mut conflict_stages = 0;
        match kind {
            b'1' | b'2' | b'u' => {
                let count = match kind {
                    b'1' => 9,
                    b'2' => 10,
                    _ => 11,
                };
                let parts: Vec<_> = field.splitn(count, ' ').collect();
                if parts.len() != count {
                    continue;
                }
                status = parts[1];
                submodule = parts[2].starts_with('S') || parts[3..=5].contains(&"160000");
                if kind == b'u' {
                    for (index, mode) in parts[3..=5].iter().enumerate() {
                        if *mode != "000000" {
                            conflict_stages |= 1 << index;
                        }
                    }
                }
                path = parts[count - 1];
                if kind == b'2' {
                    old_path = fields.next().map(decode);
                }
            }
            b'?' => {
                status = ".?";
                path = &field[2..];
            }
            _ => {}
        }
        if !path.is_empty() {
            let mut codes = status.chars();
            changes.push(FileChange {
                path: path.into(),
                old_path,
                staged: codes.next().unwrap_or('.'),
                unstaged: codes.next().unwrap_or('.'),
                conflict: kind == b'u',
                conflict_stages,
                submodule,
            });
        }
    }
    changes
}

pub fn diff_files(bytes: &[u8]) -> Vec<DiffFile> {
    let mut fields = bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    let mut files = Vec::new();
    while let Some(status) = fields.next() {
        let kind = status[0] as char;
        let Some(path) = fields.next() else { break };
        let (path, old_path) = if matches!(kind, 'R' | 'C') {
            let Some(next) = fields.next() else { break };
            (next, Some(decode(path)))
        } else {
            (path, None)
        };
        files.push(DiffFile {
            path: decode(path),
            old_path,
            kind,
        });
    }
    files
}

pub fn branch_refs(text: &str) -> BranchRefs {
    let mut refs = BranchRefs::default();
    refs.branches = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\0');
            let reference = parts.next()?;
            let oid = parts.next()?;
            let upstream = parts.next()?;
            let upstream_remote = parts.next()?;
            let upstream_ref = parts.next()?;
            let symref = parts.next()?;
            if !symref.is_empty() {
                if reference.starts_with("refs/remotes/") && reference.ends_with("/HEAD") {
                    refs.remote_heads.insert(reference.into(), symref.into());
                }
                return None;
            }
            let remote = reference.starts_with("refs/remotes/");
            Some(Branch {
                name: reference
                    .strip_prefix("refs/heads/")
                    .or_else(|| reference.strip_prefix("refs/remotes/"))?
                    .into(),
                reference: reference.into(),
                oid: oid.into(),
                remote,
                upstream: nonempty(upstream),
                upstream_remote: nonempty(upstream_remote),
                upstream_ref: nonempty(upstream_ref),
            })
        })
        .collect();
    refs
}

fn nonempty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.into())
}

pub fn worktrees(bytes: &[u8]) -> Vec<Worktree> {
    let mut worktrees = Vec::new();
    let mut current: Option<Worktree> = None;
    for field in bytes.split(|byte| *byte == 0) {
        let field = decode(field);
        if let Some(path) = field.strip_prefix("worktree ") {
            worktrees.extend(current.take());
            current = Some(Worktree {
                path: path.into(),
                branch: None,
                head: None,
                locked: false,
                bare: false,
                prunable: false,
            });
        } else if let Some(tree) = current.as_mut() {
            if let Some(branch) = field.strip_prefix("branch ") {
                tree.branch = Some(branch.into());
            } else if let Some(head) = field.strip_prefix("HEAD ") {
                tree.head = Some(head.into());
            } else {
                tree.locked |= field == "locked" || field.starts_with("locked ");
                tree.prunable |= field == "prunable" || field.starts_with("prunable ");
                tree.bare |= field == "bare";
            }
        }
    }
    worktrees.extend(current);
    worktrees
}

pub fn commits(bytes: &[u8]) -> Vec<Commit> {
    let fields: Vec<_> = bytes.split(|byte| *byte == 0).collect();
    fields
        .as_chunks::<6>()
        .0
        .iter()
        .map(|row| Commit {
            oid: decode(row[0]),
            parents: decode(row[1])
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            author: decode(row[2]),
            date: decode(row[3]),
            title: decode(row[4]),
            body: decode(row[5]).trim_end_matches('\n').into(),
        })
        .collect()
}
