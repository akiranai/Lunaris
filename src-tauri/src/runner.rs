use std::io;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;

pub struct Output {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// What `Runner::run_with` gives the command beyond its arguments.
pub struct RunOpts<'a> {
    /// Written to the command's standard input exactly as given, then the pipe is closed; empty: `/dev/null`.
    pub stdin: &'a [u8],
    pub cwd: Option<&'a std::path::Path>,
    pub env: &'a [(&'a str, &'a str)],
    /// Start the command with an empty environment: only `env` is handed over.
    pub clear_env: bool,
    pub timeout: std::time::Duration,
    /// Set from another thread to stop the command early.
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
    /// The most bytes kept of each stream (`DEFAULT_MAX_OUTPUT` unless a caller needs more). A command that writes
    /// more is stopped there and the call returns a `Capped` error holding what was kept (see `capped_output`).
    pub max_output: u64,
}

/// What `run_with` keeps of each stream unless the caller asks for more: 4 MB.
pub const DEFAULT_MAX_OUTPUT: u64 = 4 * 1024 * 1024;

/// The error `run_with` returns when a command wrote more than `RunOpts::max_output`: the command was stopped there,
/// and what was kept up to the limit is inside. Read it back with `capped_output`.
pub struct Capped(pub Output);

impl std::fmt::Debug for Capped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Capped({} bytes kept)", self.0.stdout.len())
    }
}

impl std::fmt::Display for Capped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the command wrote more than Lunaris keeps, so it was stopped there")
    }
}

impl std::error::Error for Capped {}

/// The output kept before the cap, when `e` is the `Capped` error of `run_with`; any other error is handed back.
pub fn capped_output(e: io::Error) -> Result<Output, io::Error> {
    if e.get_ref().is_some_and(|i| i.is::<Capped>()) {
        let inner = e.into_inner().expect("checked above");
        return Ok(inner.downcast::<Capped>().expect("checked above").0);
    }
    Err(e)
}

/// Programs that run something else with more rights. `run_with` never starts them.
const ELEVATORS: [&str; 4] = ["pkexec", "sudo", "doas", "su"];

/// What `execvp` would accept on a PATH search: a regular file (after links) that this process may execute
/// (`access(X_OK)`, which applies the owner/group/other class that fits us, as exec does).
fn is_executable_file(p: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    // SAFETY: plain syscall on a NUL-terminated path that lives for the call.
    let may_run = unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0;
    may_run && std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

fn is_elevator_name(p: &std::path::Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| ELEVATORS.contains(&n))
}

/// Refuses, before anything is started, a program named pkexec/sudo/doas/su, a path (or link) that leads to one,
/// and any program file that is set-user-id or set-group-id (the way such programs gain rights).
fn refuse_elevation(argv: &[String], env: &[(&str, &str)], cwd: Option<&std::path::Path>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let prog = argv.first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty command"))?;
    let p = std::path::Path::new(prog);
    let mut found = Vec::new();
    if prog.contains('/') {
        found.push(p.to_path_buf());
        if let (true, Some(c)) = (p.is_relative(), cwd) {
            found.push(c.join(p));
        }
    } else {
        // The PATH the child will search: the one given for this call, else ours.
        let path = env.iter().rev().find(|(k, _)| *k == "PATH").map(|(_, v)| std::ffi::OsString::from(v)).or_else(|| std::env::var_os("PATH"));
        if let Some(path) = path {
            found.extend(std::env::split_paths(&path).map(|d| d.join(p)).filter(|c| is_executable_file(c)).take(1));
        }
    }
    let elevating = |c: &std::path::PathBuf| {
        is_elevator_name(c)
            || c.canonicalize().is_ok_and(|r| is_elevator_name(&r))
            || std::fs::metadata(c).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o6000 != 0)
    };
    if is_elevator_name(p) || found.iter().any(elevating) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Lunaris never starts an elevated program this way"));
    }
    Ok(())
}

