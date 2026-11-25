use super::{decode, Repository, DIFF_FLAGS};
use crate::{actions::TEMPORARY_TITLE, git::Result, model::DiffSource};
use serde::Serialize;
use std::sync::atomic::AtomicBool;

const DIFF_LIMIT: usize = 128 * 1024;
const BLOB_LIMIT: usize = 256 * 1024;
const HISTORY_LIMIT: usize = 2048;
const PATCH_FILE_LIMIT: usize = 96;

#[derive(Serialize)]
pub struct CommitMessageInput {
    patches: Vec<String>,
    filenames: Vec<String>,
    previous_messages: Vec<String>,
    truncated: bool,
    #[serde(skip)]
    patch_paths: Vec<(String, String)>,
    #[serde(skip)]
    filename_paths: Vec<String>,
    #[serde(skip)]
    message_ids: Vec<String>,
}

impl CommitMessageInput {
    pub fn patches(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.patches.iter().zip(&self.patch_paths).map(|(patch, (old, new))| (patch.as_str(), old.as_str(), new.as_str()))
    }

    pub fn filenames(&self) -> impl Iterator<Item = (&str, &str)> {
        self.filenames.iter().zip(&self.filename_paths).map(|(name, path)| (name.as_str(), path.as_str()))
    }

    pub fn messages(&self) -> impl Iterator<Item = (&str, &str)> {
        self.previous_messages.iter().zip(&self.message_ids).map(|(message, id)| (message.as_str(), id.as_str()))
    }
}

impl Repository {
    pub fn commit_message_input(
        &self,
        oid: &str,
        cancel: &AtomicBool,
    ) -> Result<CommitMessageInput> {
        let commit = self.commit(oid)?;
        let source = DiffSource::Commit {
            oid: commit.oid.clone(),
            parent: 0,
        };
        let ends = self.endpoints(&source)?;
        let endpoints: Vec<_> = ends.iter().map(String::as_str).collect();
        let mut args = vec!["diff", "--raw", "--no-abbrev", "-z"];
        args.extend(DIFF_FLAGS);
        args.extend(&endpoints);
        args.push("--");
        let (listed, truncated) = self.git.read_prefix(&args, 4 * DIFF_LIMIT, cancel)?;
        let mut fields = listed.split(|byte| *byte == 0);
        let mut context = CommitMessageInput {
            patch_paths: Vec::new(),
            filename_paths: Vec::new(),
            message_ids: Vec::new(),
            patches: Vec::new(),
            filenames: Vec::new(),
            previous_messages: Vec::new(),
            truncated,
        };
        let mut remaining = DIFF_LIMIT;
        let mut examined = 0;
        while let Some(header) = fields.next().filter(|field| !field.is_empty()) {
            let header = std::str::from_utf8(header).map_err(|err| err.to_string())?;
            let mut header = header.trim_start_matches(':').split_whitespace();
            let (Some(old_mode), Some(new_mode), Some(old_oid), Some(new_oid), Some(status)) = (
                header.next(),
                header.next(),
                header.next(),
                header.next(),
                header.next(),
            ) else {
                if truncated {
                    break;
                }
                return Err("コミットの差分を読み取れません".into());
            };
            let Some(old_path) = fields.next() else { break };
            let path = if status.starts_with(['R', 'C']) {
                let Some(new_path) = fields.next() else { break };
                new_path
            } else {
                old_path
            };
            if path.is_empty() || (truncated && fields.clone().next().is_none()) {
                break;
            }
            let filename = decode(path.rsplit(|byte| *byte == b'/').next().unwrap_or(path));
            if filename.len() + 1 > remaining {
                context.truncated = true;
                break;
            }
            if examined >= PATCH_FILE_LIMIT
                || remaining < 256
                || std::str::from_utf8(path).is_err()
                || std::str::from_utf8(old_path).is_err()
            {
                context.truncated = true;
            } else if old_mode != "160000" && new_mode != "160000" {
                examined += 1;
                if self.message_text_blob(old_mode, old_oid, cancel)?
                    && (old_oid == new_oid || self.message_text_blob(new_mode, new_oid, cancel)?)
                {
                    let path = std::str::from_utf8(path).unwrap();
                    let old_path = std::str::from_utf8(old_path).unwrap();
                    let mut args = vec!["diff"];
                    args.extend(DIFF_FLAGS);
                    args.extend(&endpoints);
                    args.extend(["--", path]);
                    if path != old_path {
                        args.push(old_path);
                    }
                    let (patch, truncated) = self.git.read_prefix(&args, remaining, cancel)?;
                    if !truncated {
                        if let Ok(patch) = String::from_utf8(patch) {
                            if patch
                                .lines()
                                .filter(|line| line.starts_with("diff --git "))
                                .count()
                                == 1
                                && !patch.contains('\0')
                                && !patch.lines().any(|line| {
                                    line == "GIT binary patch"
                                        || (line.starts_with("Binary files ")
                                            && line.ends_with(" differ"))
                                })
                            {
                                remaining -= patch.len();
                                context.patch_paths.push((old_path.to_owned(), path.to_owned()));
                                context.patches.push(patch);
                                continue;
                            }
                        }
                    }
                    context.truncated |= truncated;
                }
            }
            remaining -= filename.len() + 1;
            context.filename_paths.push(decode(path));
            context.filenames.push(filename);
        }
        if let Some(parent) = commit.parents.first() {
            let (messages, _) = self.git.read_prefix(
                &[
                    "log",
                    "--first-parent",
                    "-5",
                    "-z",
                    "--format=%H%x00%B",
                    parent,
                    "--",
                ],
                5 * 64 * 1024,
                cancel,
            )?;
            let mut parts = messages.split(|b| *b == 0);
            while let (Some(id), Some(raw)) = (parts.next(), parts.next()) {
                if raw.is_empty() { continue; }
                let message = decode(&raw[..raw.len().min(HISTORY_LIMIT)]).trim().to_owned();
                if message.lines().next() != Some(TEMPORARY_TITLE) {
                    context.message_ids.push(decode(id));
                    context.previous_messages.push(message);
                }
            }
        }
        Ok(context)
    }

    fn message_text_blob(&self, mode: &str, oid: &str, cancel: &AtomicBool) -> Result<bool> {
        if mode == "000000" {
            return Ok(true);
        }
        let (blob, truncated) =
            self.git
                .read_prefix(&["cat-file", "blob", oid], BLOB_LIMIT, cancel)?;
        Ok(!truncated
            && !blob
                .iter()
                .any(|byte| byte.is_ascii_control() && !matches!(byte, b'\t' | b'\n' | b'\r'))
            && std::str::from_utf8(&blob).is_ok())
    }
}
