//! Keep echo disabled across the prompt and both reads. rpassword itself
//! prints the prompt before switching the terminal to raw mode.
use std::io;

#[cfg(unix)]
pub(super) fn hidden<T>(read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    use std::{fs::File, mem::MaybeUninit, os::fd::AsRawFd};

    struct Restore {
        tty: File,
        original: libc::termios,
        signals: libc::sigset_t,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            // rpassword raises SIGINT on Ctrl-C. Deliver it after restoring
            // the terminal, including on an error or unwind.
            unsafe {
                libc::tcsetattr(self.tty.as_raw_fd(), libc::TCSANOW, &self.original);
                libc::pthread_sigmask(libc::SIG_SETMASK, &self.signals, std::ptr::null_mut());
            }
        }
    }

    let tty = File::open("/dev/tty")?;
    let fd = tty.as_raw_fd();
    // SAFETY: the file stays open until Restore drops. Read the OS outputs
    // only after successful calls, on this same synchronous CLI thread.
    let _restore = unsafe {
        let mut mode = MaybeUninit::uninit();
        if libc::tcgetattr(fd, mode.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let original = mode.assume_init();
        let mut mask = MaybeUninit::uninit();
        let mut previous = MaybeUninit::uninit();
        if libc::sigemptyset(mask.as_mut_ptr()) != 0
            || libc::sigaddset(mask.as_mut_ptr(), libc::SIGINT) != 0
        {
            return Err(io::Error::last_os_error());
        }
        let rc = libc::pthread_sigmask(libc::SIG_BLOCK, mask.as_ptr(), previous.as_mut_ptr());
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        let restore = Restore {
            tty,
            original,
            signals: previous.assume_init(),
        };
        let mut hidden = original;
        hidden.c_lflag &= !(libc::ECHO | libc::ECHONL);
        if libc::tcsetattr(fd, libc::TCSANOW, &hidden) != 0 {
            return Err(io::Error::last_os_error());
        }
        restore
    };
    read()
}

#[cfg(not(unix))]
pub(super) fn hidden<T>(read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    read()
}
