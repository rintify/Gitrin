#[cfg(target_os = "macos")]
use crate::process::mac_open;
use gitrin_core::{
    git::Result,
    repository::{canonical, check_path},
    Repository,
};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
#[cfg(windows)]
use std::process::Command;

pub fn open_changed_path(repo: &Repository, relative: &str, reveal: bool) -> Result<()> {
    let relative = relative.trim_end_matches('/');
    check_path(relative)?;
    let prefix = format!("{relative}/");
    let matches = |path: &str| path == relative || path.starts_with(&prefix);
    if !repo.status()?.iter().any(|file| matches(&file.path))
        && !repo
            .snapshot()?
            .resolved_conflicts
            .iter()
            .any(|path| matches(path))
    {
        return Err("Changes で対象を選び直してください".into());
    }

    let target = repo.root.join(relative);
    if reveal {
        let (path, directory) = reveal_target(&repo.root, &target)?;
        return reveal_in_file_manager(&path, directory);
    }
    let path = canonical(&target)?;
    if !path.starts_with(&repo.root) || !(path.is_dir() || path.is_file()) {
        return Err("対象を開けません".into());
    }

    if path.is_dir() {
        crate::ide::open_folder_in_editor(&path)
    } else {
        open_file_in_editor(&path)
    }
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
        return mac_open(args, path);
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

fn open_file_in_editor(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    return mac_open(&["-t"], path);

    #[cfg(windows)]
    return Command::new("notepad.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string());

    #[cfg(not(any(windows, target_os = "macos")))]
    open::that_detached(path).map_err(|error| error.to_string())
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
