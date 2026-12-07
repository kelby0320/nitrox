//! `Views` (`op = 0x0Exx`) — the view broker, served at `/svc/views` and, per session, at
//! `/dev/views`. See `docs/spec/rsproto-views-ops.md`.
//!
//! **Two kinds of channel, told apart by the path they were resolved through.** A login
//! supervisor resolves `/svc/views/session` and gets a *supervisor* channel, on which it opens a
//! session for the principal it authenticated and closes it when the session ends. A process in
//! the session resolves `/dev/views` — the same forwarding endpoint, bound with the subtree base
//! `/s/<session>` — and gets a *client* channel the broker has already tagged with that session.
//! Nothing a client sends names a principal: the path it came through is the identity.
//!
//! **A request is two steps when the policy wants a password.** `Request` names the view and the
//! program and carries the caller's namespace, streams and terminal; the reply is `Started`,
//! `Denied`, or `NeedPassword`, and after the last the client sends `Password` and gets `Started`
//! or `Denied` back. The client reads the password itself, on the terminal its shell handed it;
//! the broker never touches a terminal. When the program exits the broker sends `Exited`,
//! unsolicited.

use crate::{Reader, TTY_TOKEN_LEN, put_u16, put_u32, put_u64};

/// Supervisor → broker: open a session for the principal in the body. Reply: the id (`u64`).
pub const OP_VIEWS_OPEN_SESSION: u16 = 0x0E00;
/// Supervisor → broker: the session whose id is the body (a `u64`) has ended. Empty reply.
pub const OP_VIEWS_CLOSE_SESSION: u16 = 0x0E01;
/// Client → broker: run a program in a view. Body [`build_request`]; handles as
/// [`ViewRequest::handles`] says. Reply: an [`Outcome`].
pub const OP_VIEWS_REQUEST: u16 = 0x0E02;
/// Client → broker: the password a `NeedPassword` asked for (its bytes). Reply: an [`Outcome`].
pub const OP_VIEWS_PASSWORD: u16 = 0x0E03;
/// Broker → client, unsolicited, `request_id` 0: the program exited. Body [`build_exited`].
pub const OP_VIEWS_EXITED: u16 = 0x0E04;
/// Client → broker: ask the program to stop (a request: the program decides). Empty body and reply.
pub const OP_VIEWS_STOP: u16 = 0x0E05;
/// Client → broker: which views may this session's principal use? Reply: rows, [`push_row`].
pub const OP_VIEWS_LIST: u16 = 0x0E06;
/// Client → broker: is this text a valid policy? Body: the text. Reply: an [`Outcome`] —
/// `Started` meaning "valid", `Denied` with the reason otherwise. No authority needed: judging a
/// file installs nothing.
pub const OP_VIEWS_CHECK: u16 = 0x0E07;
/// Policy endpoint → broker: the policy's text. Body: empty. Reply: the text, at most
/// [`POLICY_MAX`] bytes. Asked only on a channel resolved through the `views` grant's
/// `/dev/policy`.
pub const OP_VIEWS_SHOW: u16 = 0x0E08;
/// Policy endpoint → broker: install this text as the policy. Body: the text. Reply: an
/// [`Outcome`] — `Started` meaning installed, `Denied` with the reason otherwise: it does not read,
/// or no account that exists could administer under it.
pub const OP_VIEWS_INSTALL: u16 = 0x0E09;
/// Client → broker: every account. Body: empty. Reply: rows,
/// [`push_account`] — name, home, open sessions, and whether it could administer. Anyone may ask.
pub const OP_VIEWS_ACCOUNTS: u16 = 0x0E0A;
/// Client → broker: change this session's principal's own password. Body
/// [`build_password_change`]: the current password, then the new one. Reply: an [`Outcome`].
pub const OP_VIEWS_CHANGE_PASSWORD: u16 = 0x0E0B;
/// Accounts endpoint → broker: add an account. Body: a name and a password, laid out as
/// `Auth::Add`'s. Reply: an [`Outcome`]. Asked only on a channel resolved through the
/// `accounts` grant's `/dev/accounts`.
pub const OP_VIEWS_ADD_ACCOUNT: u16 = 0x0E0C;
/// Accounts endpoint → broker: remove an account. Body [`build_remove_account`]. Reply: an
/// [`Outcome`].
pub const OP_VIEWS_REMOVE_ACCOUNT: u16 = 0x0E0D;
/// Accounts endpoint → broker: set an account's password, without its current one. Body: a name
/// and a password, as [`OP_VIEWS_ADD_ACCOUNT`]'s. Reply: an [`Outcome`].
pub const OP_VIEWS_SET_PASSWORD: u16 = 0x0E0E;
/// Client → broker: **what would a `Request` for this program in this view be answered?** Body
/// [`build_decide`]. Reply: an [`Outcome`] — `Started` meaning it would start with no password,
/// `NeedPassword`, or `Denied` with the reason. It runs nothing and takes no handle
/// (`rsproto-views-ops.md` § `Decide`).
pub const OP_VIEWS_DECIDE: u16 = 0x0E0F;
/// Client → broker: **forget every password this session has remembered** (`with --forget`).
/// Empty body, empty reply: every terminal's remembered password goes (`rsproto-views-ops.md`
/// § `Forget`).
pub const OP_VIEWS_FORGET: u16 = 0x0E10;

