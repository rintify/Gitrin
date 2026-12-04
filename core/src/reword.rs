use crate::{
    git::{decode, pathname, Git, Result, Session},
    model::HistoryTarget,
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Rewrite {
    pub removed_signature: bool,
    pub oids: HashMap<String, String>,
}

pub(crate) fn rewrite(
    git: &Git,
    tip: &HistoryTarget,
    target: &str,
    message: &[u8],
    preserve_signatures: bool,
) -> Result<Rewrite> {
    let range = format!("{target}..{}", tip.head);
    let descendants = git.text(&[
        "--no-replace-objects",
        "rev-list",
        "--ancestry-path",
        "--topo-order",
        "--reverse",
        &range,
        "--",
    ])?;
    if target != tip.head && descendants.lines().last() != Some(tip.head.as_str()) {
        return Err("現在のブランチの履歴からコミットを選んでください".into());
    }
    let sign = git
        .text(&["config", "--bool", "--get", "commit.gpgsign"])
        .as_deref()
        == Ok("true");
    let mut rewritten = HashMap::<&str, String>::new();
    let mut removed_signature = false;
    // Keep one reader and one writer open so long histories do not start Git per commit.
    let mut reader = git.session(&["--no-replace-objects", "cat-file", "--batch"], true)?;
    let staging = tempfile::tempdir().map_err(|error| error.to_string())?;
    let object_file = staging.path().join("commit");
    let object_request = format!("{}\n", pathname(&object_file)?);
    let mut writer = if sign {
        None
    } else {
        Some(git.session(&["hash-object", "-t", "commit", "-w", "--stdin-paths", "--no-filters"], false)?)
    };
    // Change parent IDs in topological order. Trees, untouched parents and
    // descendant messages stay intact, so neither the index nor files are replayed.
    for oid in std::iter::once(target).chain(descendants.lines()) {
        let raw = read_commit(&mut reader, oid)?;
        let end = raw
            .windows(2)
            .position(|bytes| bytes == b"\n\n")
            .ok_or("コミットを読み取れません")?;
        let editing = oid == target;
        let original = &raw[end + 2..];
        if editing && message == original {
            return Ok(Rewrite::default());
        }
        let body = if editing { message } else { original };
        let mut headers = Vec::new();
        let mut skip = false;
        for header in raw[..end].split(|byte| *byte == b'\n') {
            if !header.starts_with(b" ") {
                let signature =
                    header.starts_with(b"gpgsig ") || header.starts_with(b"gpgsig-sha256 ");
                if signature && !sign && preserve_signatures {
                    return Err("署名付きのコミットを自動更新できません".into());
                }
                let replaced_tag_parent = header
                    .strip_prefix(b"mergetag object ")
                    .is_some_and(|parent| rewritten.contains_key(decode(parent).as_str()));
                removed_signature |= signature && !sign;
                skip = signature
                    || replaced_tag_parent
                    || (editing && header.starts_with(b"encoding "));
            }
            if skip {
                continue;
            }
            let replacement = header
                .strip_prefix(b"parent ")
                .and_then(|parent| rewritten.get(decode(parent).as_str()));
            if let Some(parent) = replacement {
                headers.extend_from_slice(b"parent ");
                headers.extend_from_slice(parent.as_bytes());
            } else {
                headers.extend_from_slice(header);
            }
            headers.push(b'\n');
        }
        let object = match writer.as_mut() {
            None => decode(&signed_commit(git, &headers, body)?).trim().to_owned(),
            Some(writer) => {
                headers.push(b'\n');
                headers.extend_from_slice(body);
                std::fs::write(&object_file, &headers).map_err(|error| error.to_string())?;
                writer.send(object_request.as_bytes())?;
                writer.line()?.trim().to_owned()
            }
        };
        rewritten.insert(oid, object);
    }
    if let Some(writer) = writer {
        writer.finish()?;
    }
    reader.finish()?;
    let head = rewritten
        .get(tip.head.as_str())
        .ok_or("書き換え後の先端が見つかりません")?;
    git.write(&[
        "update-ref",
        "-m",
        "Gitrin reword",
        &tip.branch,
        head,
        &tip.head,
    ])?;
    Ok(Rewrite {
        removed_signature,
        oids: rewritten
            .into_iter()
            .map(|(old, new)| (old.to_owned(), new))
            .collect(),
    })
}

fn read_commit(reader: &mut Session, oid: &str) -> Result<Vec<u8>> {
    reader.send(format!("{oid}\n").as_bytes())?;
    let header = reader.line()?;
    let mut fields = header.split(' ');
    let (Some(_), Some("commit"), Some(size)) = (fields.next(), fields.next(), fields.next()) else {
        return Err("コミットを読み取れません".into());
    };
    let size = size.parse::<usize>().map_err(|_| "コミットを読み取れません")?;
    let mut raw = reader.bytes(size + 1)?;
    if raw.pop() != Some(b'\n') {
        return Err("コミットを読み取れません".into());
    }
    Ok(raw)
}

fn signed_commit(git: &Git, headers: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    let mut tree = "";
    let mut parents = Vec::new();
    let mut encoding = "UTF-8";
    let mut env = Vec::new();
    for header in headers.split(|byte| *byte == b'\n') {
        let header = std::str::from_utf8(header).unwrap_or("");
        if let Some(value) = header.strip_prefix("tree ") {
            tree = value;
        } else if let Some(value) = header.strip_prefix("parent ") {
            parents.push(value);
        } else if let Some(value) = header.strip_prefix("encoding ") {
            encoding = value;
        } else if let Some(value) = header.strip_prefix("author ") {
            identity(
                value,
                ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_DATE"],
                &mut env,
            )?;
        } else if let Some(value) = header.strip_prefix("committer ") {
            identity(
                value,
                [
                    "GIT_COMMITTER_NAME",
                    "GIT_COMMITTER_EMAIL",
                    "GIT_COMMITTER_DATE",
                ],
                &mut env,
            )?;
        }
    }
    if env.len() != 6 {
        return Err("署名を作成するためのコミットの作成者情報を読み取れません".into());
    }
    let encoding = format!("i18n.commitEncoding={encoding}");
    let mut args = vec!["-c", &encoding, "commit-tree", tree, "-S", "-F", "-"];
    for parent in parents {
        args.extend(["-p", parent]);
    }
    git.input_with_env(&args, body, &env)
}

fn identity(
    value: &str,
    keys: [&'static str; 3],
    env: &mut Vec<(&'static str, String)>,
) -> Result<()> {
    let (who, date) = value
        .rsplit_once("> ")
        .ok_or("コミットの日時を読み取れません")?;
    let (name, email) = who
        .rsplit_once(" <")
        .ok_or("コミットの作成者情報を読み取れません")?;
    env.extend(
        keys.into_iter()
            .zip([name.to_owned(), email.to_owned(), format!("@{date}")]),
    );
    Ok(())
}
