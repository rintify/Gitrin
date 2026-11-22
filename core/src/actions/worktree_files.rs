use crate::git::Result;
use std::{fs, path::Path};

pub(super) fn trash_files(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<()> {
    #[cfg(target_os = "macos")]
    let result = {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::new();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context.delete_all(paths)
    };
    #[cfg(not(target_os = "macos"))]
    let result = trash::delete_all(paths);
    result.map_err(|error| format!("ゴミ箱への移動を完了できませんでした\nゴミ箱と変更ファイル一覧を確認してください\n{error}"))
}

pub(super) fn file_or_symlink_exists(metadata: std::io::Result<fs::Metadata>) -> Result<bool> {
    match metadata {
        Ok(info) if info.is_file() || info.is_symlink() => Ok(true),
        Ok(_) => Err("通常ファイルまたはシンボリックリンクを選択してください".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

pub(super) fn check_parent_directories(path: &Path) -> Result<()> {
    let parent = path.parent().ok_or("ファイルのフォルダが見つかりません")?;
    for ancestor in parent.ancestors() {
        let info = fs::symlink_metadata(ancestor)
            .map_err(|error| format!("フォルダを開けません\n{}\n{error}", ancestor.display()))?;
        if info.is_symlink() {
            return Err("シンボリックリンクを経由するパスは操作できません".into());
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn parent_validation_rejects_symlink_ancestors_but_accepts_a_symlink_as_the_item() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("target/nested")).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(root.join("target"), &link).unwrap();

    assert!(check_parent_directories(&link.join("nested/file")).is_err());
    assert!(check_parent_directories(&link).is_ok());
}
