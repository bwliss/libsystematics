// SPDX-License-Identifier: MIT
//! Real process execution and child lifecycle helpers.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use atomical::Deadline;
use super::CommandRunner;
use crate::ServiceError;

/// Maximum stdout accepted from a local helper command.
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Default timeout for local helper commands.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(750);

/// Real process runner. Never invokes a shell; arguments are passed directly.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessRunner {
    timeout: Duration,
}

impl ProcessRunner {
    pub fn new() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl CommandRunner for ProcessRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, ServiceError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        apply_pdeathsig(&mut command);
        let mut child = command
            .spawn()
            .map_err(|err| ServiceError::Unavailable(format!("{program}: {err}")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ServiceError::Unavailable(format!("{program}: no stdout")))?;
        let reader = atomical::io_pool().submit_result(move || {
            let mut bytes = Vec::new();
            let _ = stdout.take(MAX_OUTPUT_BYTES as u64).read_to_end(&mut bytes);
            bytes
        });
        let deadline = Deadline::after(self.timeout);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let bytes = reader.recv().unwrap_or_default();
                    if !status.success() {
                        atomical::log_diag!("systematics: {program} exited with {status}");
                        return Err(ServiceError::Unavailable(format!(
                            "{program}: exited with {status}"
                        )));
                    }
                    return String::from_utf8(bytes).map_err(|_| {
                        ServiceError::InvalidOutput(format!("{program}: non-UTF-8 output"))
                    });
                }
                Ok(None) if !deadline.expired() => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.recv();
                    atomical::log_warn_i!("systematics: {program} timed out");
                    return Err(ServiceError::Unavailable(format!("{program}: timed out")));
                }
            }
        }
    }
}

/// Best-effort Linux parent-death signal so children do not outlive the shell
/// when systemd stops it with `KillMode=process` (no SIGTERM to the cgroup).
#[cfg(target_os = "linux")]
pub fn apply_pdeathsig(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    let parent_pid = std::process::id() as i32;
    // SAFETY: only async-signal-safe libc calls (prctl/getppid/_exit) run in
    // the forked child before exec.
    unsafe {
        command.pre_exec(move || {
            extern "C" {
                fn prctl(option: i32, ...) -> i32;
                fn getppid() -> i32;
                fn _exit(code: i32) -> !;
            }
            const PR_SET_PDEATHSIG: i32 = 1;
            const SIGTERM: i32 = 15;
            if prctl(PR_SET_PDEATHSIG, SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if getppid() != parent_pid {
                _exit(0);
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub fn apply_pdeathsig(_command: &mut Command) {}

/// Sends a signal to a child, ignoring invalid pids.
#[cfg(unix)]
pub fn signal_process(pid: u32, signal: i32) {
    if pid == 0 || pid > i32::MAX as u32 {
        return;
    }
    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    unsafe {
        let _ = kill(pid as i32, signal);
    }
}

#[cfg(not(unix))]
pub fn signal_process(_pid: u32, _signal: i32) {}

/// Politely asks a child to exit, then reaps it (and escalates to SIGKILL).
pub fn terminate_child(child: &mut Child) {
    #[cfg(unix)]
    signal_process(child.id(), 15);
    let deadline = Deadline::after(Duration::from_millis(300));
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if !deadline.expired() => std::thread::sleep(Duration::from_millis(10)),
            _ => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Spawns a detached helper with null stdio and reaps it on `atomical::io_pool()`.
/// Both `fork`/`exec` and waiting happen off the caller's thread so UI/render
/// callers never pay process-creation latency.
pub fn spawn_detached(program: &str, args: &[&str]) -> bool {
    if program.is_empty() {
        return false;
    }
    let program = program.to_owned();
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    atomical::io_pool().submit(move || {
        let mut command = Command::new(&program);
        command
            .args(&args)
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apply_pdeathsig(&mut command);
        match command.spawn() {
            Ok(mut child) => {
                let _ = child.wait();
            }
            Err(err) => {
                atomical::log_diag!("systematics: detached spawn `{program}` failed: {err}");
            }
        }
    });
    true
}
