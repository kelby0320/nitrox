//! A child is started as the shell starts a stage: spawned by path, with a copy of its parent's
//! namespace (`TODO(std-narrower-namespace)`), and its arguments, environment, streams and terminal
//! in a setup message. Its end is the `ChildExited` the runtime thread keeps by its pid
//! (`pal::children`), which its handle's stat says. A native child writes the typed stream into
//! the bytes stream it inherits (`TODO(std-native-child-streams)`).

use libkern::Rights;
use libkern::abi::{EXIT_CRASHED, EXIT_KILLED, EXIT_NORMAL};
use libos::{Channel, Deadline, Handle, Namespace, NsReadOnly, Only, Ref, Spawn, block_on};
use libstream::setup::{
    StageStreams, bootstrap_arg0, environment_record, open_pipe, send_stage_setup, stage_setup_fits,
};
use libstream::wire::WireError;

use super::env::{CommandEnv, CommandEnvs, CommandResolvedEnvs};
pub use crate::ffi::OsString as EnvKey;
use crate::ffi::{OsStr, OsString};
use crate::num::NonZero;
use crate::path::Path;
use crate::process::StdioPipes;
use crate::sys::fs::File;
use crate::sys::pal::children;
use crate::sys::pal::names::{absolute, error, root};
use crate::sys::pal::start::{INHERITED, SENT_ENV, SHOWN};
use crate::{fmt, io};

pub struct Command {
    program: OsString,
    args: Vec<OsString>,
    env: CommandEnv,
    cwd: Option<OsString>,
    stdin: Option<Stdio>,
    stdout: Option<Stdio>,
    stderr: Option<Stdio>,
}

#[derive(Debug)]
pub enum Stdio {
    Inherit,
    Null,
    MakePipe,
    ParentStdout,
    ParentStderr,
    /// A pipe of the parent's own, which the child is handed a second end of.
    Pipe(ChildPipe),
    #[allow(dead_code, reason = "held for `Debug`: a file is no child's stream")]
    InheritFile(File),
}

/// Which of the three a stream is, as `start::INHERITED` holds them.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    In = 0,
    Out = 1,
    Err = 2,
}

fn utf8(s: &OsStr) -> io::Result<&str> {
    s.to_str().ok_or(io::const_error!(io::ErrorKind::InvalidInput, "a child's name, argument or variable is UTF-8"))
}

impl Command {
    pub fn new(program: &OsStr) -> Command {
        Command {
            program: program.to_owned(),
            args: vec![program.to_owned()],
            env: Default::default(),
            cwd: None,
            stdin: None,
            stdout: None,
            stderr: None,
        }
    }

    pub fn arg(&mut self, arg: &OsStr) {
        self.args.push(arg.to_owned());
    }

    pub fn env_mut(&mut self) -> &mut CommandEnv {
        &mut self.env
    }

    pub fn cwd(&mut self, dir: &OsStr) {
        self.cwd = Some(dir.to_owned());
    }

    pub fn stdin(&mut self, stdin: Stdio) {
        self.stdin = Some(stdin);
    }

    pub fn stdout(&mut self, stdout: Stdio) {
        self.stdout = Some(stdout);
    }

    pub fn stderr(&mut self, stderr: Stdio) {
        self.stderr = Some(stderr);
    }

    pub fn get_program(&self) -> &OsStr {
        &self.program
    }

