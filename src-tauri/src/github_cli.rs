use gitrin_core::git::Result;
use serde_json::Value;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

pub const INSTALL: &str = "GitHub CLI (gh) をインストールしてください（https://cli.github.com/）";
pub const LOGIN: &str = "ターミナルで gh auth login --hostname github.com を実行してください";

fn executable() -> Option<PathBuf> {
    let name = if cfg!(windows) { "gh.exe" } else { "gh" };
    let mut dirs: Vec<_> = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    if cfg!(windows) {
        if let Some(path) = std::env::var_os("ProgramFiles") {
            dirs.push(PathBuf::from(path).join("GitHub CLI"));
        }
    }
    dirs.into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

pub fn network_options() -> Vec<String> {
    // Git asks for credentials only when the remote needs them. Keep the
    // helper local to this invocation and limited to GitHub HTTPS requests.
    let helper = match executable() {
        Some(path) => {
            let path = path.to_string_lossy();
            #[cfg(windows)]
            let path = path.replace('\\', "/");
            let path = path.replace('\'', "'\\''");
            format!("!f() {{ '{path}' auth git-credential \"$@\" || {{ echo '{LOGIN}' >&2; printf 'quit=true\\n'; }}; }}; f")
        }
        None => format!("!f() {{ echo '{INSTALL}' >&2; printf 'quit=true\\n'; }}; f"),
    };
    vec![
        "-c".into(),
        "credential.https://github.com.helper=".into(),
        "-c".into(),
        format!("credential.https://github.com.helper={helper}"),
    ]
}

pub fn api(path: &str, body: Option<Value>) -> Result<Value> {
    run_api(executable(), path, body)
}

fn run_api(program: Option<PathBuf>, path: &str, body: Option<Value>) -> Result<Value> {
    let program = program.ok_or(INSTALL)?;
    let mut cmd = Command::new(program);
    cmd.args(["api", "--hostname", "github.com", path])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env_remove("GH_DEBUG")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if body.is_some() {
        cmd.args(["--input", "-"]).stdin(Stdio::piped());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("GitHub CLI を起動できません\n{e}"))?;
    let written = if let Some(body) = body {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.to_string().as_bytes())
    } else {
        Ok(())
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        if message.contains("gh auth login")
            || message.contains("HTTP 401")
            || out.status.code() == Some(4)
        {
            return Err(LOGIN.into());
        }
        return Err(format!(
            "GitHub CLI の要求に失敗しました\n{}",
            message.trim()
        ));
    }
    written.map_err(|e| e.to_string())?;
    serde_json::from_slice(&out.stdout).map_err(|_| "GitHub の応答を読み取れません".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cli_explains_installation() {
        assert_eq!(run_api(None, "user", None), Err(INSTALL.into()));
    }

    #[cfg(unix)]
    #[test]
    fn signed_out_cli_and_network_failure_have_distinct_guidance() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = std::env::temp_dir().join(format!("gitrin-test-gh-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("gh");
        for (code, stderr, expected) in [
            (4, "", "ターミナルで gh auth login"),
            (
                1,
                "gh: Bad credentials (HTTP 401)",
                "ターミナルで gh auth login",
            ),
            (1, "network unavailable", "GitHub CLI の要求に失敗しました"),
        ] {
            fs::write(
                &path,
                format!("#!/bin/sh\necho '{stderr}' >&2\nexit {code}\n"),
            )
            .unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            assert!(run_api(Some(path.clone()), "user", None)
                .unwrap_err()
                .starts_with(expected));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