pub trait Runner: Send + Sync {
    fn run(&self, argv: &[String]) -> io::Result<Output>;
    /// Like `run`, with extra environment variables set for that one command.
    /// A runner that cannot set them just runs the command.
    fn run_env(&self, argv: &[String], _env: &[(&str, &str)]) -> io::Result<Output> {
        self.run(argv)
    }
    /// For read-only measuring commands whose output or error text is parsed
    /// (`journalctl`, `coredumpctl`, `pacman -Q`, `paccache -d`, ...): run with
    /// `LC_ALL=C` so the wording does not depend on the owner's language.
    /// Never use it for programs that show a window or play a sound, or for pkexec.
    fn run_c_locale(&self, argv: &[String]) -> io::Result<Output> {
        self.run_env(argv, &[("LC_ALL", "C")])
    }
    /// For the elevated (`pkexec`) commands: run and wait, but give the command
    /// stdout and stderr files in `dir` instead of pipes, so that nothing it
    /// writes can ever fail because our end of a pipe went away (the app being
    /// closed while it works). The files are read back and removed afterwards.
    /// A runner that cannot do this just runs the command.
    fn run_to_files(&self, argv: &[String], _dir: &std::path::Path) -> io::Result<Output> {
        self.run(argv)
    }
    /// The same as `run_to_files`, keeping up to `keep` bytes of each stream
    /// (the default keeps what `run_to_files` keeps). Output that fills `keep`
    /// exactly may have been cut.
    fn run_to_files_keep(&self, argv: &[String], dir: &std::path::Path, _keep: u64) -> io::Result<Output> {
        self.run_to_files(argv, dir)
    }
    /// Like `run`, but a command that has not finished within `timeout` is stopped (it is a child this call started)
    /// and `ErrorKind::TimedOut` is returned; at most 4 MB of each stream is kept (a command that writes more is
    /// stopped there and a `Capped` error is returned, see `run_with`). For short read-only queries.
    fn run_timeout(&self, argv: &[String], _timeout: std::time::Duration) -> io::Result<Output> {
        self.run(argv)
    }
    /// `run_c_locale` with the time limit of `run_timeout`.
    fn run_c_timeout(&self, argv: &[String], timeout: std::time::Duration) -> io::Result<Output> {
        self.run_with(argv, &RunOpts { stdin: &[], cwd: None, env: &[("LC_ALL", "C")], clear_env: false, timeout, cancel: None, max_output: DEFAULT_MAX_OUTPUT })
    }
    /// Runs a command with `opts.stdin` on its standard input, in `opts.cwd`, with `opts.env` added.
    /// Stopped with its process group on timeout (TimedOut) or cancel (Interrupted).
    /// At most `opts.max_output` bytes are kept of each stream. A command that writes more is stopped there (with its
    /// group) and the call returns an error holding what was kept (`capped_output` reads it back); it is never cut
    /// silently. (Before, the closed pipe ended such a command with a broken pipe and the call looked like a failure.)
    /// argv[0] whose file name is pkexec/sudo/doas/su → PermissionDenied, nothing started.
    /// `clear_env`: the command gets only `opts.env`. When the command ends, whatever it left in its process group is
    /// ended too (the group is signalled while the exited child still holds its id, so it is never another group).
    /// Default: Unsupported when stdin is non-empty, cwd, cancel or clear_env is set; else run_env (input is never dropped).
    fn run_with(&self, argv: &[String], opts: &RunOpts) -> io::Result<Output> {
        refuse_elevation(argv, opts.env, opts.cwd)?;
        if !opts.stdin.is_empty() || opts.cwd.is_some() || opts.cancel.is_some() || opts.clear_env {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "this runner cannot give input, a folder or a cancel"));
        }
        self.run_env(argv, opts.env)
    }
    /// Starts a program and returns at once (a file manager, an opener). It is
    /// given no input and no output, runs in its own process group, and is
    /// reaped by a helper thread. Only for programs that never ask for a password.
    fn spawn_detached(&self, argv: &[String]) -> io::Result<()> {
        self.run(argv).map(|_| ())
    }
    /// Starts the command and hands back its stdout and a way to learn its exit status.
    fn stream(&self, argv: &[String]) -> io::Result<StreamHandle>;
}

/// Reaps a streamed command and returns its exit status. Waiting never
/// signals the process: a command that is still running is waited for.
pub struct StreamWait(Box<dyn FnOnce() -> i32 + Send>);

impl StreamWait {
    pub fn new(f: impl FnOnce() -> i32 + Send + 'static) -> StreamWait {
        StreamWait(Box::new(f))
    }

    /// Blocks until the command has ended (call from a background thread).
    pub fn wait(self) -> i32 {
        (self.0)()
    }
}

pub struct StreamHandle {
    pub reader: Box<dyn Read + Send>,
    pub wait: StreamWait,
}

/// The folder for elevated-command output: private to the owner (0700), also if it already existed wider.
fn make_private_dir(dir: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    if std::fs::metadata(dir)?.permissions().mode() & 0o777 != 0o700 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// `run-<digits>-<digits>.out` or `.err`, exactly.
fn is_run_file(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("run-") else { return false };
    let Some(stem) = rest.strip_suffix(".out").or_else(|| rest.strip_suffix(".err")) else { return false };
    let mut parts = stem.split('-');
    let digits = |p: Option<&str>| p.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
    digits(parts.next()) && digits(parts.next()) && parts.next().is_none()
}

/// Start-up tidy: leftovers of an interrupted elevated command, older than a day.
/// Only plain files with exactly those names, in `dir` itself; never recursive, never through a link.
pub fn clean_old_run_files(dir: &std::path::Path, now: std::time::SystemTime) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Some(name) = e.file_name().to_str().map(String::from) else { continue };
        if !is_run_file(&name) {
            continue;
        }
        let Ok(md) = std::fs::symlink_metadata(e.path()) else { continue };
        let old = md.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age > std::time::Duration::from_secs(86_400));
        if md.is_file() && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Whether the child has ended, without reaping it (`waitid` with `WNOWAIT`): its pid stays its own until `wait`.
fn exited_unreaped(child: &std::process::Child) -> io::Result<bool> {
    // SAFETY: zeroed siginfo is a valid out-parameter; waitid only looks at this call's own child.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::waitid(libc::P_PID, child.id() as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: si_pid is set (or left 0) by waitid for WEXITED.
    Ok(unsafe { info.si_pid() } != 0)
}

