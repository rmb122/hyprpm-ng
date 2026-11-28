use std::{
    io::Read,
    os::unix::process::{CommandExt, ExitStatusExt},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use nix::{
    sys::signal::{Signal, killpg},
    unistd::Pid,
};

pub struct Runner {
    cancelled: Arc<AtomicBool>,
}

pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

impl Runner {
    pub fn new() -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
            signal_hook::flag::register(signal, cancelled.clone())?;
        }
        Ok(Self { cancelled })
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.cancelled.load(Ordering::Relaxed),
            "Operation interrupted"
        );
        Ok(())
    }

    pub fn execute(&self, command: &mut Command, capture: bool, label: &str) -> Result<Output> {
        self.check()?;
        command.process_group(0).stderr(Stdio::inherit());
        command.stdout(if capture {
            Stdio::piped()
        } else {
            Stdio::inherit()
        });
        let mut foreground = crate::terminal::Foreground::prepare(command)
            .context("Cannot prepare the foreground terminal")?;
        let mut child = command
            .spawn()
            .with_context(|| format!("Cannot start {label}"))?;
        let pid = Pid::from_raw(child.id() as i32);
        let reader = child.stdout.take().map(|mut stdout| {
            thread::spawn(move || {
                let mut data = Vec::new();
                stdout.read_to_end(&mut data).map(|_| data)
            })
        });
        let mut interrupted = None;
        let status = loop {
            if self.cancelled.load(Ordering::Relaxed) && interrupted.is_none() {
                let _ = killpg(pid, Signal::SIGTERM);
                interrupted = Some(Instant::now());
            }
            if interrupted.is_some_and(|at| at.elapsed() >= Duration::from_millis(500)) {
                let _ = killpg(pid, Signal::SIGKILL);
                break child.wait()?;
            }
            if let Some(status) = child.try_wait()? {
                if matches!(
                    status.signal(),
                    Some(signal_hook::consts::SIGINT | signal_hook::consts::SIGTERM)
                ) {
                    self.cancelled.store(true, Ordering::Relaxed);
                    let _ = killpg(pid, Signal::SIGKILL);
                }
                if interrupted.is_some() {
                    let _ = killpg(pid, Signal::SIGKILL);
                }
                break status;
            }
            thread::sleep(Duration::from_millis(20));
        };
        if let Some(terminal) = &mut foreground {
            terminal
                .restore()
                .context("Cannot restore the foreground terminal")?;
        }
        let stdout = match reader {
            Some(reader) => reader
                .join()
                .map_err(|_| anyhow::anyhow!("Output reader panicked"))??,
            None => Vec::new(),
        };
        self.check()?;
        Ok(Output { status, stdout })
    }

    pub fn output(&self, command: &mut Command, label: &str) -> Result<String> {
        let output = self.execute(command, true, label)?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stdout);
            if detail.trim().is_empty() {
                bail!("{label} failed ({})", output.status);
            }
            bail!("{label} failed ({}): {}", output.status, detail.trim());
        }
        String::from_utf8(output.stdout)
            .with_context(|| format!("{label} returned non-UTF-8 output"))
    }

    pub fn run(&self, command: &mut Command, label: &str) -> Result<()> {
        let output = self.execute(command, false, label)?;
        ensure!(
            output.status.success(),
            "{label} failed ({})",
            output.status
        );
        Ok(())
    }
}
