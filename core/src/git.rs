use std::{
    ffi::{OsStr, OsString},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdout, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

mod progress;
pub use progress::ProgressReporter;

pub type Result<T> = std::result::Result<T, String>;

pub(crate) enum PushResult {
    Sent,
    NeedsPull(String),
}

pub static NETWORK_AUTH: std::sync::OnceLock<fn() -> Vec<String>> = std::sync::OnceLock::new();
pub const NETWORK_DISABLED: &str = "通信はオフです\nメニューバーの通信設定からオンにできます";
static NETWORK_GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn network_enabled() -> bool {
    NETWORK_GENERATION.load(Ordering::Acquire) % 2 == 0
}

pub fn set_network_enabled(enabled: bool) {
    let mut generation = NETWORK_GENERATION.load(Ordering::Acquire);
    while enabled != (generation % 2 == 0) {
        match NETWORK_GENERATION.compare_exchange_weak(
            generation, generation.wrapping_add(1), Ordering::AcqRel, Ordering::Acquire,
        ) {
            Ok(_) => return,
            Err(current) => generation = current,
        }
    }
}

pub fn network_ticket() -> Result<u64> {
    let generation = NETWORK_GENERATION.load(Ordering::Acquire);
    if generation % 2 == 0 { Ok(generation) } else { Err(NETWORK_DISABLED.into()) }
}

pub fn network_active(ticket: u64) -> bool {
    NETWORK_GENERATION.load(Ordering::Acquire) == ticket
}

const STDERR_LIMIT: usize = 256 * 1024;

struct Execution<'a> {
    input: Option<&'a [u8]>,
    env: &'a [(&'a str, String)],
    read_only: bool,
    accepted: &'a [i32],
    cancel: Option<&'a AtomicBool>,
    progress: Option<ProgressReporter<'a>>,
    network: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Git {
    cwd: PathBuf,
    index: Option<PathBuf>,
}