fn command(argv: &[String]) -> io::Result<Command> {
    let (prog, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty command"))?;
    let mut c = Command::new(prog);
    c.args(args);
    Ok(c)
}

/// Stops whatever is left in a finished command's process group (a helper that kept the output open).
/// The group is signalled only if it still has a member right now: a process that left the group (setsid) can be what
/// holds a pipe open, and then the group may be empty and its id free for reuse. Checking just before narrows that to
/// the instant between the two calls.
fn stop_group_only(pid: u32) {
    let pgid = -(pid as libc::pid_t);
    // SAFETY: plain syscalls; signal 0 only checks that the group this module created still has a member.
    unsafe {
        if libc::kill(pgid, 0) == 0 {
            libc::kill(pgid, libc::SIGKILL);
        }
    }
}

pub struct RealRunner;

impl Runner for RealRunner {
    fn run(&self, argv: &[String]) -> io::Result<Output> {
        self.run_env(argv, &[])
    }

    fn run_env(&self, argv: &[String], env: &[(&str, &str)]) -> io::Result<Output> {
        let o = command(argv)?.envs(env.iter().copied()).stdin(Stdio::null()).output()?;
        Ok(Output {
            status: o.status.code().unwrap_or(-1),
            stdout: o.stdout,
            stderr: o.stderr,
        })
    }

    fn run_timeout(&self, argv: &[String], timeout: std::time::Duration) -> io::Result<Output> {
        self.run_with(argv, &RunOpts { stdin: &[], cwd: None, env: &[], clear_env: false, timeout, cancel: None, max_output: DEFAULT_MAX_OUTPUT })
    }

    fn run_with(&self, argv: &[String], opts: &RunOpts) -> io::Result<Output> {
        use std::io::Write;
        use std::os::unix::process::CommandExt;
        use std::sync::atomic::Ordering;
        let cap = opts.max_output;
        refuse_elevation(argv, opts.env, opts.cwd)?;
        let cancelled = || opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst));
        if cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "the command was cancelled"));
        }
        let mut cmd = command(argv)?;
        if opts.clear_env {
            cmd.env_clear();
        }
        cmd.envs(opts.env.iter().copied())
            .stdin(if opts.stdin.is_empty() { Stdio::null() } else { Stdio::piped() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Its own process group, so that anything it starts can be stopped with it.
            .process_group(0);
        if let Some(dir) = opts.cwd {
            cmd.current_dir(dir);
        }
        let mut child = cmd.spawn()?;
        let stop = |child: &mut std::process::Child| {
            // SAFETY: plain syscall on the process group of the child this call started.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = child.kill();
            let _ = child.wait();
        };
        // The input is written by its own thread, which closes the pipe when done. A child that never reads it
        // only blocks that thread; when the child ends (or is stopped) the write fails (EPIPE) and the thread ends.
        let writer = child.stdin.take().map(|mut sin| {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let data = opts.stdin.to_vec();
            std::thread::spawn(move || {
                let _ = sin.write_all(&data);
                drop(sin);
                let _ = tx.send(());
            });
            rx
        });
        // The readers fill a shared buffer as the output arrives, so what was read is kept even when the end never comes.
        // A reader that gets more than `cap` keeps what fits, raises `over` and stops reading.
        type Buf = std::sync::Arc<std::sync::Mutex<Vec<u8>>>;
        let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = |s: Option<Box<dyn Read + Send>>| {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let buf: Buf = Default::default();
            let b2 = buf.clone();
            let over = over.clone();
            std::thread::spawn(move || {
                if let Some(mut s) = s {
                    let mut chunk = [0u8; 8192];
                    while let Ok(n) = s.read(&mut chunk) {
                        let mut g = b2.lock().unwrap_or_else(|e| e.into_inner());
                        if n == 0 {
                            break;
                        }
                        let room = cap.saturating_sub(g.len() as u64) as usize;
                        g.extend_from_slice(&chunk[..n.min(room)]);
                        if n > room {
                            over.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                }
                let _ = tx.send(());
            });
            (rx, buf)
        };
        let r_out = reader(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let r_err = reader(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let start = std::time::Instant::now();
        let status = loop {
            match exited_unreaped(&child) {
                Ok(true) => {
                    // The child has ended but is not reaped yet, so its pid (the group's id) cannot have been given to
                    // anyone else: end what it left in its group (hook helpers, background jobs), then reap it.
                    // SAFETY: plain syscall on the process group this call created, whose leader is still unreaped.
                    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                    break child.wait()?;
                }
                Ok(false) if cancelled() => {
                    stop(&mut child);
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "the command was cancelled"));
                }
                Ok(false) if over.load(Ordering::SeqCst) => {
                    // It wrote more than is kept: stop it now (its group too) rather than let a closed pipe end it.
                    stop(&mut child);
                    break child.wait()?;
                }
                Ok(false) if start.elapsed() >= opts.timeout => {
                    stop(&mut child);
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "the command took too long"));
                }
                Ok(false) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(e) => {
                    stop(&mut child);
                    return Err(e);
                }
            }
        };
        // Something the command left running may still hold its output (or input) open: wait a moment, no longer
        // (one deadline for all three helper threads, so at most about a second past the child's end).
        // When a helper thread did not finish, the group is signalled only if it still has a member (see
        // `stop_group_only`): the holder may also be a process that left the group.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let done = |rx: &std::sync::mpsc::Receiver<()>| rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())).is_ok();
        let (out_done, err_done) = (done(&r_out.0), done(&r_err.0));
        let in_done = writer.as_ref().is_none_or(done);
        if !out_done || !err_done || !in_done {
            stop_group_only(child.id());
        }
        let got = |r: &(std::sync::mpsc::Receiver<()>, Buf)| std::mem::take(&mut *r.1.lock().unwrap_or_else(|e| e.into_inner()));
        let out = Output { status: status.code().unwrap_or(-1), stdout: got(&r_out), stderr: got(&r_err) };
        if over.load(Ordering::SeqCst) {
            return Err(io::Error::other(Capped(out)));
        }
        Ok(out)
    }

    fn run_to_files(&self, argv: &[String], dir: &std::path::Path) -> io::Result<Output> {
        self.run_to_files_keep(argv, dir, 256 * 1024)
    }

    fn run_to_files_keep(&self, argv: &[String], dir: &std::path::Path, keep: u64) -> io::Result<Output> {
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        make_private_dir(dir)?;
        let stem = format!("run-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let (out_path, err_path) = (dir.join(format!("{stem}.out")), dir.join(format!("{stem}.err")));
        let make = |p: &std::path::Path| std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p);
        let result = (|| {
            let (out, err) = (make(&out_path)?, make(&err_path)?);
            let status = command(argv)?.stdin(Stdio::null()).stdout(out).stderr(err).status()?;
            let read = |p: &std::path::Path| -> io::Result<Vec<u8>> {
                let mut v = Vec::new();
                std::fs::File::open(p)?.take(keep).read_to_end(&mut v)?;
                Ok(v)
            };
            Ok(Output { status: status.code().unwrap_or(-1), stdout: read(&out_path)?, stderr: read(&err_path)? })
        })();
        let _ = std::fs::remove_file(&out_path);
        let _ = std::fs::remove_file(&err_path);
        result
    }

    fn spawn_detached(&self, argv: &[String]) -> io::Result<()> {
        use std::os::unix::process::CommandExt;
        let mut child = command(argv)?.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// Dropping the reader only closes our end of the pipe; the process is
    /// never killed (it ends by itself, and `wait` reaps it).
    fn stream(&self, argv: &[String]) -> io::Result<StreamHandle> {
        let mut child = command(argv)?
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let out = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        Ok(StreamHandle {
            reader: Box::new(out),
            wait: StreamWait::new(move || child.wait().ok().and_then(|s| s.code()).unwrap_or(-1)),
        })
    }
}

type Reply = (Vec<String>, Vec<u8>, Vec<u8>, i32);
type Input = (Vec<String>, Vec<u8>, Option<std::path::PathBuf>);
type EnvSeen = (bool, Vec<(String, String)>);

/// Test double: records every call, answers from registered argv prefixes.
#[derive(Default)]
pub struct FakeRunner {
    replies: Vec<Reply>,
    hangs: Vec<Vec<String>>,
    calls: Mutex<Vec<Vec<String>>>,
    inputs: Mutex<Vec<Input>>,
    envs: Mutex<Vec<EnvSeen>>,
}

impl FakeRunner {
    pub fn new() -> FakeRunner {
        FakeRunner::default()
    }

    /// Register a reply for every argv starting with `prefix`.
    pub fn reply(mut self, prefix: &[&str], status: i32, stdout: &[u8], stderr: &[u8]) -> Self {
        self.replies.push((
            prefix.iter().map(|s| s.to_string()).collect(),
            stdout.to_vec(),
            stderr.to_vec(),
            status,
        ));
        self
    }

    /// `run_with` on an argv starting with `prefix` waits (5 ms steps) until cancelled (Interrupted) or timed out (TimedOut).
    pub fn hang(mut self, prefix: &[&str]) -> Self {
        self.hangs.push(prefix.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }

    /// Per `run_with` call: argv, the bytes given on standard input, the working folder.
    pub fn inputs(&self) -> Vec<(Vec<String>, Vec<u8>, Option<std::path::PathBuf>)> {
        self.inputs.lock().unwrap().clone()
    }

    /// Per `run_with` call: whether the environment was cleared, and the variables handed over.
    pub fn envs(&self) -> Vec<(bool, Vec<(String, String)>)> {
        self.envs.lock().unwrap().clone()
    }

    fn lookup(&self, argv: &[String]) -> io::Result<(i32, Vec<u8>, Vec<u8>)> {
        self.calls.lock().unwrap().push(argv.to_vec());
        if journalctl_refuses(argv) {
            return Ok((1, Vec::new(), b"Please specify only one of --since=, --cursor=, --cursor-file=, and --after-cursor=.\n".to_vec()));
        }
        self.replies
            .iter()
            .filter(|(p, ..)| argv.starts_with(p))
            .max_by_key(|(p, ..)| p.len())
            .map(|(_, out, err, st)| (*st, out.clone(), err.clone()))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no fake reply"))
    }
}

/// The real `journalctl` takes a time or a place to start from, never both.
pub fn journalctl_refuses(argv: &[String]) -> bool {
    argv.first().is_some_and(|a| a == "journalctl") && argv.iter().filter(|a| ["--since", "--cursor", "--cursor-file", "--after-cursor"].contains(&a.split('=').next().unwrap_or_default())).count() > 1
}

impl Runner for FakeRunner {
    fn run(&self, argv: &[String]) -> io::Result<Output> {
        let (status, stdout, stderr) = self.lookup(argv)?;
        Ok(Output { status, stdout, stderr })
    }

    fn stream(&self, argv: &[String]) -> io::Result<StreamHandle> {
        let (status, stdout, _) = self.lookup(argv)?;
        Ok(StreamHandle { reader: Box::new(io::Cursor::new(stdout)), wait: StreamWait::new(move || status) })
    }

    fn run_with(&self, argv: &[String], opts: &RunOpts) -> io::Result<Output> {
        use std::sync::atomic::Ordering;
        refuse_elevation(argv, opts.env, opts.cwd)?;
        // Like the real runner: an already-set cancel starts (and records) nothing.
        if opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "the command was cancelled"));
        }
        self.inputs.lock().unwrap().push((argv.to_vec(), opts.stdin.to_vec(), opts.cwd.map(|p| p.to_path_buf())));
        self.envs.lock().unwrap().push((opts.clear_env, opts.env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()));
        if self.hangs.iter().any(|p| argv.starts_with(p)) {
            self.calls.lock().unwrap().push(argv.to_vec());
            let start = std::time::Instant::now();
            loop {
                if opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "the command was cancelled"));
                }
                if start.elapsed() >= opts.timeout {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "the command took too long"));
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let (status, mut stdout, mut stderr) = self.lookup(argv)?;
        // Like the real runner: more than `max_output` comes back as a `Capped` error holding what fits.
        let max = opts.max_output as usize;
        if stdout.len() > max || stderr.len() > max {
            stdout.truncate(max);
            stderr.truncate(max);
            return Err(io::Error::other(Capped(Output { status: -1, stdout, stderr })));
        }
        Ok(Output { status, stdout, stderr })
    }
}

