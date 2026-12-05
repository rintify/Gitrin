use super::STDERR_LIMIT;
use std::io::{self, Read};

pub type ProgressReporter<'a> = &'a (dyn Fn(u8) + Sync);

/// Reads Git's stderr, reports progress percentages and keeps the other lines as diagnostics.
/// `active` runs whenever Git writes, so a caller can tell a slow command from a stalled one.
pub(super) fn read_stderr(
    mut stderr: impl Read,
    report: Option<ProgressReporter<'_>>,
    active: &dyn Fn(),
) -> io::Result<Vec<u8>> {
    let mut diagnostics = Vec::new();
    let mut record = Vec::new();
    let mut last_progress = None;
    let mut buffer = [0; 8192];

    let mut finish_record = |record: &mut Vec<u8>| {
        if let Some(progress) = percentage(record) {
            if last_progress != Some(progress) {
                last_progress = Some(progress);
                if let Some(report) = report {
                    report(progress);
                }
            }
        } else {
            append_bounded(&mut diagnostics, record);
        }
        record.clear();
    };
    loop {
        let len = stderr.read(&mut buffer)?;
        if len == 0 {
            break;
        }
        active();
        // Git updates progress in place with CR and terminates the final update with LF.
        for part in buffer[..len].split_inclusive(|byte| matches!(byte, b'\r' | b'\n')) {
            append_bounded(&mut record, part);
            if matches!(part.last(), Some(b'\r' | b'\n')) {
                finish_record(&mut record);
            }
        }
    }
    finish_record(&mut record);
    Ok(diagnostics)
}

fn append_bounded(destination: &mut Vec<u8>, bytes: &[u8]) {
    destination.extend_from_slice(&bytes[..bytes.len().min(STDERR_LIMIT - destination.len())]);
}

fn percentage(record: &[u8]) -> Option<u8> {
    let mut fields = record
        .strip_prefix(b"remote: ")
        .unwrap_or(record)
        .splitn(2, |byte| *byte == b':');
    let phase = fields.next()?;
    if !matches!(
        phase,
        b"Counting objects"
            | b"Compressing objects"
            | b"Receiving objects"
            | b"Unpacking objects"
            | b"Writing objects"
            | b"Resolving deltas"
            | b"Updating files"
    ) {
        return None;
    }
    let mut count = fields.next()?.splitn(2, |byte| *byte == b'%');
    let percent: u8 = std::str::from_utf8(count.next()?.trim_ascii())
        .ok()?
        .parse()
        .ok()?;
    (percent <= 100 && count.next()?.starts_with(b" (")).then_some(percent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn streams_git_updates_and_keeps_diagnostics() {
        let stderr = (&b"remote: Counting objects:  20"[..]).chain(&b"% (1/5)\rremote: Counting objects:  20% (1/5)\rremote: Counting objects: 100% (5/5), done.\nReceiving objects:  40% (2/5)\rfatal: connection closed"[..]);
        let updates = Mutex::new(Vec::new());
        let diagnostics =
            read_stderr(stderr, Some(&|percent| updates.lock().unwrap().push(percent)), &|| {}).unwrap();

        assert_eq!(*updates.lock().unwrap(), [20, 100, 40]);
        assert_eq!(diagnostics, b"fatal: connection closed");
    }
}
