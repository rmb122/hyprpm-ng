use std::{
    fs::{File, OpenOptions},
    io,
    os::{
        fd::{AsRawFd, BorrowedFd},
        unix::process::CommandExt,
    },
    process::Command,
};

use nix::{
    sys::{
        signal::{SigSet, SigmaskHow, Signal, sigprocmask},
        termios::{SetArg, Termios, tcgetattr, tcsetattr},
    },
    unistd::{Pid, getpgrp, getpid, tcgetpgrp, tcsetpgrp},
};

pub struct Foreground {
    terminal: File,
    group: Pid,
    attributes: Termios,
    restored: bool,
}

fn without_sigttou(action: impl FnOnce() -> nix::Result<()>) -> nix::Result<()> {
    let mut block = SigSet::empty();
    block.add(Signal::SIGTTOU);
    let mut previous = SigSet::empty();
    sigprocmask(SigmaskHow::SIG_BLOCK, Some(&block), Some(&mut previous))?;
    let result = action();
    let restored = sigprocmask(SigmaskHow::SIG_SETMASK, Some(&previous), None);
    result.and(restored)
}

impl Foreground {
    pub fn prepare(command: &mut Command) -> io::Result<Option<Self>> {
        let Ok(terminal) = OpenOptions::new().read(true).write(true).open("/dev/tty") else {
            return Ok(None);
        };
        let group = tcgetpgrp(&terminal)?;
        if group != getpgrp() {
            return Ok(None);
        }
        let attributes = tcgetattr(&terminal)?;
        let fd = terminal.as_raw_fd();
        // process_group(0) runs before pre_exec. Hand over the controlling terminal
        // before exec so a credential reader cannot race into SIGTTIN/SIGTTOU.
        // The callback uses only async-signal-safe signal-mask and terminal syscalls.
        unsafe {
            command.pre_exec(move || {
                without_sigttou(|| tcsetpgrp(BorrowedFd::borrow_raw(fd), getpid()))
                    .map_err(io::Error::from)
            });
        }
        Ok(Some(Self {
            terminal,
            group,
            attributes,
            restored: false,
        }))
    }

    pub fn restore(&mut self) -> io::Result<()> {
        if !self.restored {
            without_sigttou(|| {
                tcsetpgrp(&self.terminal, self.group)?;
                tcsetattr(&self.terminal, SetArg::TCSANOW, &self.attributes)
            })?;
            self.restored = true;
        }
        Ok(())
    }
}

impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
