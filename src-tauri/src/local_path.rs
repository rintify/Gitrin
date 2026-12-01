#[cfg(target_os = "macos")]
use crate::process::mac_open;
use gitrin_core::{
    git::Result,
    repository::{canonical, check_path},
};
#[cfg(windows)]
use std::process::Command;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

fn worktree_path(root: &Path, relative: &str) -> Result<PathBuf> {
    let relative = relative.trim_end_matches('/');
    check_path(relative)?;
    Ok(root.join(relative))
}

pub fn editor_target(root: &Path, relative: &str) -> Result<(PathBuf, bool)> {
    let path = canonical(&worktree_path(root, relative)?)?;
    if !path.starts_with(root) {
        return Err("対象を開けません".into());
    }
    let kind = path
        .metadata()
        .map_err(|error| error.to_string())?
        .file_type();
    if !(kind.is_dir() || kind.is_file()) {
        return Err("対象を開けません".into());
    }
    Ok((path, kind.is_dir()))
}

pub fn reveal_in_worktree(root: &Path, relative: &str) -> Result<()> {
    let target = worktree_path(root, relative)?;
    let (path, directory) = reveal_target(root, &target)?;
    reveal_in_file_manager(&path, directory)
}

fn reveal_target(root: &Path, mut path: &Path) -> Result<(PathBuf, bool)> {
    let metadata = loop {
        match path.symlink_metadata() {
            Ok(metadata) => break metadata,
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                path = path.parent().ok_or("対象のフォルダを開けません")?;
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    let directory = metadata.is_dir();
    let path = if directory {
        canonical(path)?
    } else {
        let parent = path.parent().ok_or("対象のフォルダを開けません")?;
        let name = path.file_name().ok_or("対象のファイルを開けません")?;
        canonical(parent)?.join(name)
    };
    if !path.starts_with(root) {
        return Err("リポジトリ内のパスを指定してください".into());
    }
    Ok((path, directory))
}

fn reveal_in_file_manager(path: &Path, directory: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let args: &[&str] = if directory {
            &["-b", "com.apple.finder"]
        } else {
            &["-R"]
        };
        return mac_open(args, &[path]);
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut explorer = Command::new("explorer.exe");
        if directory {
            explorer.arg(path);
        } else {
            explorer.raw_arg(format!(r#"/select,"{}""#, path.display()));
        }
        return explorer
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string());
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    open::that_detached(if directory {
        path
    } else {
        path.parent().unwrap_or(path)
    })
    .map_err(|error| error.to_string())
}

#[cfg(all(test, unix))]
#[test]
fn reveal_selects_the_symlink_and_falls_back_for_deleted_files() {
    let base = std::env::temp_dir().join(format!("gitrin-reveal-test-{}", std::process::id()));
    std::fs::create_dir(&base).unwrap();
    let root = canonical(&base).unwrap();
    let link = root.join("dangling");
    std::os::unix::fs::symlink(root.join("missing"), &link).unwrap();
    let revealed_link = reveal_target(&root, &link);
    let revealed_parent = reveal_target(&root, &root.join("missing/nested.txt"));
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(revealed_link.unwrap(), (link, false));
    assert_eq!(revealed_parent.unwrap(), (root, true));
}

#[cfg(test)]
#[test]
fn editor_targets_resolve_inside_the_current_worktree() {
    use std::fs;

    let base = tempfile::tempdir().unwrap();
    let root = canonical(base.path()).unwrap();
    let main = root.join("main");
    let linked = root.join("linked 日本語");
    for worktree in [&main, &linked] {
        fs::create_dir_all(worktree.join("src")).unwrap();
        fs::write(worktree.join("src/file.txt"), b"unchanged").unwrap();
    }
    assert_eq!(
        editor_target(&linked, "src/file.txt").unwrap(),
        (linked.join("src/file.txt"), false)
    );
    assert_eq!(
        editor_target(&linked, "src/").unwrap(),
        (linked.join("src"), true)
    );
    assert!(editor_target(&linked, "src/missing.txt").is_err());
    assert!(editor_target(&linked, "../main/src/file.txt").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(main.join("src/file.txt"), linked.join("outside")).unwrap();
        assert!(editor_target(&linked, "outside").is_err());
    }
}