/// The longest policy `Show` answers with and `Install` takes: one message's body less its header.
pub const POLICY_MAX: usize = 3584;

/// The broker's answer to a `Request`, a `Password` or a `Check`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The program is running (or, for `Check`, the policy is valid).
    Started,
    /// The rule wants a password; send one with `OP_VIEWS_PASSWORD`.
    NeedPassword,
    /// Refused.
    Denied {
        /// Whether another `Password` on the same request will be heard.
        retry: bool,
    },
}

const OUTCOME_STARTED: u8 = 0;
const OUTCOME_NEED_PASSWORD: u8 = 1;
const OUTCOME_DENIED: u8 = 2;

/// Fixed prefix of an outcome body: kind, retry, reason length.
pub const OUTCOME_PREFIX_LEN: usize = 4;

/// Write an outcome body — the kind, and for a denial whether to retry — followed by `reason`,
/// which a client shows as written. Returns its length, or `None` if `out` is too small or the
/// reason longer than `u16::MAX`.
pub fn build_outcome(out: &mut [u8], outcome: Outcome, reason: &[u8]) -> Option<usize> {
    if reason.len() > u16::MAX as usize || out.len() < OUTCOME_PREFIX_LEN + reason.len() {
        return None;
    }
    let (kind, retry) = match outcome {
        Outcome::Started => (OUTCOME_STARTED, false),
        Outcome::NeedPassword => (OUTCOME_NEED_PASSWORD, false),
        Outcome::Denied { retry } => (OUTCOME_DENIED, retry),
    };
    out[0] = kind;
    out[1] = retry as u8;
    put_u16(out, 2, reason.len() as u16);
    out[OUTCOME_PREFIX_LEN..OUTCOME_PREFIX_LEN + reason.len()].copy_from_slice(reason);
    Some(OUTCOME_PREFIX_LEN + reason.len())
}

/// Parse an outcome body; `None` for an unknown kind, a retry byte not 0 or 1, or a bad length.
pub fn parse_outcome(body: &[u8]) -> Option<(Outcome, &[u8])> {
    let mut r = Reader::new(body);
    let (kind, retry) = (r.u8()?, r.u8()?);
    if retry > 1 {
        return None;
    }
    let len = r.u16()?;
    let reason = r.bytes(len as usize)?;
    let outcome = match kind {
        OUTCOME_STARTED => Outcome::Started,
        OUTCOME_NEED_PASSWORD => Outcome::NeedPassword,
        OUTCOME_DENIED => Outcome::Denied { retry: retry == 1 },
        _ => return None,
    };
    Some((outcome, reason))
}

/// **Where a view's program is**: this, then its bare name, in the broker's root. The shell and
/// `with` read its note at the same path in their own namespaces, which bind the same `/bin`.
pub const PROGRAMS: &str = "/bin/";

/// `handles` bit: a `stdin` follows the namespace.
pub const REQ_STDIN: u8 = 1 << 0;
/// `handles` bit: a `stdout` follows.
pub const REQ_STDOUT: u8 = 1 << 1;
/// `handles` bit: a `stderr` follows.
pub const REQ_STDERR: u8 = 1 << 2;
/// `handles` bit: a terminal follows the streams.
pub const REQ_TERMINAL: u8 = 1 << 3;
/// `handles` bit, with no handle: the program's `stdout` is shown on a terminal as it comes, as
/// the caller's was (`StageStreams::shown`).
pub const REQ_SHOWN: u8 = 1 << 4;
const REQ_KNOWN: u8 = REQ_STDIN | REQ_STDOUT | REQ_STDERR | REQ_TERMINAL | REQ_SHOWN;

/// A parsed `Request`, borrowing the body.
#[derive(Copy, Clone, Debug)]
pub struct ViewRequest<'a> {
    /// Which handles ride with the message after the namespace, which always comes first:
    /// [`REQ_STDIN`], [`REQ_STDOUT`], [`REQ_STDERR`] and [`REQ_TERMINAL`], in that order.
    pub handles: u8,
    /// The view, by name — a profile in the policy.
    pub view: &'a [u8],
    /// The program, a bare name the broker resolves under its own `/bin`.
    pub program: &'a [u8],
    argc: u16,
    args: &'a [u8],
    /// The caller's environment, a TSM1 record, opaque here. The broker passes it on.
    pub env: &'a [u8],
    /// **A `Tty::Token` from the caller's terminal**, if it sent one (`rsproto-views-ops.md` §
    /// `Request`).
    pub token: Option<[u8; TTY_TOKEN_LEN]>,
}

