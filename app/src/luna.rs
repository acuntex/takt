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
pub struct Real {
    program: String,
}

impl Real {
    pub fn new() -> Self {
        Self::running(SEND)
    }

    /// Runs `program` in place of `luna-send-pub`; the tests use a script.
    fn running(program: &str) -> Self {
        Real {
            program: program.to_owned(),
        }
    }
}

impl Spawn for Real {
    fn spawn(&mut self, uri: &str, payload: &str) -> Option<Box<dyn Call>> {
        let mut child = Command::new(&self.program)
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

    /// A stand-in for `luna-send-pub`: a script in a temp directory.
    fn script(name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("takt-luna-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("send.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Writes a script and starts it as one step. Tests run on parallel threads, and a fork that
    /// happens while another thread still holds a script's write handle makes that script's exec
    /// fail with "text file busy"; the lock keeps write and spawn apart from the other tests'.
    fn start(name: &str, body: &str, uri: &str) -> Option<Box<dyn Call>> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let send = script(name, body);
        Real::running(&send).spawn(uri, "{}")
    }

    /// Polls until the call answers, up to five seconds.
    fn answer(call: &mut dyn Call) -> Option<Reply> {
        for _ in 0..500 {
            if let Some(reply) = call.poll() {
                return Some(reply);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }

    #[test]
    fn a_started_call_is_polled_until_its_reply_is_in() {
        let body = "sleep 0.5; echo '{\"returnValue\":true}'; cat >/dev/null";
        let mut call = start("done", body, EXEC_URI).expect("the script starts");
        assert_eq!(call.poll(), None, "no reply yet: poll does not wait");
        assert_eq!(answer(call.as_mut()), Some(Reply::Done));

        let body = "echo '{\"returnValue\":false}'; cat >/dev/null";
        let mut call = start("failed", body, EXEC_URI).unwrap();
        assert_eq!(answer(call.as_mut()), Some(Reply::Failed));
    }

    #[test]
    fn the_call_gets_the_uri_and_the_payload() {
        let body = "[ \"$1 $2 $3 $4\" = \"-n 1 luna://x/y {}\" ] && echo '{\"returnValue\":true}'; cat >/dev/null";
        let mut call = start("args", body, "luna://x/y").unwrap();
        assert_eq!(answer(call.as_mut()), Some(Reply::Done));
    }

    #[test]
    fn a_program_that_cannot_start_gives_no_call() {
        assert!(Real::running("/nonexistent/luna-send-pub")
            .spawn(EXEC_URI, "{}")
            .is_none());
    }

    #[test]
    fn a_program_that_leaves_without_a_reply_has_failed() {
        let mut call = start("silent", "exit 0", EXEC_URI).unwrap();
        assert_eq!(answer(call.as_mut()), Some(Reply::Failed));
    }

    #[test]
    fn dropping_a_call_ends_its_process() {
        let pid_file = std::env::temp_dir().join(format!("takt-luna-pid-{}", std::process::id()));
        let _ = std::fs::remove_file(&pid_file);
        let body = format!("echo $$ > {}; exec sleep 30", pid_file.display());
        let call = start("hang", &body, EXEC_URI).unwrap();
        let mut pid = None;
        for _ in 0..500 {
            if let Ok(text) = std::fs::read_to_string(&pid_file) {
                if let Ok(p) = text.trim().parse::<u32>() {
                    pid = Some(p);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let pid = pid.expect("the script wrote its pid");
        assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());
        drop(call);
        assert!(
            !std::path::Path::new(&format!("/proc/{pid}")).exists(),
            "the process is gone once the call is dropped"
        );
        let _ = std::fs::remove_file(&pid_file);
    }
}