impl Git {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self { cwd: cwd.into(), index: None }
    }

    pub(crate) fn with_index(&self, path: &Path) -> Self {
        Self { cwd: self.cwd.clone(), index: Some(path.into()) }
    }

    pub(crate) fn uses_custom_index(&self) -> bool {
        self.index.is_some()
    }

    pub fn read(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, true, &[0])
    }

    pub fn text(&self, args: &[&str]) -> Result<String> {
        Ok(decode(&self.read(args)?)
            .trim_end_matches(['\n', '\r'])
            .into())
    }

    pub(crate) fn read_prefix(
        &self,
        args: &[&str],
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<(Vec<u8>, bool)> {
        self.collect(
            args,
            Execution { input: None, env: &[], read_only: true, accepted: &[0], cancel: Some(cancel), progress: None, network: None },
            move |stdout| {
                let mut bytes = Vec::new();
                stdout.take((limit + 1) as u64).read_to_end(&mut bytes)?;
                let truncated = bytes.len() > limit;
                bytes.truncate(limit);
                Ok(((bytes, truncated), false, truncated))
            },
            |_, status, stderr| Err(failure_message(status, stderr, &[])),
        )
    }

    pub fn write(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, false, &[0])
    }

    pub(crate) fn write_cancellable(&self, args: &[&str], cancel: &AtomicBool) -> Result<Vec<u8>> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Git 操作をキャンセルしました".into());
        }
        self.output(args, Execution {
            input: None, env: &[], read_only: false, accepted: &[0],
            cancel: Some(cancel), progress: None, network: None,
        })
    }

    pub(crate) fn read_input(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        self.run(args, Some(input), true, &[0])
    }

    pub fn input(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        self.run(args, Some(input), false, &[0])
    }

    pub(crate) fn input_with_env(
        &self,
        args: &[&str],
        input: &[u8],
        env: &[(&str, String)],
    ) -> Result<Vec<u8>> {
        self.output(
            args,
            Execution { input: Some(input), env, read_only: false, accepted: &[0], cancel: None, progress: None, network: None },
        )
    }

    pub fn diff(&self, args: &[&str], untracked: bool) -> Result<Vec<u8>> {
        self.run(
            args,
            None,
            true,
            if untracked { &[0, 1] } else { &[0] },
        )
    }

    pub(crate) fn graph_topology(&self, tips: &[String]) -> Result<Vec<u8>> {
        let input = tips.join("\n");
        self.collect(
            &["rev-list", "--topo-order", "--parents", "--ignore-missing", "--stdin", "--"],
            Execution {
                input: Some(input.as_bytes()),
                env: &[],
                read_only: true,
                accepted: &[0],
                cancel: None,
                progress: None,
                network: None,
            },
            |mut stdout| {
                let mut output = Vec::new();
                stdout.read_to_end(&mut output)?;
                Ok((output, false, false))
            },
            command_failure,
        )
    }

    pub fn network(&self, args: &[&str], cancel: &AtomicBool) -> Result<Vec<u8>> {
        self.network_with_progress(args, &[], cancel, None)
    }

    pub(crate) fn network_with_progress(
        &self,
        subcommand: &[&str],
        args: &[&str],
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<Vec<u8>> {
        self.network_output(subcommand, args, cancel, progress, command_failure)
    }

    pub(crate) fn push(
        &self,
        remote: &str,
        args: &[&str],
        refspec: &str,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<PushResult> {
        let push_urls = self.text(&["remote", "get-url", "--push", "--all", "--", remote]);
        let (source, destination) = refspec.split_once(':').ok_or("Push 対象を確認できません")?;
        let commit = self.text(&["rev-parse", "--verify", source])?;
        let first = self.push_once(remote, args, refspec, cancel, progress);
        let Err(error) = first else { return first; };
        if !error.lines().any(|line| line == "send-pack: unexpected disconnect while reading sideband packet")
            || cancel.load(Ordering::Relaxed)
        {
            return Err(error);
        }

        let Ok(push_url) = push_urls else { return Err(error); };
        if push_url.lines().count() != 1
            || self.text(&["remote", "get-url", "--", remote]).as_deref() != Ok(push_url.as_str())
        {
            return Err(error);
        }
        let Ok(advertised) = self.network(&["ls-remote", "--refs", "--", remote, destination], cancel) else {
            return Err(error);
        };
        let advertised = decode(&advertised);
        let Some((remote_commit, remote_ref)) = advertised.trim_end().split_once('\t') else {
            return Err(error);
        };
        if remote_ref != destination
            || self.text(&["remote", "get-url", "--push", "--all", "--", remote]).as_deref() != Ok(push_url.as_str())
            || self.text(&["rev-parse", "--verify", source]).as_deref() != Ok(commit.as_str())
        {
            return Err(error);
        }
        let publish = args.contains(&"--set-upstream");
        if remote_commit == commit && !publish {
            return Ok(PushResult::Sent);
        }
        if self.read(&["merge-base", "--is-ancestor", remote_commit, &commit]).is_err() {
            return Err(error);
        }

        // Keep the approved object fixed during the retry. Git needs a local branch name to set its upstream.
        let retry_spec = if publish { refspec.to_owned() } else { format!("{commit}:{destination}") };
        let retry_args: Vec<_> = args.iter().map(|arg| if *arg == refspec { retry_spec.as_str() } else { *arg }).collect();
        match self.push_once(remote, &retry_args, &retry_spec, cancel, progress) {
            Ok(PushResult::Sent) => Ok(PushResult::Sent),
            Ok(PushResult::NeedsPull(retry)) | Err(retry) => Err(format!("{error}\n\nPush の再試行に失敗しました\n{retry}")),
        }
    }

    fn push_once(
        &self,
        remote: &str,
        args: &[&str],
        refspec: &str,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<PushResult> {
        let mut subcommand = vec!["-c", "push.followTags=false"];
        if self.github_push_uses_default_http_version(remote) {
            // GitHub accepts Git's chunked uploads over HTTP/1.1.
            subcommand.extend(["-c", "http.https://github.com/.version=HTTP/1.1"]);
        }
        subcommand.extend(["push", "--porcelain"]);

        let mut result = PushResult::Sent;
        self.network_output(
            &subcommand,
            args, cancel, progress,
            |output, status, stderr| {
                let needs_pull = status.code() == Some(1) && decode(&output).lines().any(|line| {
                    let mut fields = line.split('\t');
                    fields.next() == Some("!") && fields.next() == Some(refspec)
                        && matches!(fields.next(), Some("[rejected] (fetch first)" | "[rejected] (non-fast-forward)"))
                });
                if needs_pull {
                    result = PushResult::NeedsPull(failure_message(status, stderr, &output));
                    Ok(Vec::new())
                } else {
                    command_failure(output, status, stderr)
                }
            },
        )?;
        Ok(result)
    }

    fn github_push_uses_default_http_version(&self, remote: &str) -> bool {
        let Ok(push_urls) = self.text(&["remote", "get-url", "--push", "--all", "--", remote]) else {
            return false;
        };
        let mut github_https = false;
        for push_url in push_urls.lines() {
            let Ok(mut url) = url::Url::parse(push_url) else { continue; };
            if url.scheme() != "https" || url.host_str() != Some("github.com") || url.port().is_some() {
                continue;
            }
            github_https = true;
            // Git matches the username but ignores the password when looking up a URL setting.
            let _ = url.set_password(None);
            let version = self.run(
                &["config", "--null", "--get-urlmatch", "http.version", url.as_str()],
                None, true, &[0, 1],
            );
            if !version.is_ok_and(|value| value.is_empty()) {
                return false;
            }
        }
        github_https
    }

    fn network_output(
        &self,
        subcommand: &[&str],
        args: &[&str],
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
        on_failure: impl FnOnce(Vec<u8>, ExitStatus, &[u8]) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Git 操作をキャンセルしました".into());
        }
        let ticket = network_ticket()?;
        let options = NETWORK_AUTH.get().map(|options| options()).unwrap_or_default();
        let mut command: Vec<&str> = options.iter().map(String::as_str).collect();
        command.extend_from_slice(subcommand);
        if progress.is_some() {
            command.push("--progress");
        }
        command.extend_from_slice(args);
        self.output_with_failure(
            &command,
            Execution {
                input: None,
                env: &[],
                read_only: false,
                accepted: &[0],
                cancel: Some(cancel),
                progress,
                network: Some(ticket),
            },
            on_failure,
        )
    }

    fn run(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        read_only: bool,
        accepted: &[i32],
    ) -> Result<Vec<u8>> {
        self.output(
            args,
            Execution {
                input,
                env: &[],
                read_only,
                accepted,
                cancel: None,
                progress: None,
                network: None,
            },
        )
    }

    fn output(&self, args: &[&str], execution: Execution<'_>) -> Result<Vec<u8>> {
        self.output_with_failure(args, execution, command_failure)
    }

    fn output_with_failure(
        &self,
        args: &[&str],
        execution: Execution<'_>,
        on_failure: impl FnOnce(Vec<u8>, ExitStatus, &[u8]) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.collect(
            args,
            execution,
            |stdout| {
                let (bytes, truncated) = read_bounded(stdout, 32 * 1024 * 1024)?;
                Ok((bytes, truncated, false))
            },
            on_failure,
        )
    }

    pub fn scan_records(
        &self,
        args: &[&str],
        mut visit: impl FnMut(&[u8]) -> bool + Send,
    ) -> Result<()> {
        self.collect(
            args,
            Execution {
                input: None,
                env: &[],
                read_only: true,
                accepted: &[0],
                cancel: None,
                progress: None,
                network: None,
            },
            move |stdout| {
                let mut reader = BufReader::new(stdout);
                let mut record = Vec::new();
                loop {
                    record.clear();
                    for _ in 0..6 {
                        if reader
                            .by_ref()
                            .take(8 * 1024 * 1024)
                            .read_until(0, &mut record)?
                            == 0
                        {
                            return Ok(((), false, false));
                        }
                        if record.last() != Some(&0) {
                            // Drain oversized input so Git can exit and report a controlled error.
                            std::io::copy(&mut reader, &mut std::io::sink())?;
                            return Ok(((), true, false));
                        }
                    }
                    if !visit(&record) {
                        return Ok(((), false, true));
                    }
                }
            },
            |(), status, stderr| Err(failure_message(status, stderr, &[])),
        )
    }

    fn command(&self, args: &[&str], env: &[(&str, String)], read_only: bool, piped_input: bool) -> Command {
        let mut command = Command::new(executable());
        command
            .current_dir(&self.cwd)
            .args([
                "--no-pager",
                "--literal-pathspecs",
                "-c",
                "color.ui=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("GIT_OPTIONAL_LOCKS", if read_only { "0" } else { "1" })
            .env("LC_ALL", "C")
            .stdin(if piped_input { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in [
            "GIT_DIR",
            "GIT_COMMON_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_NAMESPACE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_PREFIX",
        ] {
            command.env_remove(key);
        }
        if let Some(index) = &self.index {
            command.env("GIT_INDEX_FILE", index);
        }
        command.envs(env.iter().map(|(key, value)| (key, value)));
        if !network_enabled() {
            command
                .env("GIT_NO_LAZY_FETCH", "1")
                .env("GIT_ALLOW_PROTOCOL", "file")
                .env("GIT_LFS_SKIP_SMUDGE", "1");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        command
    }

    /// Starts one Git process that answers requests line by line, such as
    /// `cat-file --batch` or `hash-object --stdin-paths`, instead of one process per object.
    pub(crate) fn session(&self, args: &[&str], read_only: bool) -> Result<Session> {
        let mut child = self.command(args, &[], read_only, true).spawn().map_err(spawn_failure)?;
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let stderr = child.stderr.take().unwrap();
        let errors = thread::spawn(move || read_bounded(stderr, STDERR_LIMIT as u64).map(|(bytes, _)| bytes).unwrap_or_default());
        Ok(Session { child, stdin, stdout, errors: Some(errors) })
    }

    fn collect<T: Send>(
        &self,
        args: &[&str],
        execution: Execution<'_>,
        read: impl FnOnce(ChildStdout) -> std::io::Result<(T, bool, bool)> + Send,
        on_failure: impl FnOnce(T, ExitStatus, &[u8]) -> Result<T>,
    ) -> Result<T> {
        let Execution {
            input,
            env,
            read_only,
            accepted,
            cancel,
            progress,
            network,
        } = execution;
        if network.is_some_and(|ticket| !network_active(ticket)) {
            return Err(NETWORK_DISABLED.into());
        }
        let mut command = self.command(args, env, read_only, input.is_some());
        let mut child = command.spawn().map_err(spawn_failure)?;

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let mut stdin = child.stdin.take();
        thread::scope(|scope| {
            let output = scope.spawn(move || read(stdout));
            let errors = scope.spawn(move || match progress {
                Some(report) => progress::read_stderr(stderr, report),
                None => read_bounded(stderr, STDERR_LIMIT as u64).map(|(bytes, _)| bytes),
            });
            let writer = scope.spawn(move || {
                if let (Some(pipe), Some(input)) = (stdin.as_mut(), input) {
                    let _ = pipe.write_all(input);
                }
            });
            let started = Instant::now();
            let timeout = Duration::from_secs(if cancel.is_some() { 900 } else { 120 });
            let mut stopped = None;
            let status = loop {
                if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                    break status;
                }
                let offline = network.is_some_and(|ticket| !network_active(ticket));
                if offline || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
                    || started.elapsed() > timeout
                {
                    stopped = Some(if offline {
                        "通信設定の変更により Git 操作を中断しました"
                    } else if started.elapsed() > timeout {
                        "Git 操作がタイムアウトしました"
                    } else {
                        "Git 操作をキャンセルしました"
                    });
                    stop_child(&mut child);
                    break child.wait().map_err(|error| error.to_string())?;
                }
                thread::sleep(Duration::from_millis(5));
            };
            let (stdout, truncated, stopped_early) =
                output.join().unwrap().map_err(|error| error.to_string())?;
            let stderr = errors.join().unwrap().map_err(|error| error.to_string())?;
            writer.join().unwrap();
            if let Some(message) = stopped {
                return Err(message.into());
            }
            if !stopped_early && !status.code().is_some_and(|code| accepted.contains(&code)) {
                return on_failure(stdout, status, &stderr);
            }
            if truncated {
                return Err("Git の出力が大きすぎます\n対象を絞ってください".into());
            }
            Ok(stdout)
        })
    }
}

fn spawn_failure(error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "Git が見つかりません\nmacOS は xcode-select --install、Windows は Git for Windows をインストールしてください".into(),
        _ => format!("Git を起動できませんでした\n{error}"),
    }
}

/// A Git process kept open for many small requests. Dropping it stops the process.
pub(crate) struct Session {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<ChildStdout>,
    errors: Option<thread::JoinHandle<Vec<u8>>>,
}

impl Session {
    fn failure(&mut self, error: impl std::fmt::Display) -> String {
        self.stdin.take();
        stop_child(&mut self.child);
        let _ = self.child.wait();
        let stderr = self.errors.take().and_then(|errors| errors.join().ok()).unwrap_or_default();
        let details = decode(&stderr);
        let details = details.trim();
        if details.is_empty() {
            format!("Git 操作に失敗しました\n{error}")
        } else {
            format!("Git 操作に失敗しました\n{details}")
        }
    }

    pub(crate) fn send(&mut self, request: &[u8]) -> Result<()> {
        let result = match self.stdin.as_mut() {
            Some(stdin) => stdin.write_all(request).and_then(|()| stdin.flush()),
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        };
        result.map_err(|error| self.failure(error))
    }

    /// Reads one response line without its line ending.
    pub(crate) fn line(&mut self) -> Result<String> {
        let mut line = Vec::new();
        match self.stdout.read_until(b'\n', &mut line) {
            Ok(0) => Err(self.failure("Git の応答が途中で終了しました")),
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                Ok(decode(&line))
            }
            Err(error) => Err(self.failure(error)),
        }
    }

    pub(crate) fn bytes(&mut self, length: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![0; length];
        self.stdout.read_exact(&mut bytes).map_err(|error| self.failure(error))?;
        Ok(bytes)
    }

    /// Closes the request stream and checks that Git exited successfully.
    pub(crate) fn finish(mut self) -> Result<()> {
        self.stdin.take();
        let status = self.child.wait().map_err(|error| error.to_string())?;
        let stderr = self.errors.take().and_then(|errors| errors.join().ok()).unwrap_or_default();
        if status.success() { Ok(()) } else { Err(failure_message(status, &stderr, &[])) }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.errors.is_some() {
            self.stdin.take();
            stop_child(&mut self.child);
            let _ = self.child.wait();
        }
    }
}

fn command_failure(output: Vec<u8>, status: ExitStatus, stderr: &[u8]) -> Result<Vec<u8>> {
    Err(failure_message(status, stderr, &output))
}

fn failure_message(status: ExitStatus, stderr: &[u8], stdout: &[u8]) -> String {
    let details = decode(stderr);
    let details = details.trim();
    if details.is_empty() {
        format!("Git 操作に失敗しました（{status}）\n{}", decode(stdout).trim())
    } else {
        format!("Git 操作に失敗しました\n{details}")
    }
}

fn read_bounded(mut reader: impl Read, limit: u64) -> std::io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    reader.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > limit as usize;
    if truncated {
        std::io::copy(&mut reader, &mut std::io::sink())?;
        bytes.truncate(limit as usize);
    }
    Ok((bytes, truncated))
}

pub fn stop_child(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .status();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(0x08000000)
            .output();
    }
    let _ = child.kill();
}

fn executable() -> OsString {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    }
    if cfg!(windows) {
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(key) {
                dirs.push(PathBuf::from(base).join("Git").join("cmd"));
            }
        }
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(base).join("Programs").join("Git").join("cmd"));
        }
    }
    dirs.into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
        .map(PathBuf::into_os_string)
        .unwrap_or_else(|| OsStr::new(name).into())
}

pub fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn pathname(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| "UTF-8 で表せないフォルダ名です".into())
}