impl<'a> ViewRequest<'a> {
    /// The program's arguments, not including its name.
    pub fn args(&self) -> Args<'a> {
        Args { left: self.argc, rest: Reader::new(self.args) }
    }

    /// How many handles the message should carry: the namespace, and one per handle's bit set.
    pub fn handle_count(&self) -> usize {
        1 + (self.handles & !REQ_SHOWN).count_ones() as usize
    }
}

/// The arguments of a [`ViewRequest`], each a byte string.
#[derive(Copy, Clone, Debug)]
pub struct Args<'a> {
    left: u16,
    rest: Reader<'a>,
}

impl<'a> Iterator for Args<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<&'a [u8]> {
        if self.left == 0 {
            return None;
        }
        let arg = self.rest.lenpfx_u16();
        self.left = if arg.is_some() { self.left - 1 } else { 0 };
        arg
    }
}

/// Write a `Request` body. `handles` says which handles the caller will attach after the
/// namespace. Returns the length, or `None` if `out` is too small, a field is too long for its
/// length prefix, or `handles` sets an unknown bit.
pub fn build_request(
    out: &mut [u8],
    handles: u8,
    view: &[u8],
    program: &[u8],
    args: &[&[u8]],
    env: &[u8],
    token: Option<&[u8; TTY_TOKEN_LEN]>,
) -> Option<usize> {
    if handles & !REQ_KNOWN != 0 || args.len() > u16::MAX as usize {
        return None;
    }
    let mut at = 0usize;
    let put_bytes = |out: &mut [u8], at: &mut usize, b: &[u8]| -> Option<()> {
        if b.len() > u16::MAX as usize || out.len() < *at + 2 + b.len() {
            return None;
        }
        put_u16(out, *at, b.len() as u16);
        out[*at + 2..*at + 2 + b.len()].copy_from_slice(b);
        *at += 2 + b.len();
        Some(())
    };
    if out.is_empty() {
        return None;
    }
    out[0] = handles;
    at += 1;
    put_bytes(out, &mut at, view)?;
    put_bytes(out, &mut at, program)?;
    if out.len() < at + 2 {
        return None;
    }
    put_u16(out, at, args.len() as u16);
    at += 2;
    for a in args {
        put_bytes(out, &mut at, a)?;
    }
    if env.len() > u32::MAX as usize || out.len() < at + 4 + env.len() {
        return None;
    }
    put_u32(out, at, env.len() as u32);
    out[at + 4..at + 4 + env.len()].copy_from_slice(env);
    at += 4 + env.len();
    // The token is the last field, and absent means absent: a request with none is the bytes
    // it was before tokens existed.
    if let Some(t) = token {
        let end = at + 1 + TTY_TOKEN_LEN;
        if out.len() < end {
            return None;
        }
        out[at] = TTY_TOKEN_LEN as u8;
        out[at + 1..end].copy_from_slice(t);
        at = end;
    }
    Some(at)
}

/// Parse a `Request` body. `None` for an unknown handle bit, any length that runs past the
/// body, an empty view or program, a token field whose length byte is not [`TTY_TOKEN_LEN`] or
/// whose bytes are not all there, or bytes left over at the end.
pub fn parse_request(body: &[u8]) -> Option<ViewRequest<'_>> {
    let mut r = Reader::new(body);
    let handles = r.u8()?;
    if handles & !REQ_KNOWN != 0 {
        return None;
    }
    let view = r.lenpfx_u16()?;
    let program = r.lenpfx_u16()?;
    if view.is_empty() || program.is_empty() {
        return None;
    }
    let argc = r.u16()?;
    let mut walked = r;
    for _ in 0..argc {
        r.lenpfx_u16()?;
    }
    let args = walked.bytes(r.at() - walked.at())?;
    let env_len = r.u32()?;
    let env = r.bytes(env_len as usize)?;
    let token = match r.rest() {
        [] => None,
        [len, t @ ..] if *len as usize == TTY_TOKEN_LEN && t.len() == TTY_TOKEN_LEN => {
            let mut token = [0u8; TTY_TOKEN_LEN];
            token.copy_from_slice(t);
            Some(token)
        }
        _ => return None,
    };
    Some(ViewRequest { handles, view, program, argc, args, env, token })
}

/// Write a session id (`OpenSession`'s reply, `CloseSession`'s request); returns 8, or `None`.
pub fn build_session_id(out: &mut [u8], id: u64) -> Option<usize> {
    if out.len() < 8 {
        return None;
    }
    put_u64(out, 0, id);
    Some(8)
}

/// Parse a session id. `None` unless the body is exactly eight bytes.
pub fn parse_session_id(body: &[u8]) -> Option<u64> {
    let mut r = Reader::new(body);
    let id = r.u64()?;
    r.finish()?;
    Some(id)
}

/// Length of an `Exited` body: the code, and whether the program crashed rather than exiting.
pub const EXITED_LEN: usize = 5;

