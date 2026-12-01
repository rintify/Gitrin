use gitrin_core::git::{network_active, stop_child, Result, NETWORK_DISABLED};
use std::{
    io::{self, Read, Write},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[cfg(target_os = "macos")]
pub fn mac_open(
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    paths: &[&std::path::Path],
) -> Result<()> {
    let output = Command::new("/usr/bin/open")
        .args(args)
        .args(paths)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

pub fn read_output(mut stream: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    stream.by_ref().take(limit + 1).read_to_end(&mut output)?;
    io::copy(&mut stream, &mut io::sink())?;
    if output.len() as u64 > limit {
        return Err(io::Error::other("コマンドの出力が大きすぎます"));
    }
    Ok(output)
}

pub fn run(
    mut command: Command,
    label: &str,
    input: Option<&[u8]>,
    ticket: u64,
    cancelled: impl Fn() -> bool,
    timeout: Duration,
    limit: u64,
) -> Result<Output> {
    let stop_reason = || {
        if !network_active(ticket) {
            Some(NETWORK_DISABLED)
        } else if cancelled() {
            Some("処理を中断しました")
        } else {
            None
        }
    };
    if let Some(reason) = stop_reason() {
        return Err(reason.into());
    }
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{label} を起動できませんでした\n{error}"))?;
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            if let (Some(pipe), Some(bytes)) = (stdin.as_mut(), input) {
                pipe.write_all(bytes)?;
            }
            Ok::<_, io::Error>(())
        });
        let output = scope.spawn(move || read_output(stdout, limit));
        let errors = scope.spawn(move || read_output(stderr, 256 * 1024));
        let started = Instant::now();
        let status = loop {
            let reason = stop_reason()
                .or_else(|| (started.elapsed() >= timeout).then_some("処理がタイムアウトしました"));
            if let Some(reason) = reason {
                stop_child(&mut child);
                let _ = child.wait();
                return Err(reason.into());
            }
            match child.try_wait() {
                Ok(Some(status))
                    if writer.is_finished() && output.is_finished() && errors.is_finished() =>
                {
                    break status
                }
                Ok(_) => thread::sleep(Duration::from_millis(25)),
                Err(error) => {
                    stop_child(&mut child);
                    let _ = child.wait();
                    return Err(error.to_string());
                }
            }
        };
        let written = writer.join().unwrap();
        if status.success() {
            written.map_err(|error| error.to_string())?;
        }
        Ok(Output {
            status,
            stdout: output.join().unwrap().map_err(|error| error.to_string())?,
            stderr: errors.join().unwrap().map_err(|error| error.to_string())?,
        })
    })
}