/// Test double: every command hangs until its time limit, and one without a limit fails the test.
#[cfg(test)]
pub struct Stuck;

#[cfg(test)]
impl Runner for Stuck {
    fn run(&self, argv: &[String]) -> io::Result<Output> {
        panic!("{argv:?} has no time limit");
    }

    fn stream(&self, argv: &[String]) -> io::Result<StreamHandle> {
        panic!("{argv:?} has no time limit");
    }

    fn run_with(&self, argv: &[String], opts: &RunOpts) -> io::Result<Output> {
        assert!(opts.timeout <= std::time::Duration::from_secs(60), "{argv:?}: {:?}", opts.timeout);
        Err(io::Error::new(io::ErrorKind::TimedOut, "the command took too long"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn longest_prefix_wins_and_calls_recorded() {
        let f = FakeRunner::new()
            .reply(&["pacman"], 0, b"short", b"")
            .reply(&["pacman", "-Q"], 3, b"long", b"e");
        let o = f.run(&a(&["pacman", "-Q", "x"])).unwrap();
        assert_eq!((o.status, o.stdout, o.stderr), (3, b"long".to_vec(), b"e".to_vec()));
        assert_eq!(f.run(&a(&["pacman", "-S"])).unwrap().stdout, b"short");
        assert_eq!(f.calls().len(), 2);
    }

    #[test]
    fn a_command_that_runs_too_long_is_stopped_and_a_quick_one_is_read() {
        let r = RealRunner;
        let t = std::time::Instant::now();
        let e = r.run_timeout(&a(&["sleep", "30"]), std::time::Duration::from_millis(200)).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
        let o = r.run_timeout(&a(&["echo", "hi"]), std::time::Duration::from_secs(5)).unwrap();
        assert_eq!((o.status, o.stdout), (0, b"hi\n".to_vec()));
        // A helper the command left behind holding its output open must not make the call wait.
        let t = std::time::Instant::now();
        let o = r.run_timeout(&a(&["sh", "-c", "echo done; sleep 30 &"]), std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(o.stdout, b"done\n".to_vec());
        assert!(t.elapsed() < std::time::Duration::from_secs(4), "{:?}", t.elapsed());
    }

    #[test]
    fn unknown_is_not_found() {
        let f = FakeRunner::new();
        assert_eq!(f.run(&a(&["nope"])).err().unwrap().kind(), io::ErrorKind::NotFound);
        assert_eq!(f.stream(&a(&["nope"])).err().unwrap().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn stream_reads_stdout() {
        let f = FakeRunner::new().reply(&["x"], 0, b"abc", b"");
        let mut s = String::new();
        let h = f.stream(&a(&["x"])).unwrap();
        let mut r = h.reader;
        r.read_to_string(&mut s).unwrap();
        assert_eq!(h.wait.wait(), 0);
        assert_eq!(s, "abc");
    }

    #[test]
    fn real_runner_runs_echo() {
        let o = RealRunner.run(&a(&["echo", "hi"])).unwrap();
        assert_eq!((o.status, o.stdout), (0, b"hi\n".to_vec()));
        let mut s = String::new();
        let h = RealRunner.stream(&a(&["echo", "yo"])).unwrap();
        let mut r = h.reader;
        r.read_to_string(&mut s).unwrap();
        assert_eq!(s, "yo\n");
        assert_eq!(h.wait.wait(), 0);
    }

    #[test]
    fn c_locale_is_set_for_that_call_only() {
        let sh = a(&["sh", "-c", "printf %s \"$LC_ALL\""]);
        assert_eq!(RealRunner.run_c_locale(&sh).unwrap().stdout, b"C");
        // a plain run leaves the variable as the parent has it
        let before = std::env::var("LC_ALL").unwrap_or_default();
        assert_eq!(RealRunner.run(&sh).unwrap().stdout, before.into_bytes());
        // the fake runner records the call like any other
        let f = FakeRunner::new().reply(&["journalctl"], 0, b"ok", b"");
        assert_eq!(f.run_c_locale(&a(&["journalctl", "-x"])).unwrap().stdout, b"ok");
        assert_eq!(f.calls(), vec![a(&["journalctl", "-x"])]);
    }

    #[test]
    fn run_to_files_keep_holds_more_than_the_usual_room() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("run");
        let big = a(&["sh", "-c", "head -c 300000 /dev/zero"]);
        assert_eq!(RealRunner.run_to_files(&big, &dir).unwrap().stdout.len(), 256 * 1024);
        assert_eq!(RealRunner.run_to_files_keep(&big, &dir, 400_000).unwrap().stdout.len(), 300_000);
    }

    #[test]
    fn run_to_files_reads_back_both_streams_and_cleans_up() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("run");
        let o = RealRunner.run_to_files(&a(&["sh", "-c", "echo out; echo err >&2; exit 3"]), &dir).unwrap();
        assert_eq!((o.status, o.stdout, o.stderr), (3, b"out\n".to_vec(), b"err\n".to_vec()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert!(RealRunner.run_to_files(&a(&["/nonexistent/tool"]), &dir).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // the fake runner just records the call
        let f = FakeRunner::new().reply(&["x"], 0, b"ok", b"");
        assert_eq!(f.run_to_files(&a(&["x"]), &dir).unwrap().stdout, b"ok");
        assert_eq!(f.calls(), vec![a(&["x"])]);
    }

    #[test]
    fn the_run_folder_is_private_even_if_it_existed_wider() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("run");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        RealRunner.run_to_files(&a(&["true"]), &dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let fresh = d.path().join("a/b");
        RealRunner.run_to_files(&a(&["true"]), &fresh).unwrap();
        assert_eq!(std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn old_run_files_are_removed_and_nothing_else() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let names = ["run-12-3.out", "run-12-3.err", "run-12-4.out", "run-x-1.out", "run-1-2-3.out", "run-1-2.txt", "notes"];
        for n in names {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        std::fs::create_dir(dir.join("run-5-6.out")).unwrap();
        std::fs::write(d.path().join("target"), b"x").unwrap();
        std::os::unix::fs::symlink(d.path().join("target"), dir.join("run-7-8.err")).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(2 * 86_400);
        clean_old_run_files(dir, std::time::SystemTime::now());
        assert!(dir.join("run-12-3.out").exists(), "younger than a day stays");
        clean_old_run_files(dir, later);
        for gone in ["run-12-3.out", "run-12-3.err", "run-12-4.out"] {
            assert!(!dir.join(gone).exists(), "{gone}");
        }
        for kept in ["run-x-1.out", "run-1-2-3.out", "run-1-2.txt", "notes", "run-5-6.out", "run-7-8.err"] {
            assert!(std::fs::symlink_metadata(dir.join(kept)).is_ok(), "{kept}");
        }
        assert!(d.path().join("target").exists());
    }

    #[test]
    fn spawn_detached_returns_before_the_program_ends() {
        let t = std::time::Instant::now();
        RealRunner.spawn_detached(&a(&["sh", "-c", "sleep 1"])).unwrap();
        assert!(t.elapsed() < std::time::Duration::from_millis(500));
        assert!(RealRunner.spawn_detached(&a(&["/nonexistent/tool"])).is_err());
        let f = FakeRunner::new().reply(&["xdg-open"], 0, b"", b"");
        f.spawn_detached(&a(&["xdg-open", "/x"])).unwrap();
        assert_eq!(f.calls(), vec![a(&["xdg-open", "/x"])]);
    }

    fn opts<'a>(stdin: &'a [u8], timeout_ms: u64) -> RunOpts<'a> {
        RunOpts { stdin, cwd: None, env: &[], clear_env: false, timeout: std::time::Duration::from_millis(timeout_ms), cancel: None, max_output: DEFAULT_MAX_OUTPUT }
    }

    #[test]
    fn a_cleared_environment_holds_only_what_is_given() {
        let o = RunOpts { env: &[("A", "1"), ("PATH", "/usr/bin:/bin")], clear_env: true, ..opts(b"", 5_000) };
        let out = RealRunner.run_with(&a(&["/usr/bin/env"]), &o).unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "A=1\nPATH=/usr/bin:/bin\n");
        // Not cleared: ours is inherited as before.
        let o = RunOpts { env: &[("A", "1")], ..opts(b"", 5_000) };
        let out = RealRunner.run_with(&a(&["/usr/bin/env"]), &o).unwrap();
        assert!(String::from_utf8(out.stdout).unwrap().lines().count() > 1);
    }

    #[test]
    fn a_stray_left_in_the_group_is_ended_when_the_child_exits() {
        // The child leaves a sleeper in its group that holds none of its pipes, then exits at once.
        let argv = a(&["sh", "-c", "sleep 30 </dev/null >/dev/null 2>&1 & echo $!"]);
        let t = std::time::Instant::now();
        let o = RealRunner.run_with(&argv, &opts(b"", 10_000)).unwrap();
        assert_eq!(o.status, 0);
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        let pid: i32 = String::from_utf8(o.stdout).unwrap().trim().parse().unwrap();
        let gone = || match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => true,
            // Reaped by whoever adopted it, or a zombie waiting to be.
            Ok(stat) => stat.rsplit(')').next().is_some_and(|rest| rest.trim_start().starts_with('Z')),
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !gone() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(gone(), "the sleeper the child left in its group still runs");
    }

    #[test]
    fn more_output_than_the_cap_is_a_visible_capped_error_with_what_was_kept() {
        // 300 KB written, 64 KB kept: the call says so and hands back the first 64 KB, quickly.
        let argv = a(&["sh", "-c", "yes 0123456789abcdef | head -c 300000"]);
        let o = RunOpts { max_output: 64 * 1024, ..opts(b"", 10_000) };
        let t = std::time::Instant::now();
        let e = RealRunner.run_with(&argv, &o).err().expect("a capped error, not a plain result");
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
        let kept = capped_output(e).expect("the error holds what was kept");
        assert_eq!(kept.stdout.len(), 64 * 1024);
        assert!(kept.stdout.starts_with(b"0123456789abcdef\n0123456789abcdef\n"));
        // Under the cap (exactly at it too): a plain result, as before.
        let o = RunOpts { max_output: 300_000, ..opts(b"", 10_000) };
        let out = RealRunner.run_with(&argv, &o).unwrap();
        assert_eq!((out.status, out.stdout.len()), (0, 300_000));
        // A child that never stops writing is stopped at the cap, not left to run to the timeout.
        let o = RunOpts { max_output: 64 * 1024, ..opts(b"", 30_000) };
        let t = std::time::Instant::now();
        let e = RealRunner.run_with(&a(&["yes"]), &o).err().unwrap();
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
        assert_eq!(capped_output(e).unwrap().stdout.len(), 64 * 1024);
        // Any other error is handed back unchanged.
        let e = capped_output(io::Error::new(io::ErrorKind::TimedOut, "slow")).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        // The test double caps the same way.
        let f = FakeRunner::new().reply(&["x"], 0, &[b'y'; 10], b"");
        let kept = capped_output(f.run_with(&a(&["x"]), &RunOpts { max_output: 4, ..opts(b"", 1_000) }).err().unwrap()).unwrap();
        assert_eq!(kept.stdout, b"yyyy");
        assert_eq!(f.run_with(&a(&["x"]), &RunOpts { max_output: 10, ..opts(b"", 1_000) }).unwrap().stdout.len(), 10);
    }

    #[test]
    fn input_reaches_the_child_byte_for_byte() {
        let piece = "plain ascii, ünïcödé, 月, \u{1f}unit sep, \0nul, \u{1f319} moon\n".as_bytes();
        let mut input = Vec::new();
        while input.len() < 1024 * 1024 {
            input.extend_from_slice(piece);
        }
        input.truncate(1024 * 1024);
        let o = RealRunner.run_with(&a(&["cat"]), &opts(&input, 10_000)).unwrap();
        assert_eq!(o.status, 0);
        assert_eq!(o.stdout.len(), input.len());
        assert!(o.stdout == input, "stdout differs from stdin");
    }

    #[test]
    fn a_child_that_never_reads_its_input_cannot_hang_the_call() {
        let big = vec![b'x'; 8 * 1024 * 1024];
        let t = std::time::Instant::now();
        let o = RealRunner.run_with(&a(&["sh", "-c", "sleep 0.2"]), &opts(&big, 10_000)).unwrap();
        assert_eq!(o.status, 0);
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
        let t = std::time::Instant::now();
        let e = RealRunner.run_with(&a(&["sleep", "30"]), &opts(&big, 300)).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn cancel_ends_the_child_and_its_group_quickly() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let d = tempfile::tempdir().unwrap();
        let pid_file = d.path().join("pid");
        let script = format!("sleep 30 & echo $! > '{}'; sleep 30", pid_file.display());
        let cancel = AtomicBool::new(false);
        let t = std::time::Instant::now();
        let e = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(200));
                cancel.store(true, Ordering::SeqCst);
            });
            let o = RunOpts { cancel: Some(&cancel), ..opts(b"", 30_000) };
            RealRunner.run_with(&a(&["sh", "-c", &script]), &o).err().unwrap()
        });
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        assert!(pid > 0);
        // The grandchild was signalled with its group; allow a moment for it to be reaped by whoever adopted it.
        let gone = (0..200).any(|_| {
            // SAFETY: signal 0 only checks whether the process exists.
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            if alive {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            !alive
        });
        assert!(gone, "grandchild {pid} still alive");
        // Cancelled while the input is still being written to a child that never reads it.
        let big = vec![b'x'; 8 * 1024 * 1024];
        let cancel = AtomicBool::new(false);
        let t = std::time::Instant::now();
        let e = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(200));
                cancel.store(true, Ordering::SeqCst);
            });
            let o = RunOpts { cancel: Some(&cancel), ..opts(&big, 30_000) };
            RealRunner.run_with(&a(&["sleep", "30"]), &o).err().unwrap()
        });
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
        // Already cancelled: nothing is started at all.
        let o = RunOpts { cancel: Some(&cancel), ..opts(b"", 30_000) };
        let marker = d.path().join("started");
        let e = RealRunner.run_with(&a(&["touch", marker.to_str().unwrap()]), &o).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(!marker.exists());
    }

    #[test]
    fn the_working_folder_and_environment_are_used() {
        let d = tempfile::tempdir().unwrap();
        let o = RunOpts { cwd: Some(d.path()), env: &[("X", "y")], ..opts(b"", 5_000) };
        let out = RealRunner.run_with(&a(&["sh", "-c", "pwd; printf %s \"$X\""]), &o).unwrap();
        let want = format!("{}\ny", d.path().canonicalize().unwrap().display());
        assert_eq!(String::from_utf8(out.stdout).unwrap(), want);
    }

    #[test]
    fn elevation_programs_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("started");
        let f = FakeRunner::new().reply(&[""], 0, b"", b"").reply(&["/usr/bin/pkexec"], 0, b"", b"");
        for prog in ["/usr/bin/pkexec", "pkexec", "sudo", "/usr/bin/sudo", "doas", "su", "/bin/su"] {
            let argv = a(&[prog, "touch", marker.to_str().unwrap()]);
            let e = RealRunner.run_with(&argv, &opts(b"x", 2_000)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{prog}");
            let e = RealRunner.run_with(&argv, &opts(b"", 2_000)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{prog}");
            let e = RealRunner.run_timeout(&argv, std::time::Duration::from_secs(2)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{prog}");
            let e = f.run_with(&argv, &opts(b"x", 2_000)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{prog}");
        }
        assert!(!marker.exists());
        assert!(f.calls().is_empty());
        assert!(f.inputs().is_empty());
        // A link with another name that leads to one of them is refused too.
        if std::path::Path::new("/usr/bin/sudo").exists() {
            let link = d.path().join("helper");
            std::os::unix::fs::symlink("/usr/bin/sudo", &link).unwrap();
            let e = RealRunner.run_with(&a(&[link.to_str().unwrap(), "true"]), &opts(b"", 2_000)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        }
        // Any set-user-id or set-group-id program file is refused, whatever its name.
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o4755, 0o2755] {
            let prog = d.path().join(format!("plain-{mode:o}"));
            std::fs::copy("/bin/sh", &prog).unwrap();
            std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(mode)).unwrap();
            let argv = a(&[prog.to_str().unwrap(), "-c", &format!("touch '{}'", marker.display())]);
            let e = RealRunner.run_with(&argv, &opts(b"", 2_000)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{mode:o}");
        }
        assert!(!marker.exists());
        // The PATH search skips a file it could not run, as execvp does: a plain-text `tool` first on PATH
        // must not hide a set-user-id `tool` later on it. 0o610 has an execute bit, but only for the group:
        // the owner (this process) cannot run it, so execvp skips it too.
        let later = d.path().join("later");
        std::fs::create_dir(&later).unwrap();
        std::fs::copy("/bin/sh", later.join("tool")).unwrap();
        std::fs::set_permissions(later.join("tool"), std::fs::Permissions::from_mode(0o4755)).unwrap();
        for mode in [0o644, 0o610] {
            let first = d.path().join(format!("first-{mode:o}"));
            std::fs::create_dir(&first).unwrap();
            std::fs::write(first.join("tool"), b"#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(first.join("tool"), std::fs::Permissions::from_mode(mode)).unwrap();
            let path = format!("{}:{}", first.display(), later.display());
            let o = RunOpts { env: &[("PATH", &path)], ..opts(b"", 2_000) };
            let e = RealRunner.run_with(&a(&["tool", "-c", &format!("touch '{}'", marker.display())]), &o).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{mode:o}");
            assert!(!marker.exists());
        }
        // Names that merely contain one of them are not refused.
        let o = RealRunner.run_with(&a(&["sh", "-c", "printf ok", "sudo"]), &opts(b"", 2_000)).unwrap();
        assert_eq!(o.stdout, b"ok");
    }

    #[test]
    fn the_default_never_drops_input() {
        struct Plain;
        impl Runner for Plain {
            fn run(&self, _: &[String]) -> io::Result<Output> {
                Ok(Output { status: 0, stdout: b"ran".to_vec(), stderr: Vec::new() })
            }
            fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
                Err(io::Error::other("no"))
            }
        }
        let argv = a(&["x"]);
        assert_eq!(Plain.run_with(&argv, &opts(b"question", 1_000)).err().unwrap().kind(), io::ErrorKind::Unsupported);
        let d = tempfile::tempdir().unwrap();
        let o = RunOpts { cwd: Some(d.path()), ..opts(b"", 1_000) };
        assert_eq!(Plain.run_with(&argv, &o).err().unwrap().kind(), io::ErrorKind::Unsupported);
        let c = std::sync::atomic::AtomicBool::new(false);
        let o = RunOpts { cancel: Some(&c), ..opts(b"", 1_000) };
        assert_eq!(Plain.run_with(&argv, &o).err().unwrap().kind(), io::ErrorKind::Unsupported);
        let o = RunOpts { clear_env: true, ..opts(b"", 1_000) };
        assert_eq!(Plain.run_with(&argv, &o).err().unwrap().kind(), io::ErrorKind::Unsupported);
        assert_eq!(Plain.run_with(&a(&["sudo", "x"]), &opts(b"", 1_000)).err().unwrap().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(Plain.run_with(&argv, &opts(b"", 1_000)).unwrap().stdout, b"ran");
    }

    #[test]
    fn the_fake_records_input_and_can_hang() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let d = tempfile::tempdir().unwrap();
        let f = FakeRunner::new().reply(&["claude"], 0, b"{}", b"").hang(&["slow"]);
        let o = RunOpts { cwd: Some(d.path()), ..opts(b"the question \0 \x1f", 1_000) };
        assert_eq!(f.run_with(&a(&["claude", "--print"]), &o).unwrap().stdout, b"{}");
        let inputs = f.inputs();
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].0, a(&["claude", "--print"]));
        assert_eq!(inputs[0].1, b"the question \0 \x1f".to_vec());
        assert_eq!(inputs[0].2.as_deref(), Some(d.path()));
        assert_eq!(f.envs(), vec![(false, Vec::new())]);
        let o = RunOpts { env: &[("HOME", "/home/maren")], clear_env: true, ..opts(b"q", 1_000) };
        f.run_with(&a(&["claude"]), &o).unwrap();
        assert_eq!(f.envs()[1], (true, vec![("HOME".to_string(), "/home/maren".to_string())]));
        let cancel = AtomicBool::new(false);
        let t = std::time::Instant::now();
        let e = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                cancel.store(true, Ordering::SeqCst);
            });
            let o = RunOpts { cancel: Some(&cancel), ..opts(b"q", 10_000) };
            f.run_with(&a(&["slow", "x"]), &o).err().unwrap()
        });
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        let t = std::time::Instant::now();
        let e = f.run_with(&a(&["slow"]), &opts(b"q", 100)).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(t.elapsed() >= std::time::Duration::from_millis(100) && t.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(f.inputs().len(), 4);
        assert_eq!(f.calls().len(), 4);
        // An already-set cancel answers Interrupted even where a reply exists, and records nothing (as the real runner starts nothing).
        let o = RunOpts { cancel: Some(&cancel), ..opts(b"q", 1_000) };
        assert_eq!(f.run_with(&a(&["claude", "--print"]), &o).err().unwrap().kind(), io::ErrorKind::Interrupted);
        assert_eq!(f.inputs().len(), 4);
        assert_eq!(f.calls().len(), 4);
    }

    #[test]
    fn dropping_the_reader_never_kills_the_child() {
        // A child that outlives the closed pipe and exits 7 on its own.
        let h = RealRunner.stream(&a(&["sh", "-c", "sleep 0.3; exit 7"])).unwrap();
        drop(h.reader);
        assert_eq!(h.wait.wait(), 7);
    }
}
