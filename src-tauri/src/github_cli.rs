use crate::process;
use gitrin_core::git::{network_active, network_ticket, Result, NETWORK_DISABLED};
use serde_json::Value;
use std::{
    path::PathBuf,
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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

const MIN_INTERVAL: Duration = Duration::from_millis(500);
const DEFAULT_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_COOLDOWN: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Default)]
struct RequestSchedule {
    last_finished: Option<Instant>,
    limited_until: Option<Instant>,
    consecutive_limits: u32,
}

static API_SCHEDULE: Mutex<RequestSchedule> = Mutex::new(RequestSchedule {
    last_finished: None,
    limited_until: None,
    consecutive_limits: 0,
});

pub fn api(path: &str, body: Option<Value>) -> Result<Value> {
    let ticket = network_ticket()?;
    let mut schedule = API_SCHEDULE.lock().unwrap();
    if !network_active(ticket) {
        return Err(NETWORK_DISABLED.into());
    }
    if let Some(delay) = schedule
        .limited_until
        .and_then(|until| until.checked_duration_since(Instant::now()))
    {
        return Err(format!(
            "GitHub の API 制限中です\n約 {} 秒後に再試行してください",
            delay.as_secs() + 1
        ));
    }
    if let Some(delay) = schedule
        .last_finished
        .and_then(|last| MIN_INTERVAL.checked_sub(last.elapsed()))
    {
        thread::sleep(delay);
    }
    let result = run_api(executable(), path, body, ticket, &mut schedule);
    schedule.last_finished = Some(Instant::now());
    result
}

fn run_api(
    program: Option<PathBuf>,
    path: &str,
    body: Option<Value>,
    ticket: u64,
    schedule: &mut RequestSchedule,
) -> Result<Value> {
    let program = program.ok_or(INSTALL)?;
    let mut cmd = Command::new(program);
    cmd.args(["api", "--hostname", "github.com", "--include", path])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env_remove("GH_DEBUG");
    let body = body.map(|value| value.to_string());
    if body.is_some() {
        cmd.args(["--input", "-"]);
    }
    let out = process::run(
        cmd,
        "GitHub CLI",
        body.as_deref().map(str::as_bytes),
        ticket,
        || false,
        Duration::from_secs(30),
        16 * 1024 * 1024,
    )?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (headers, response) = split_response(&stdout);
    let value: Value = serde_json::from_str(response).unwrap_or(Value::Null);
    let message = String::from_utf8_lossy(&out.stderr);
    let exhausted = header(headers, "x-ratelimit-remaining") == Some("0");
    let explicitly_limited = header(headers, "retry-after").is_some()
        || headers
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            == Some("429")
        || is_rate_limit(&message)
        || value["message"].as_str().is_some_and(is_rate_limit)
        || value["errors"].as_array().is_some_and(|errors| {
            errors.iter().any(|error| {
                error["type"] == "RATE_LIMITED"
                    || error["message"].as_str().is_some_and(is_rate_limit)
            })
        });
    if exhausted || explicitly_limited {
        let retry_after = seconds(header(headers, "retry-after"));
        let reset = exhausted
            .then(|| {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                seconds(header(headers, "x-ratelimit-reset")).map(|reset| reset.saturating_sub(now))
            })
            .flatten();
        let delay = retry_after
            .into_iter()
            .chain(reset)
            .max()
            .filter(|delay| !delay.is_zero())
            .unwrap_or(DEFAULT_COOLDOWN * (1 << schedule.consecutive_limits.min(5)))
            .min(MAX_COOLDOWN);
        schedule.limited_until = Some(Instant::now() + delay);
        schedule.consecutive_limits = schedule.consecutive_limits.saturating_add(1);
        if explicitly_limited || !out.status.success() {
            return Err(format!(
                "GitHub の API 制限に達しました\n約 {} 秒後に再試行してください",
                delay.as_secs()
            ));
        }
    } else if out.status.success() {
        schedule.consecutive_limits = 0;
        schedule.limited_until = None;
    }

    if !out.status.success() {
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
    if value.is_null() {
        return Err("GitHub の応答を読み取れません".into());
    }
    Ok(value)
}

fn split_response(stdout: &str) -> (&str, &str) {
    if stdout.starts_with("HTTP/") {
        if let Some(parts) = stdout
            .split_once("\r\n\r\n")
            .or_else(|| stdout.split_once("\n\n"))
        {
            return parts;
        }
    }
    ("", stdout)
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then(|| value.trim()))
}

fn seconds(value: Option<&str>) -> Option<Duration> {
    value?.parse().ok().map(Duration::from_secs)
}

fn is_rate_limit(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("rate limit") || message.contains("http 429")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cli_explains_installation() {
        assert_eq!(
            run_api(
                None,
                "user",
                None,
                network_ticket().unwrap(),
                &mut RequestSchedule::default()
            ),
            Err(INSTALL.into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn retry_after_enforces_a_shared_cooldown() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gh");
        fs::write(
            &path,
            r#"#!/bin/sh
printf 'HTTP/2.0 429 Too Many Requests\r\nRetry-After: 73\r\n\r\n{"message":"Busy"}'
exit 1
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let mut schedule = RequestSchedule::default();
        let start = Instant::now();
        let error = run_api(
            Some(path),
            "graphql",
            None,
            network_ticket().unwrap(),
            &mut schedule,
        )
        .unwrap_err();
        assert!(error.contains("73 秒後"));
        assert!(schedule.limited_until.unwrap() >= start + Duration::from_secs(73));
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
            assert!(run_api(
                Some(path.clone()),
                "user",
                None,
                network_ticket().unwrap(),
                &mut RequestSchedule::default()
            )
            .unwrap_err()
            .starts_with(expected));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