/// Write an `Exited` body. Returns [`EXITED_LEN`], or `None` if `out` is too small.
pub fn build_exited(out: &mut [u8], code: i32, crashed: bool) -> Option<usize> {
    if out.len() < EXITED_LEN {
        return None;
    }
    put_u32(out, 0, code as u32);
    out[4] = crashed as u8;
    Some(EXITED_LEN)
}

/// Parse an `Exited` body into `(code, crashed)`; `None` unless [`EXITED_LEN`] bytes, flag 0 or 1.
pub fn parse_exited(body: &[u8]) -> Option<(i32, bool)> {
    let mut r = Reader::new(body);
    let code = r.i32()?;
    let crashed = r.u8()?;
    r.finish()?;
    (crashed <= 1).then_some((code, crashed == 1))
}

/// One row of `List`'s reply: a view this principal may use, the programs it may run there,
/// and whether a password is asked for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    /// The view's name.
    pub view: &'a [u8],
    /// The programs, space-separated as the policy lists them, or `*` for any.
    pub run: &'a [u8],
    /// Whether the rule asks for a password.
    pub password: bool,
}

/// Append `row` to a `List` reply being built in `out` at `*at`, counting it in the `u16` at
/// offset 0 (which the caller zeroes before the first row, by starting `*at` at 2). `None` if
/// it does not fit.
pub fn push_row(out: &mut [u8], at: &mut usize, row: &Row<'_>) -> Option<()> {
    if *at < 2 || out.len() < 2 {
        return None;
    }
    let need = 2 + row.view.len() + 2 + row.run.len() + 1;
    if row.view.len() > u16::MAX as usize || row.run.len() > u16::MAX as usize || out.len() < *at + need {
        return None;
    }
    let count = Reader::new(out).u16()?.checked_add(1)?;
    put_u16(out, *at, row.view.len() as u16);
    out[*at + 2..*at + 2 + row.view.len()].copy_from_slice(row.view);
    let r = *at + 2 + row.view.len();
    put_u16(out, r, row.run.len() as u16);
    out[r + 2..r + 2 + row.run.len()].copy_from_slice(row.run);
    out[r + 2 + row.run.len()] = row.password as u8;
    *at += need;
    put_u16(out, 0, count);
    Some(())
}

/// Parse a `List` reply; `None` if a row runs past the body, a bool byte is bad or bytes remain.
pub fn parse_rows(body: &[u8], mut each: impl FnMut(Row<'_>)) -> Option<usize> {
    let mut r = Reader::new(body);
    let n = r.u16()?;
    for _ in 0..n {
        let view = r.lenpfx_u16()?;
        let run = r.lenpfx_u16()?;
        let password = r.u8()?;
        if password > 1 {
            return None;
        }
        each(Row { view, run, password: password == 1 });
    }
    r.finish()?;
    Some(n as usize)
}

/// One row of `Accounts`' reply.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AccountRow<'a> {
    /// The account's name.
    pub name: &'a [u8],
    /// Its home.
    pub home: &'a [u8],
    /// How many sessions it has open.
    pub sessions: u16,
    /// Whether it could administer under the policy as it stands — `false` for every account when
    /// the policy does not read.
    pub administers: bool,
}

/// Append `row` to an `Accounts` reply being built in `out` at `*at`, counting it in the `u16` at
/// offset 0, as [`push_row`] does: `name_len: u8`, the name, `home_len: u8`, the home,
/// `sessions: u16`, `administers: u8`. `None`, and nothing written, if a field is over 255 bytes
/// or the row does not fit.
pub fn push_account(out: &mut [u8], at: &mut usize, row: &AccountRow<'_>) -> Option<()> {
    if *at < 2 || out.len() < 2 || row.name.len() > 255 || row.home.len() > 255 {
        return None;
    }
    let need = 1 + row.name.len() + 1 + row.home.len() + 2 + 1;
    if out.len() < *at + need {
        return None;
    }
    let count = Reader::new(out).u16()?.checked_add(1)?;
    let mut w = *at;
    out[w] = row.name.len() as u8;
    out[w + 1..w + 1 + row.name.len()].copy_from_slice(row.name);
    w += 1 + row.name.len();
    out[w] = row.home.len() as u8;
    out[w + 1..w + 1 + row.home.len()].copy_from_slice(row.home);
    w += 1 + row.home.len();
    put_u16(out, w, row.sessions);
    out[w + 2] = row.administers as u8;
    *at += need;
    put_u16(out, 0, count);
    Some(())
}