    pub fn get_args(&self) -> CommandArgs<'_> {
        let mut iter = self.args.iter();
        iter.next();
        CommandArgs { iter }
    }

    pub fn get_envs(&self) -> CommandEnvs<'_> {
        self.env.iter()
    }

    pub fn get_env_clear(&self) -> bool {
        self.env.does_clear()
    }

    pub fn get_resolved_envs(&self) -> CommandResolvedEnvs {
        CommandResolvedEnvs::new(self.env.capture())
    }

    pub fn get_current_dir(&self) -> Option<&Path> {
        self.cwd.as_ref().map(|cs| Path::new(cs))
    }

    /// Start the child, its setup message checked first and sent once it runs; its end is kept from
    /// the start.
    pub fn spawn(&mut self, default: Stdio, needs_stdin: bool) -> io::Result<(Process, StdioPipes)> {
        let ns = root()?;
        let vars = self.environment()?;
        let argv = self.args.iter().map(|a| utf8(a)).collect::<io::Result<Vec<&str>>>()?;
        let kept = |name: &str| !self.env.does_clear() && !self.env.iter().any(|(k, v)| k == name && v.is_none());
        let env = environment_record(&vars, SENT_ENV.get().unwrap_or(&Default::default()), kept);
        let copy = ns.copy().map_err(error)?;
        let mut spawn = self.image(ns, &vars)?;
        let (setup, theirs) = open_pipe(4).map_err(|_| io::const_error!(io::ErrorKind::OutOfMemory, "no channel"))?;
        spawn.namespace(&copy).arg0(bootstrap_arg0(true));
        spawn.grant(theirs, Rights::from_bits(u64::MAX)).map_err(|_| io::Error::other("no room to grant"))?;

        let stdin = match &self.stdin {
            Some(stdin) => stdin,
            None if needs_stdin => &default,
            None => &Stdio::Null,
        };
        let (in_end, ours_in) = ends(stdin, Role::In)?;
        let (out_end, ours_out) = ends(self.stdout.as_ref().unwrap_or(&default), Role::Out)?;
        let (err_end, ours_err) = ends(self.stderr.as_ref().unwrap_or(&default), Role::Err)?;
        let shown = matches!(self.stdout.as_ref().unwrap_or(&default), Stdio::Inherit | Stdio::ParentStdout)
            && SHOWN.load(crate::sync::atomic::Ordering::Relaxed);
        let reads_terminal = matches!(stdin, Stdio::Inherit) && in_end.is_none();
        let streams = StageStreams { stdin: in_end, stdout: out_end, stderr: err_end, shown };
        stage_setup_fits(&streams, reads_terminal, &argv, &env).map_err(|e| match e {
            WireError::SetupTooLarge => io::const_error!(io::ErrorKind::ArgumentListTooLong, "more than a setup holds"),
            _ => io::Error::other("a setup that does not encode"),
        })?;
        let terminal = if reads_terminal { crate::sys::stdio::terminal_for_a_child() } else { None };

        children::reserve();
        let child = spawn.spawn().map_err(|refused| {
            children::unreserve();
            error(refused.error)
        })?;
        // One whose pid cannot be read keeps its entry reserved, for its end to take.
        let pid = child.pid().map_err(|e| {
            let _ = child.terminate();
            error(e)
        })?;
        children::started(pid, child);
        let process = Process { pid, end: None };
        send_stage_setup(&setup, streams, terminal, &argv, &env, Deadline::NEVER)
            .map_err(|_| io::Error::other("the child took no setup"))?;
        Ok((process, StdioPipes { stdin: ours_in, stdout: ours_out, stderr: ours_err }))
    }

    /// The child's environment as strings. Its `PWD`, its working directory, is the one asked for,
    /// else the one set for it, else ours, as a cleared environment leaves a child where its parent
    /// is.
    fn environment(&self) -> io::Result<Vec<(String, String)>> {
        let mut vars = Vec::new();
        for (name, value) in self.env.capture() {
            vars.push((utf8(&name)?.to_owned(), utf8(&value)?.to_owned()));
        }
        let dir = match &self.cwd {
            Some(dir) => Some(absolute(Path::new(dir))?),
            None if vars.iter().any(|(name, _)| name == "PWD") => None,
            None => ours("PWD"),
        };
        if let Some(dir) = dir {
            vars.retain(|(name, _)| name != "PWD");
            vars.push(("PWD".to_owned(), dir));
        }
        Ok(vars)
    }

    /// The program: by its path if it names one, else the first of its name in the directories of
    /// the child's `PATH`, or ours if it has none.
    fn image<'a>(&self, ns: Ref<'a, Namespace, NsReadOnly>, vars: &[(String, String)]) -> io::Result<Spawn<'a>> {
        let program = utf8(&self.program)?;
        if program.contains('/') {
            return block_on(Spawn::path(ns, &absolute(Path::new(program))?)).map_err(error);
        }
        let theirs = vars.iter().find(|(name, _)| name == "PATH").map(|(_, value)| value.clone());
        let path = theirs.or_else(|| ours("PATH")).unwrap_or_default();
        let mut why = io::const_error!(io::ErrorKind::NotFound, "no such program in PATH");
        for dir in path.split(':').filter(|dir| !dir.is_empty()) {
            let at = absolute(&Path::new(dir).join(program))?;
            match block_on(Spawn::path(ns, &at)) {
                Ok(spawn) => return Ok(spawn),
                Err(e) if e.code() == libkern::KError::NotFound => {}
                Err(e) => why = error(e),
            }
        }
        Err(why)
    }
}

/// A variable of ours, as a string.
fn ours(name: &str) -> Option<String> {
    crate::sys::env::getenv(OsStr::new(name)).and_then(|v| v.into_string().ok())
}

/// The end of a stream a child is handed, and the parent's own if it keeps one.
fn ends(stdio: &Stdio, role: Role) -> io::Result<(Option<Handle<Channel, Only>>, Option<ChildPipe>)> {
    let inherited = |role: Role| match INHERITED.get().map(|all| &all[role as usize]) {
        Some(Ok(Some(held))) => held.duplicate(Rights::from_bits(u64::MAX)).map(Some).map_err(error),
        Some(Err(e)) => Err(error(*e)),
        _ => Ok(None),
    };
    Ok(match stdio {
        Stdio::Inherit => (inherited(role)?, None),
        Stdio::Null => (None, None),
        Stdio::MakePipe => {
            let (ours, theirs) = Handle::<Channel, Only>::pair(8).map_err(error)?;
            (Some(theirs), Some(ChildPipe::new(ours)))
        }
        Stdio::ParentStdout => (inherited(Role::Out)?, None),
        Stdio::ParentStderr => (inherited(Role::Err)?, None),
        Stdio::Pipe(pipe) => (Some(pipe.try_clone()?.into_endpoint()), None),
        Stdio::InheritFile(_) => {
            return Err(io::const_error!(io::ErrorKind::Unsupported, "a file as a child's stream"));
        }
    })
}

