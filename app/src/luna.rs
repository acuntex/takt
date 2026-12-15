//! One Luna call through `luna-send-pub`, started and polled without ever blocking the screen.
//!
//! The app cannot link the Luna bus itself, so it runs the TV's own command line tool: the tool
//! leaves as soon as its input reaches end-of-file, so the pipe is held open until the reply is in.
//! The Homebrew Channel's service answers one JSON line with `returnValue`.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub const EXEC_URI: &str = "luna://org.webosbrew.hbchannel.service/exec";
pub const REBOOT_URI: &str = "luna://org.webosbrew.hbchannel.service/reboot";
const SEND: &str = "/usr/bin/luna-send-pub";
const SETUP_SCRIPT: &str =
    "/media/developer/apps/usr/palm/services/com.github.acuntex.takt.service/setup.sh";

/// What the service answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Done,
    Failed,
}

/// A call in flight. `poll` never blocks: `None` until the reply is in.
pub trait Call {
    fn poll(&mut self) -> Option<Reply>;
}

/// Starts calls; `None` when the call could not be started at all.
pub trait Spawn {
    fn spawn(&mut self, uri: &str, payload: &str) -> Option<Box<dyn Call>>;
}

/// The payload that runs the packaged setup script as root through the Channel's exec service.
pub fn setup_payload() -> String {
    serde_json::json!({ "command": format!("/bin/sh {SETUP_SCRIPT}") }).to_string()
}

/// `returnValue: true` is done; an error reply, a missing field or garbage is a failure.
pub fn parse(reply: &str) -> Reply {
    match serde_json::from_str::<serde_json::Value>(reply) {
        Ok(v) if v["returnValue"] == true => Reply::Done,
        _ => Reply::Failed,
    }
}

/// The real thing: `luna-send-pub -n 1 <uri> <payload>`, input held open, the first line of its
/// output read on a thread.
pub struct Real;

impl Spawn for Real {
    fn spawn(&mut self, uri: &str, payload: &str) -> Option<Box<dyn Call>> {
        let mut child = Command::new(SEND)
            .args(["-n", "1", uri, payload])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        Some(Box::new(Running { child, rx }))
    }
}

struct Running {
    child: Child,
    rx: Receiver<String>,
}

impl Call for Running {
    fn poll(&mut self) -> Option<Reply> {
        match self.rx.try_recv() {
            Ok(line) => Some(parse(&line)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Reply::Failed),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The stdin pipe closes with the child; kill so a call nobody waits for does not linger.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_return_value_true_as_done() {
        assert_eq!(parse(r#"{"returnValue":true}"#), Reply::Done);
        assert_eq!(
            parse(r#"{"returnValue":true,"stdoutString":"","stderrString":""}"#),
            Reply::Done
        );
    }

    #[test]
    fn parse_reads_an_error_or_garbage_as_failed() {
        assert_eq!(
            parse(r#"{"returnValue":false,"errorText":"Command failed: /bin/sh -c x\n"}"#),
            Reply::Failed
        );
        assert_eq!(parse("not json"), Reply::Failed);
        assert_eq!(parse(""), Reply::Failed);
        assert_eq!(parse(r#"{"errorText":"no return value"}"#), Reply::Failed);
    }

    #[test]
    fn setup_payload_runs_the_packaged_script_with_sh() {
        let payload: serde_json::Value = serde_json::from_str(&setup_payload()).unwrap();
        assert_eq!(
            payload["command"],
            "/bin/sh /media/developer/apps/usr/palm/services/com.github.acuntex.takt.service/setup.sh"
        );
    }

    #[test]
    fn the_uris_name_the_homebrew_channel_service() {
        assert_eq!(EXEC_URI, "luna://org.webosbrew.hbchannel.service/exec");
        assert_eq!(REBOOT_URI, "luna://org.webosbrew.hbchannel.service/reboot");
    }
}