/// Parse an `Accounts` reply; `None` if a row overruns the body, a bool is bad, or bytes remain.
pub fn parse_accounts(body: &[u8], mut each: impl FnMut(AccountRow<'_>)) -> Option<usize> {
    let mut r = Reader::new(body);
    let n = r.u16()?;
    for _ in 0..n {
        let name = r.lenpfx_u8()?;
        let home = r.lenpfx_u8()?;
        let sessions = r.u16()?;
        let administers = r.u8()?;
        if administers > 1 {
            return None;
        }
        each(AccountRow { name, home, sessions, administers: administers == 1 });
    }
    r.finish()?;
    Some(n as usize)
}

/// Write a `ChangePassword` body: the current password, then the new one, as `Auth::Add` lays out.
pub fn build_password_change(out: &mut [u8], current: &[u8], new: &[u8]) -> Option<usize> {
    crate::auth::build_account_request(out, current, new)
}

/// Parse a `ChangePassword` body into `(current, new)`, **accounted for exactly**.
pub fn parse_password_change(body: &[u8]) -> Option<(&[u8], &[u8])> {
    crate::auth::parse_account_request(body).map(|r| (r.username, r.password))
}

/// Write a `Decide` body: the view, then the program, each a `u16` length and its bytes.
pub fn build_decide(out: &mut [u8], view: &[u8], program: &[u8]) -> Option<usize> {
    let n = 4 + view.len() + program.len();
    if view.len() > u16::MAX as usize || program.len() > u16::MAX as usize || out.len() < n {
        return None;
    }
    put_u16(out, 0, view.len() as u16);
    out[2..2 + view.len()].copy_from_slice(view);
    let at = 2 + view.len();
    put_u16(out, at, program.len() as u16);
    out[at + 2..n].copy_from_slice(program);
    Some(n)
}

/// Parse a `Decide` body into `(view, program)`, **accounted for exactly** (else `None`).
pub fn parse_decide(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut r = Reader::new(body);
    let (view, program) = (r.lenpfx_u16()?, r.lenpfx_u16()?);
    r.finish()?;
    Some((view, program))
}

/// `RemoveAccount`'s flag: remove the account's home too. Without it the home is kept.
pub const REMOVE_HOME: u8 = 1 << 0;

/// Write a `RemoveAccount` body: a flags byte ([`REMOVE_HOME`]), then the name.
pub fn build_remove_account(out: &mut [u8], name: &[u8], home: bool) -> Option<usize> {
    let n = 1 + name.len();
    if name.is_empty() || out.len() < n {
        return None;
    }
    out[0] = if home { REMOVE_HOME } else { 0 };
    out[1..n].copy_from_slice(name);
    Some(n)
}

/// Parse a `RemoveAccount` body into `(name, remove the home)`; `None` for an empty name or flag.
pub fn parse_remove_account(body: &[u8]) -> Option<(&[u8], bool)> {
    let (&flags, name) = body.split_first()?;
    if flags & !REMOVE_HOME != 0 || name.is_empty() {
        return None;
    }
    Some((name, flags & REMOVE_HOME != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_round_trips_with_its_arguments_and_environment() {
        let mut buf = [0u8; 256];
        let args: [&[u8]; 2] = [b"--list", b""];
        let handles = REQ_STDOUT | REQ_TERMINAL;
        let n = build_request(&mut buf, handles, b"admin", b"nxinstall", &args, b"ENV", None).unwrap();
        let r = parse_request(&buf[..n]).unwrap();
        assert_eq!(r.handles, REQ_STDOUT | REQ_TERMINAL);
        assert_eq!(r.handle_count(), 3, "the namespace plus two");
        assert_eq!((r.view, r.program, r.env), (&b"admin"[..], &b"nxinstall"[..], &b"ENV"[..]));
        let got: Vec<&[u8]> = r.args().collect();
        assert_eq!(got, [&b"--list"[..], &b""[..]], "an empty argument is still an argument");
    }

    #[test]
    fn a_request_the_writer_could_not_have_made_is_refused() {
        let mut buf = [0u8; 64];
        let n = build_request(&mut buf, 0, b"admin", b"disk", &[b"a"], b"", None).unwrap();
        let good = &buf[..n];
        assert!(parse_request(good).is_some(), "precondition");

        let mut bad = good.to_vec();
        bad[0] = REQ_SHOWN << 1; // the bit past the last one known
        assert!(parse_request(&bad).is_none(), "unknown handle bit");
        bad[0] = REQ_SHOWN;
        assert!(parse_request(&bad).is_some_and(|r| r.handle_count() == 1), "a flag, not a handle");

        assert!(parse_request(&good[..n - 1]).is_none(), "truncated environment length");
        let mut long = good.to_vec();
        long.push(0);
        assert!(parse_request(&long).is_none(), "trailing bytes");

        let argc_at = 1 + 2 + 5 + 2 + 4;
        let mut more = good.to_vec();
        more[argc_at] = 2;
        assert!(parse_request(&more).is_none(), "argc past the body");

        let n = build_request(&mut buf, 0, b"", b"disk", &[], b"", None).unwrap();
        assert!(parse_request(&buf[..n]).is_none(), "empty view");
        let n = build_request(&mut buf, 0, b"admin", b"", &[], b"", None).unwrap();
        assert!(parse_request(&buf[..n]).is_none(), "empty program");
        assert!(parse_request(&[]).is_none());
    }

    #[test]
    fn a_request_carries_a_token_or_none() {
        let token = [7u8; TTY_TOKEN_LEN];
        let mut with = [0u8; 128];
        let n = build_request(&mut with, REQ_TERMINAL, b"admin", b"disk", &[b"--list"], b"E", Some(&token)).unwrap();
        let r = parse_request(&with[..n]).unwrap();
        assert_eq!(r.token, Some(token));
        assert_eq!((r.view, r.program, r.env), (&b"admin"[..], &b"disk"[..], &b"E"[..]));

        let mut without = [0u8; 128];
        let m = build_request(&mut without, REQ_TERMINAL, b"admin", b"disk", &[b"--list"], b"E", None).unwrap();
        assert_eq!(parse_request(&without[..m]).unwrap().token, None);
        assert_eq!(n, m + 1 + TTY_TOKEN_LEN, "the token is the only difference");
        assert_eq!(with[..m], without[..m], "and it comes after everything else");

        let short = &mut with[..m + TTY_TOKEN_LEN];
        assert!(build_request(short, REQ_TERMINAL, b"admin", b"disk", &[b"--list"], b"E", Some(&token)).is_none());
    }

    #[test]
    fn a_token_field_the_writer_could_not_have_made_is_refused() {
        let token = [9u8; TTY_TOKEN_LEN];
        let mut buf = [0u8; 128];
        let n = build_request(&mut buf, 0, b"admin", b"disk", &[], b"", Some(&token)).unwrap();
        let good = &buf[..n];
        assert!(parse_request(good).is_some(), "precondition");
        let len_at = n - 1 - TTY_TOKEN_LEN;
        for wrong in [0u8, 1, 15, 17, 255] {
            let mut bad = good.to_vec();
            bad[len_at] = wrong;
            assert!(parse_request(&bad).is_none(), "a token length of {wrong}");
        }
        assert!(parse_request(&good[..n - 1]).is_none(), "a token one byte short");
        let mut long = good.to_vec();
        long.push(0);
        assert!(parse_request(&long).is_none(), "a byte after the token");
    }

    #[test]
    fn an_outcome_round_trips_and_a_malformed_one_is_refused() {
        let mut buf = [0u8; 32];
        let all = [
            Outcome::Started,
            Outcome::NeedPassword,
            Outcome::Denied { retry: true },
            Outcome::Denied { retry: false },
        ];
        for o in all {
            let n = build_outcome(&mut buf, o, b"why").unwrap();
            assert_eq!(parse_outcome(&buf[..n]), Some((o, &b"why"[..])));
        }
        let n = build_outcome(&mut buf, Outcome::Started, b"").unwrap();
        let mut bad = buf[..n].to_vec();
        bad[0] = 3;
        assert!(parse_outcome(&bad).is_none(), "unknown kind");
        bad[0] = 0;
        bad[1] = 2;
        assert!(parse_outcome(&bad).is_none(), "retry byte that is not a bool");
        bad[1] = 0;
        bad[2] = 9;
        assert!(parse_outcome(&bad).is_none(), "reason length past the body");
    }

    #[test]
    fn exited_and_session_ids_round_trip_and_refuse_the_wrong_length() {
        let mut buf = [0u8; 8];
        let n = build_exited(&mut buf, -3, true).unwrap();
        assert_eq!(parse_exited(&buf[..n]), Some((-3, true)));
        assert!(parse_exited(&buf[..n - 1]).is_none());
        let mut bad = buf;
        bad[4] = 2;
        assert!(parse_exited(&bad[..n]).is_none(), "crashed byte that is not a bool");

        let n = build_session_id(&mut buf, 41).unwrap();
        assert_eq!(parse_session_id(&buf[..n]), Some(41));
        assert!(parse_session_id(&buf[..7]).is_none());
    }

    #[test]
    fn rows_round_trip_and_a_count_past_the_rows_is_refused() {
        let mut buf = [0u8; 128];
        let mut at = 2;
        push_row(&mut buf, &mut at, &Row { view: b"admin", run: b"*", password: true }).unwrap();
        push_row(&mut buf, &mut at, &Row { view: b"power", run: b"shutdown", password: false }).unwrap();
        let mut seen = Vec::new();
        let n = parse_rows(&buf[..at], |r| seen.push((r.view.to_vec(), r.run.to_vec(), r.password)));
        assert_eq!(n, Some(2));
        assert_eq!(seen[1], (b"power".to_vec(), b"shutdown".to_vec(), false));

        let mut bad = buf[..at].to_vec();
        bad[0] = 3;
        assert!(parse_rows(&bad, |_| {}).is_none(), "a count past the rows");
        assert!(parse_rows(&buf[..at - 1], |_| {}).is_none(), "a truncated last row");
    }

    #[test]
    fn accounts_round_trip_and_a_reader_refuses_what_no_writer_makes() {
        let mut buf = [0u8; 128];
        let mut at = 2;
        let alice = AccountRow { name: b"alice", home: b"/home/alice", sessions: 2, administers: true };
        let bob = AccountRow { name: b"bob", home: b"/home/bob", sessions: 0, administers: false };
        push_account(&mut buf, &mut at, &alice).unwrap();
        push_account(&mut buf, &mut at, &bob).unwrap();
        let mut seen = Vec::new();
        let n = parse_accounts(&buf[..at], |r| {
            seen.push((r.name.to_vec(), r.home.to_vec(), r.sessions, r.administers));
        });
        assert_eq!(n, Some(2));
        assert_eq!(seen[0], (b"alice".to_vec(), b"/home/alice".to_vec(), 2, true));
        assert_eq!(seen[1], (b"bob".to_vec(), b"/home/bob".to_vec(), 0, false));

        let mut bad = buf[..at].to_vec();
        *bad.last_mut().unwrap() = 2;
        assert!(parse_accounts(&bad, |_| {}).is_none(), "an administers byte that is not a bool");
        let mut bad = buf[..at].to_vec();
        bad[0] = 3;
        assert!(parse_accounts(&bad, |_| {}).is_none(), "a count past the rows");
        assert!(parse_accounts(&buf[..at - 1], |_| {}).is_none(), "a truncated last row");
        let mut long = buf[..at].to_vec();
        long.push(0);
        assert!(parse_accounts(&long, |_| {}).is_none(), "a byte left over");

        let mut small = [0u8; 2 + 1 + 5 + 1 + 11 + 2];
        let mut at = 2;
        assert!(push_account(&mut small, &mut at, &alice).is_none(), "one byte short");
        assert_eq!((at, u16::from_le_bytes([small[0], small[1]])), (2, 0), "and nothing written");
    }

    #[test]
    fn a_removal_carries_its_name_and_whether_the_home_goes() {
        let mut buf = [0u8; 64];
        let n = build_remove_account(&mut buf, b"bob", true).unwrap();
        assert_eq!(parse_remove_account(&buf[..n]), Some((&b"bob"[..], true)));
        let n = build_remove_account(&mut buf, b"bob", false).unwrap();
        assert_eq!(parse_remove_account(&buf[..n]), Some((&b"bob"[..], false)));
        assert!(parse_remove_account(&[REMOVE_HOME]).is_none(), "no name");
        assert!(parse_remove_account(&[0b10, b'b']).is_none(), "a flag nobody defined");
        assert!(parse_remove_account(&[]).is_none());
        assert!(build_remove_account(&mut buf, b"", true).is_none());
    }

    #[test]
    fn a_decide_is_a_view_and_a_program_accounted_for_exactly() {
        let mut buf = [0u8; 64];
        let n = build_decide(&mut buf, b"power", b"shutdown").unwrap();
        assert_eq!(parse_decide(&buf[..n]), Some((&b"power"[..], &b"shutdown"[..])));
        assert!(parse_decide(&buf[..n - 1]).is_none(), "short a byte of the program");
        let mut long = buf[..n].to_vec();
        long.push(0);
        assert!(parse_decide(&long).is_none(), "a byte left over");
        let mut past = buf[..n].to_vec();
        past[0] = 0xFF;
        assert!(parse_decide(&past).is_none(), "a view length past the body");
        assert!(parse_decide(&[5, 0]).is_none(), "a length and nothing after it");
        assert!(parse_decide(&[]).is_none(), "empty");
        // Empty names are the broker's to refuse, not the codec's.
        let n = build_decide(&mut buf, b"", b"").unwrap();
        assert_eq!(parse_decide(&buf[..n]), Some((&b""[..], &b""[..])));
        assert!(build_decide(&mut [0u8; 8], b"power", b"shutdown").is_none(), "too small a buffer");
    }

    #[test]
    fn a_password_change_is_two_passwords_accounted_for_exactly() {
        let mut buf = [0u8; 64];
        let n = build_password_change(&mut buf, b"old", b"new one").unwrap();
        assert_eq!(parse_password_change(&buf[..n]), Some((&b"old"[..], &b"new one"[..])));
        assert!(parse_password_change(&buf[..n - 1]).is_none(), "short");
        let mut long = buf[..n].to_vec();
        long.push(b'x');
        assert!(parse_password_change(&long).is_none(), "a byte left over");
    }

    #[test]
    fn parsers_survive_truncation_and_corruption() {
        use crate::fuzz::*;
        let mut b = [0u8; 256];
        let n = build_outcome(&mut b, Outcome::Denied { retry: true }, b"wrong").unwrap();
        refuses_every_prefix(&b[..n], |x| parse_outcome(x).is_some());
        let args: [&[u8]; 2] = [b"--list", b""];
        let n = build_request(&mut b, REQ_STDOUT, b"admin", b"date", &args, b"ENV", None).unwrap();
        refuses_every_prefix(&b[..n], |x| parse_request(x).map(|r| r.args().count()).is_some());
        let n = build_request(&mut b, 0, b"admin", b"date", &args, b"ENV", Some(&[7; TTY_TOKEN_LEN])).unwrap();
        survives_corruption(&b[..n], |x| parse_request(x).map(|r| r.args().count()).is_some());
        let n = build_session_id(&mut b, 9).unwrap();
        refuses_every_prefix(&b[..n], |x| parse_session_id(x).is_some());
        let n = build_exited(&mut b, -3, true).unwrap();
        refuses_every_prefix(&b[..n], |x| parse_exited(x).is_some());

        let mut at = 2;
        b[..2].fill(0);
        push_row(&mut b, &mut at, &Row { view: b"admin", run: b"*", password: true }).unwrap();
        push_row(&mut b, &mut at, &Row { view: b"v", run: b"", password: false }).unwrap();
        refuses_every_prefix(&b[..at], |x| parse_rows(x, |_| {}).is_some());
        let mut at = 2;
        b[..2].fill(0);
        let row = AccountRow { name: b"alice", home: b"/home/alice", sessions: 2, administers: true };
        push_account(&mut b, &mut at, &row).unwrap();
        push_account(&mut b, &mut at, &AccountRow { name: b"", home: b"", sessions: 0, administers: false }).unwrap();
        refuses_every_prefix(&b[..at], |x| parse_accounts(x, |_| {}).is_some());
        let n = build_decide(&mut b, b"admin", b"date").unwrap();
        refuses_every_prefix(&b[..n], |x| parse_decide(x).is_some());
    }

    /// **Each field is its width long at most**: a `u16` for an outcome's reason, a request's
    /// strings and argument count, a row's, a decide's and a reply's count, a byte for an account's
    /// strings. One past is refused, where a wrapped length would tell of fewer bytes than follow.
    #[test]
    fn a_field_one_past_its_width_is_refused() {
        let (at, past) = (vec![b'a'; 65_535], vec![b'a'; 65_536]);
        let mut out = vec![0u8; 2 * past.len() + 64];
        let started = |out: &mut [u8], reason: &[u8]| build_outcome(out, Outcome::Started, reason);
        assert_eq!(started(&mut out, &at), Some(OUTCOME_PREFIX_LEN + at.len()));
        assert_eq!(started(&mut out, &past), None, "a reason");
        let request = |out: &mut [u8], view: &[u8], args: &[&[u8]]| build_request(out, 0, view, b"p", args, b"", None);
        assert!(request(&mut out, &at, &[&at]).is_some());
        assert_eq!(request(&mut out, &past, &[]), None, "a view");
        assert_eq!(request(&mut out, b"v", &[&past]), None, "an argument");
        let mut many = vec![0u8; 5 * past.len() + 64];
        let empty: Vec<&[u8]> = vec![b""; past.len()];
        assert!(request(&mut many, b"v", &empty[..at.len()]).is_some(), "u16::MAX arguments");
        assert_eq!(request(&mut many, b"v", &empty), None, "and one more");
        assert_eq!(build_decide(&mut out, &at, &at), Some(4 + 2 * at.len()));
        assert_eq!(build_decide(&mut out, &past, b"p"), None, "a decide's view");
        assert_eq!(build_decide(&mut out, b"v", &past), None, "a decide's program");

        let row = |view, run| Row { view, run, password: false };
        let rows = |out: &mut [u8], each: &[Row<'_>]| {
            let mut w = 2;
            out[..2].fill(0);
            each.iter().all(|r| push_row(out, &mut w, r).is_some())
        };
        assert!(rows(&mut out, &[row(&at, &at)]));
        assert!(!rows(&mut out, &[row(&past, b"")]), "a row's view");
        assert!(!rows(&mut out, &[row(b"", &past)]), "a row's run");
        assert!(rows(&mut many, &vec![row(b"", b""); at.len()]), "u16::MAX rows");
        assert!(!rows(&mut many, &vec![row(b"", b""); past.len()]), "and one more");

        let account = |name, home| AccountRow { name, home, sessions: 0, administers: false };
        let accounts = |out: &mut [u8], each: &[AccountRow<'_>]| {
            let mut w = 2;
            out[..2].fill(0);
            each.iter().all(|r| push_account(out, &mut w, r).is_some())
        };
        assert!(accounts(&mut out, &[account(&at[..255], &at[..255])]));
        assert!(!accounts(&mut out, &[account(&at[..256], b"")]), "a name of 256 bytes");
        assert!(!accounts(&mut out, &[account(b"", &at[..256])]), "a home of 256 bytes");
        assert!(accounts(&mut many, &vec![account(b"", b""); at.len()]), "u16::MAX accounts");
        assert!(!accounts(&mut many, &vec![account(b"", b""); past.len()]), "and one more");
    }
}
