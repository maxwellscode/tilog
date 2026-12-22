//! The real binary in a pseudo-terminal, read back as a screen: what the end-to-end tests
//! (`tests/e2e.rs`) and the benchmark (`benches/speed.rs`) run tilog with.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Rows and columns of the screen the tests use.
pub const SCREEN: (u16, u16) = (24, 100);
/// Long enough for a slow CI machine; a passing test is done well before.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// A folder of its own for one test, removed when the test ends.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tilog-e2e-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A shell script that writes its process id to `pid`, prints a line and then stays quiet:
    /// like `tail -F` on a log that nobody writes to.
    pub fn quiet_command(&self) -> (PathBuf, PathBuf) {
        let (script, pid) = (self.path("quiet.sh"), self.path("quiet.pid"));
        let text = format!(
            "#!/bin/sh\necho $$ > '{}'\necho quiet-command-started\nexec sleep 300\n",
            pid.display()
        );
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, pid)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `binary` with a configuration and state of its own, in the folder of `scratch`.
pub fn tilog(binary: &str, scratch: &Scratch) -> Command {
    let mut command = Command::new(binary);
    command
        .current_dir(&scratch.0)
        .env("XDG_CONFIG_HOME", scratch.path("config"))
        .env("XDG_STATE_HOME", scratch.path("state"))
        .env("TERM", "xterm-256color")
        .env_remove("NO_COLOR");
    command
}

/// tilog running in a pseudo-terminal.
pub struct Tilog {
    pub child: Child,
    /// The child has been waited for already: its process id may belong to another one by now.
    pub reaped: bool,
    master: File,
    screen: Arc<Mutex<vt100::Parser>>,
    /// Everything tilog wrote, to check the escape codes that give the terminal back.
    raw: Arc<Mutex<Vec<u8>>>,
}

impl Tilog {
    pub fn start(scratch: &Scratch, args: &[&str]) -> Self {
        Self::start_with(scratch, args, &[])
    }

    pub fn start_with(scratch: &Scratch, args: &[&str], env: &[(&str, &str)]) -> Self {
        let mut command = tilog(env!("CARGO_BIN_EXE_tilog"), scratch);
        command.args(args).envs(env.iter().copied());
        Self::launch(command, SCREEN, None)
    }

    /// Runs `command` in a pseudo-terminal of `size` rows and columns. `stdin` is a pipe to read
    /// a log from; without one it is the terminal, too.
    pub fn launch(mut command: Command, size: (u16, u16), stdin: Option<Stdio>) -> Self {
        let (master, slave) = open_pty(size);
        let slave_copy = |fd: &OwnedFd| Stdio::from(fd.try_clone().unwrap());
        command
            .stdin(stdin.unwrap_or_else(|| slave_copy(&slave)))
            .stdout(slave_copy(&slave))
            .stderr(slave_copy(&slave));
        // SAFETY: `setsid` and `ioctl` are async-signal-safe. The child leads a session of its
        // own and takes the pty (its stdout by now) as its terminal, like a login shell would.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                libc::ioctl(1, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        drop(command);
        drop(slave);

        // vt100 takes sizes as `NonZero`: a screen of zero rows or columns can't be built.
        let cells = |n: u16| n.try_into().expect("the screen is not empty");
        let screen = vt100::Parser::new(cells(size.0), cells(size.1), 0);
        let screen = Arc::new(Mutex::new(screen));
        let raw = Arc::new(Mutex::new(Vec::new()));
        let mut reader = master.try_clone().unwrap();
        let (screen_in, raw_in) = (screen.clone(), raw.clone());
        thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            // Ends with an error (EIO on Linux) once tilog and its terminal are gone.
            while let Ok(n @ 1..) = reader.read(&mut buffer) {
                screen_in.lock().unwrap().process(&buffer[..n]);
                raw_in.lock().unwrap().extend_from_slice(&buffer[..n]);
            }
        });
        Self {
            child,
            reaped: false,
            master,
            screen,
            raw,
        }
    }

    pub fn screen(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    /// Waits until the screen shows `text`, and fails with the screen if it never does.
    pub fn wait_for(&self, text: &str) {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            if self.screen().contains(text) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("never saw {text:?} on the screen:\n{}", self.screen());
    }

    pub fn press(&mut self, keys: &str) {
        self.master.write_all(keys.as_bytes()).unwrap();
        self.master.flush().unwrap();
    }

    /// Like `press`, and gives tilog a moment to take them in.
    pub fn keys(&mut self, keys: &str) {
        self.press(keys);
        // Separate writes must not arrive as one: `Esc` then `/` would read as Alt+/.
        thread::sleep(Duration::from_millis(100));
    }

    /// A `:` command, typed and entered.
    pub fn command(&mut self, text: &str) {
        self.keys(":");
        self.keys(text);
        self.keys("\r");
    }

    pub fn signal(&self, signal: i32) {
        // SAFETY: `kill` takes two plain integers.
        unsafe {
            libc::kill(self.child.id() as i32, signal);
        }
    }

    pub fn wait_exit(&mut self) -> ExitStatus {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("tilog did not end:\n{}", self.screen());
    }

    pub fn raw_output(&self) -> String {
        String::from_utf8_lossy(&self.raw.lock().unwrap()).into_owned()
    }
}

impl Drop for Tilog {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn open_pty((rows, cols): (u16, u16)) -> (File, OwnedFd) {
    let (mut master, mut slave) = (0, 0);
    let mut size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `openpty` writes two descriptors into the integers it is given and reads the
    // size; it does not keep the pointers.
    let done = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut size,
        )
    };
    assert_eq!(done, 0, "openpty: {}", std::io::Error::last_os_error());
    // SAFETY: both descriptors were just opened and are owned by nothing else.
    unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
}
