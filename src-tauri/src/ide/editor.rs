use gitrin_core::git::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
#[cfg(not(target_os = "macos"))]
use std::{ffi::OsStr, io, process::Command};

#[cfg(target_os = "macos")]
pub const APPLICATION_EXTENSION: Option<&str> = Some("app");
#[cfg(windows)]
pub const APPLICATION_EXTENSION: Option<&str> = Some("exe");
#[cfg(not(any(windows, target_os = "macos")))]
pub const APPLICATION_EXTENSION: Option<&str> = None;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Editor {
    Vscode,
    Cursor,
    Zed,
    Vscodium,
}

pub const EDITORS: [Editor; 4] = [
    Editor::Vscode,
    Editor::Cursor,
    Editor::Zed,
    Editor::Vscodium,
];

impl Editor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vscode => "Visual Studio Code",
            Self::Cursor => "Cursor",
            Self::Zed => "Zed",
            Self::Vscodium => "VSCodium",
        }
    }

    #[cfg(target_os = "macos")]
    fn bundle(self) -> &'static str {
        match self {
            Self::Vscode => "com.microsoft.VSCode",
            Self::Cursor => "com.todesktop.230313mzl4w4u92",
            Self::Zed => "dev.zed.Zed",
            Self::Vscodium => "com.vscodium",
        }
    }

    #[cfg(windows)]
    fn windows_install(self) -> (&'static str, &'static str) {
        match self {
            Self::Vscode => ("Microsoft VS Code", "Code.exe"),
            Self::Cursor => ("Cursor", "Cursor.exe"),
            Self::Zed => ("Zed", "zed.exe"),
            Self::Vscodium => ("VSCodium", "VSCodium.exe"),
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn command(self) -> &'static str {
        match self {
            Self::Vscode => "code",
            Self::Cursor => "cursor",
            Self::Zed => "zed",
            Self::Vscodium => "codium",
        }
    }
}

pub fn open(paths: &[&Path], editor: Option<Editor>) -> Result<()> {
    if let Some(editor) = editor {
        open_first(paths, &[editor])
            .map_err(|error| format!("{} で開けませんでした\n{error}", editor.label()))
    } else {
        open_first(paths, &EDITORS)
    }
}

pub fn validate_application(application: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    let valid = application.join("Contents/Info.plist").is_file();
    #[cfg(not(target_os = "macos"))]
    let valid = application.is_file();
    let matches_extension = APPLICATION_EXTENSION.is_none_or(|extension| {
        application
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case(extension))
    });
    if !application.is_absolute() || !matches_extension || !valid {
        return Err(format!(
            "IDE 設定でアプリを選び直してください\n{}",
            application.display()
        ));
    }
    Ok(())
}

pub fn open_application(paths: &[&Path], application: &Path) -> Result<()> {
    validate_application(application)?;
    #[cfg(target_os = "macos")]
    let opened = crate::process::mac_open(["-a".as_ref(), application.as_os_str()], paths);
    #[cfg(not(target_os = "macos"))]
    let opened = spawn_editor(application.as_os_str(), paths);
    opened.map_err(|error| format!("{} で開けませんでした\n{error}", application.display()))
}

#[cfg(not(target_os = "macos"))]
fn spawn_editor(executable: &OsStr, paths: &[&Path]) -> io::Result<()> {
    let mut child = Command::new(executable).args(paths).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn unavailable() -> String {
    "フォルダを開けるエディタが見つかりません".into()
}

#[cfg(target_os = "macos")]
fn open_first(paths: &[&Path], editors: &[Editor]) -> Result<()> {
    use crate::process::mac_open;

    for editor in editors {
        match mac_open(&["-b", editor.bundle()], paths) {
            Ok(()) => return Ok(()),
            Err(error) if editors.len() == 1 => return Err(error),
            Err(_) => {}
        }
    }
    Err(unavailable())
}

#[cfg(windows)]
fn open_first(paths: &[&Path], editors: &[Editor]) -> Result<()> {
    let executable = windows_folder_editor(editors).ok_or_else(unavailable)?;
    spawn_editor(executable.as_os_str(), paths).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn windows_folder_editor(editors: &[Editor]) -> Option<PathBuf> {
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    for directory in std::env::split_paths(&search_path).filter(|directory| directory.is_absolute())
    {
        // Their PATH entries often expose only a batch wrapper under bin.
        let install_root = directory
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| name.eq_ignore_ascii_case("bin"))
            .and_then(|_| directory.parent());
        for root in std::iter::once(directory.as_path()).chain(install_root) {
            if let Some(editor) = editors
                .iter()
                .map(|editor| root.join(editor.windows_install().1))
                .find(|path| path.is_file())
            {
                return Some(editor);
            }
        }
    }
    let local = std::env::var_os("LOCALAPPDATA").map(|path| PathBuf::from(path).join("Programs"));
    let system = std::env::var_os("ProgramFiles").map(PathBuf::from);
    local.into_iter().chain(system).find_map(|root| {
        editors
            .iter()
            .map(|editor| {
                let (folder, exe) = editor.windows_install();
                root.join(folder).join(exe)
            })
            .find(|path| path.is_file())
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_first(paths: &[&Path], editors: &[Editor]) -> Result<()> {
    for editor in editors {
        match spawn_editor(OsStr::new(editor.command()), paths) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err(unavailable())
}