impl From<ChildPipe> for Stdio {
    fn from(pipe: ChildPipe) -> Stdio {
        Stdio::Pipe(pipe)
    }
}

impl From<io::Stdout> for Stdio {
    fn from(_: io::Stdout) -> Stdio {
        Stdio::ParentStdout
    }
}

impl From<io::Stderr> for Stdio {
    fn from(_: io::Stderr) -> Stdio {
        Stdio::ParentStderr
    }
}

impl From<File> for Stdio {
    fn from(file: File) -> Stdio {
        Stdio::InheritFile(file)
    }
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Command");
        debug.field("program", &self.program).field("args", &self.args);
        if !self.env.is_unchanged() {
            debug.field("env", &self.env);
        }
        if self.cwd.is_some() {
            debug.field("cwd", &self.cwd);
        }
        debug.finish()
    }
}

/// How a child ended: `ExitKind`'s discriminant, and its exit code or what crashed it.
#[derive(PartialEq, Eq, Clone, Copy, Debug, Default)]
pub struct ExitStatus {
    kind: u32,
    code: i32,
}

impl ExitStatus {
    pub fn exit_ok(&self) -> Result<(), ExitStatusError> {
        if self.code() == Some(0) { Ok(()) } else { Err(ExitStatusError(*self)) }
    }

    /// Its exit code if it exited; one that crashed or was killed has none.
    pub fn code(&self) -> Option<i32> {
        (self.kind == EXIT_NORMAL).then_some(self.code)
    }
}

impl fmt::Display for ExitStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            EXIT_NORMAL => write!(f, "exit status: {}", self.code),
            EXIT_CRASHED => write!(f, "crashed: {:#x}", self.code),
            EXIT_KILLED => write!(f, "killed: {}", self.code),
            kind => write!(f, "ended as {kind}: {}", self.code),
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub struct ExitStatusError(ExitStatus);

impl Into<ExitStatus> for ExitStatusError {
    fn into(self) -> ExitStatus {
        self.0
    }
}

impl ExitStatusError {
    pub fn code(self) -> Option<NonZero<i32>> {
        self.0.code().and_then(NonZero::new)
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub struct ExitCode(u8);

impl ExitCode {
    pub const SUCCESS: ExitCode = ExitCode(0);
    pub const FAILURE: ExitCode = ExitCode(1);

    pub fn as_i32(&self) -> i32 {
        self.0 as i32
    }
}

impl From<u8> for ExitCode {
    fn from(code: u8) -> Self {
        Self(code)
    }
}

pub struct Process {
    pid: u32,
    /// Its end, once taken.
    end: Option<ExitStatus>,
}

impl Process {
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// Asks the child to stop, as the shell does: no process is stopped from outside, and one that
    /// ignores the request runs on.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.end.is_some() {
            return Ok(());
        }
        children::stop(self.pid).map_err(error)
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        let end = *self.end.get_or_insert_with(|| status(children::wait(self.pid)));
        Ok(end)
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.end.is_none() {
            self.end = children::take(self.pid).map(status);
        }
        Ok(self.end)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.end.is_none() {
            children::abandon(self.pid);
        }
    }
}

fn status((kind, code): children::End) -> ExitStatus {
    ExitStatus { kind, code }
}

pub struct CommandArgs<'a> {
    iter: crate::slice::Iter<'a, OsString>,
}

impl<'a> Iterator for CommandArgs<'a> {
    type Item = &'a OsStr;
    fn next(&mut self) -> Option<&'a OsStr> {
        self.iter.next().map(|os| &**os)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.iter.size_hint()
    }
}

impl<'a> ExactSizeIterator for CommandArgs<'a> {
    fn len(&self) -> usize {
        self.iter.len()
    }
    fn is_empty(&self) -> bool {
        self.iter.is_empty()
    }
}

impl<'a> fmt::Debug for CommandArgs<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter.clone()).finish()
    }
}

pub type ChildPipe = crate::sys::pipe::Pipe;

pub fn read_output(out: ChildPipe, stdout: &mut Vec<u8>, err: ChildPipe, stderr: &mut Vec<u8>) -> io::Result<()> {
    crate::sys::pipe::read_both(out, stdout, err, stderr)
}

/// From `/proc/self/status`, read once; `0` in a namespace that binds none.
pub fn getpid() -> u32 {
    static PID: crate::sync::OnceLock<u32> = crate::sync::OnceLock::new();
    *PID.get_or_init(|| {
        let text = crate::fs::read_to_string("/proc/self/status").unwrap_or_default();
        text.lines()
            .find_map(|l| l.strip_prefix("pid="))
            .and_then(|p| p.trim_end_matches('\0').parse().ok())
            .unwrap_or(0)
    })
}
