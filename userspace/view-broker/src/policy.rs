//! `/system/views.toml` — profiles, and the rules that say who may use them for what.
//!
//! **A focused reader, not a TOML parser**: it reads exactly the shape the schema allows and
//! refuses the rest with the line it stopped at. A policy that does not read denies
//! everything, so a message that says where is the difference between a mistake and an
//! outage.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Something a profile grants. A policy naming a grant this broker does not know is refused
/// rather than ignored — a grant silently dropped is an administrator who believes they can
/// do something they cannot.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    /// Every block device **not in use**, raw: `/dev/blk/<n>` and its `info`, bound one by
    /// one. The storage service's `InUse` is asked first, and a mounted filesystem's device
    /// and the disk under it are left out.
    Disks,
    /// Mounting and unmounting: the storage service's admin endpoint, bound at
    /// `/dev/storage/admin`.
    Storage,
    /// **Changing the policy**: the broker's own policy endpoint, bound at `/dev/policy` with
    /// the base `/policy/<session>`, which answers `Show` and `Install`. Nothing else changes
    /// `/system/views.toml` on a running system, so **an administrator is an account that may
    /// use this for every program** ([`Policy::administrators`]).
    Views,
    /// **Administering accounts**: the broker's own accounts endpoint, bound at `/dev/accounts`
    /// with the base `/accounts/<session>`, which answers `AddAccount`, `RemoveAccount` and
    /// `SetPassword`. The broker checks the guards and asks `auth-service`, the accounts' only
    /// writer.
    Accounts,
    /// **Starting, stopping and restarting services**: `service-mgr`'s admin endpoint, bound at
    /// `/dev/services/admin`. `service-mgr` refuses an essential service's stop itself,
    /// whoever holds this.
    Services,
    /// **Shutting the machine down, or restarting it**: `service-mgr`'s power endpoint, bound
    /// at `/dev/power`. A session opened there takes `Shutdown` and nothing else. The seeded
    /// policy gives it to everyone, for `shutdown` only, as a desktop's power button would.
    Power,
    /// **Setting the clock**: the clock node, bound at `/dev/clock`, which a program writes the
    /// time to; a direct handle, so a program in the view can hand it on, as it can a disk.
    Clock,
    /// **Reading the log back**: the logging service's read endpoint, bound at `/dev/logs`,
    /// where a resolve opens a session that answers `Log::Read` — every service's records,
    /// and this broker's audit among them.
    Logs,
    /// **Reading the kernel's log**: a snapshot of the kernel's `/dev/log`, taken as the view
    /// is made, bound at `/dev/log`. A view is made for each request, so a program run in one
    /// reads the log as it stood then.
    KernelLog,
    /// **Listening, and a port of the program's choosing**: `service-mgr`'s route to `netstack`,
    /// bound at `/dev/net` in place of the session's, which refuses both.
    NetListen,
}

impl Grant {
    /// The grant a policy spells `name`, if this broker knows it.
    pub fn from_name(name: &str) -> Option<Grant> {
        match name {
            "disks" => Some(Grant::Disks),
            "storage" => Some(Grant::Storage),
            "views" => Some(Grant::Views),
            "accounts" => Some(Grant::Accounts),
            "services" => Some(Grant::Services),
            "power" => Some(Grant::Power),
            "clock" => Some(Grant::Clock),
            "logs" => Some(Grant::Logs),
            "kernel-log" => Some(Grant::KernelLog),
            "net-listen" => Some(Grant::NetListen),
            _ => None,
        }
    }

    /// How a policy spells it.
    pub fn name(self) -> &'static str {
        match self {
            Grant::Disks => "disks",
            Grant::Storage => "storage",
            Grant::Views => "views",
            Grant::Accounts => "accounts",
            Grant::Services => "services",
            Grant::Power => "power",
            Grant::Clock => "clock",
            Grant::Logs => "logs",
            Grant::KernelLog => "kernel-log",
            Grant::NetListen => "net-listen",
        }
    }
}

/// Every grant this broker knows, for the message that refuses one it does not.
pub const KNOWN_GRANTS: &[Grant] = &[
    Grant::Disks,
    Grant::Storage,
    Grant::Views,
    Grant::Accounts,
    Grant::Services,
    Grant::Power,
    Grant::Clock,
    Grant::Logs,
    Grant::KernelLog,
    Grant::NetListen,
];

/// A profile: a named set of grants. A request names one as its view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub grants: Vec<Grant>,
}

/// A rule's `who` or `run`: everyone, or these names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Names {
    Any,
    Only(Vec<String>),
}

impl Names {
    fn allows(&self, name: &str) -> bool {
        match self {
            Names::Any => true,
            Names::Only(v) => v.iter().any(|n| n == name),
        }
    }

    /// The names as a policy would list them — `*`, or space-separated.
    pub fn describe(&self) -> String {
        match self {
            Names::Any => String::from("*"),
            Names::Only(v) => v.join(" "),
        }
    }
}

/// How a rule wants the person at the keyboard proved.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Auth {
    /// Their own password, checked by `auth-service`.
    Password,
    /// Nothing beyond being in the session — for what the person at the machine may always
    /// do.
    None,
}

/// One `[[rule]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub who: Names,
    pub views: Vec<String>,
    pub run: Names,
    pub auth: Auth,
    /// The line its `[[rule]]` header is on, so a decision can say which rule made it.
    pub line: usize,
}

/// A whole policy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub profiles: Vec<Profile>,
    pub rules: Vec<Rule>,
}

/// Why a policy did not read: the line, and what was wrong there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyError {
    pub line: usize,
    pub message: String,
}

impl core::fmt::Display for PolicyError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.line == 0 { write!(f, "{}", self.message) } else { write!(f, "line {}: {}", self.line, self.message) }
    }
}

fn err(line: usize, message: String) -> PolicyError {
    PolicyError { line, message }
}

/// What a policy says about one request.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision<'p> {
    /// Allowed: the profile to grant, and the proof the rule wants.
    Allow { profile: &'p Profile, auth: Auth, rule_line: usize },
    /// Refused, and why — worded for the person who asked.
    Deny(String),
}

/// A name a policy may use for a profile, and a program a rule may name: letters, digits,
/// `-`, `_` and `.`, not empty, and not `.` or `..`. **A program is a bare name** because
/// the broker resolves it under its own `/bin`; a path would let "the same name" mean
/// something else.
pub fn is_bare_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Strip a `#` comment that is not inside a string.
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// A value: `"a string"` or `["one", "or", "more"]`, on one line, with no escapes.
enum Value {
    Str(String),
    List(Vec<String>),
}

fn parse_string(s: &str, line: usize) -> Result<String, PolicyError> {
    let inner = s
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .ok_or_else(|| err(line, format!("`{s}` is not a quoted string")))?;
    if inner.contains('"') || inner.contains('\\') {
        return Err(err(line, format!("`{s}`: quotes and backslashes are not supported")));
    }
    Ok(inner.to_string())
}

fn parse_value(s: &str, line: usize) -> Result<Value, PolicyError> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('[') {
        let inner =
            inner.strip_suffix(']').ok_or_else(|| err(line, String::from("an array must close on the same line")))?;
        let mut items = Vec::new();
        for part in inner.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue; // a trailing comma, or `[]`
            }
            items.push(parse_string(part, line)?);
        }
        Ok(Value::List(items))
    } else {
        Ok(Value::Str(parse_string(s, line)?))
    }
}

fn list(v: Value, key: &str, line: usize) -> Result<Vec<String>, PolicyError> {
    match v {
        Value::List(items) => Ok(items),
        Value::Str(_) => Err(err(line, format!("`{key}` is a list: write [\"…\"]"))),
    }
}

fn names(v: Value, key: &str, line: usize) -> Result<Names, PolicyError> {
    let items = list(v, key, line)?;
    if items.iter().any(|n| n == "*") {
        if items.len() > 1 {
            return Err(err(line, format!("`{key}`: `*` already means everyone")));
        }
        return Ok(Names::Any);
    }
    Ok(Names::Only(items))
}

/// A `[[rule]]` being read: each field as it arrives, checked for completeness at the end.
#[derive(Default)]
struct PartialRule {
    line: usize,
    who: Option<Names>,
    views: Option<Vec<String>>,
    run: Option<Names>,
    auth: Option<Auth>,
}

enum Section {
    None,
    /// A profile, by index, and whether its `grants` has been given — which its grants
    /// cannot say, since `grants = []` gives none.
    Profile(usize, bool),
    Rule(PartialRule),
}

fn finish(rule: PartialRule) -> Result<Rule, PolicyError> {
    let line = rule.line;
    let missing = |k: &str| err(line, format!("this rule has no `{k}`"));
    Ok(Rule {
        who: rule.who.ok_or_else(|| missing("who"))?,
        views: rule.views.ok_or_else(|| missing("use"))?,
        run: rule.run.ok_or_else(|| missing("run"))?,
        auth: rule.auth.ok_or_else(|| missing("auth"))?,
        line,
    })
}

/// Read a policy. The first thing wrong is the error, with its line.
pub fn parse(text: &str) -> Result<Policy, PolicyError> {
    let mut policy = Policy::default();
    let mut section = Section::None;
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let l = strip_comment(raw).trim();
        if l.is_empty() {
            continue;
        }
        if l == "[[rule]]" {
            if let Section::Rule(r) = core::mem::replace(&mut section, Section::None) {
                policy.rules.push(finish(r)?);
            }
            section = Section::Rule(PartialRule { line, ..PartialRule::default() });
            continue;
        }
        if let Some(name) = l.strip_prefix("[profile.").and_then(|r| r.strip_suffix(']')) {
            if let Section::Rule(r) = core::mem::replace(&mut section, Section::None) {
                policy.rules.push(finish(r)?);
            }
            if !is_bare_name(name) {
                return Err(err(line, format!("`{name}` is not a usable profile name")));
            }
            if policy.profiles.iter().any(|p| p.name == name) {
                return Err(err(line, format!("profile `{name}` is defined twice")));
            }
            policy.profiles.push(Profile { name: name.to_string(), grants: Vec::new() });
            section = Section::Profile(policy.profiles.len() - 1, false);
            continue;
        }
        if l.starts_with('[') {
            return Err(err(line, format!("`{l}` is not a section this file has")));
        }
        let (key, value) = l.split_once('=').ok_or_else(|| err(line, format!("`{l}` is not `key = value`")))?;
        let key = key.trim();
        let value = parse_value(value, line)?;
        match &mut section {
            Section::None => {
                return Err(err(line, format!("`{key}` is outside any profile or rule")));
            }
            Section::Profile(p, given) => {
                if key != "grants" {
                    return Err(err(line, format!("a profile has `grants`, not `{key}`")));
                }
                if core::mem::replace(given, true) {
                    return Err(err(line, String::from("`grants` is given twice")));
                }
                let profile = &mut policy.profiles[*p];
                for g in list(value, key, line)? {
                    let grant = Grant::from_name(&g).ok_or_else(|| {
                        let known: Vec<&str> = KNOWN_GRANTS.iter().map(|g| g.name()).collect();
                        let known = known.join(", ");
                        let msg = format!("`{g}` is not a grant this system has (it has: {known})");
                        err(line, msg)
                    })?;
                    if !profile.grants.contains(&grant) {
                        profile.grants.push(grant);
                    }
                }
            }
            Section::Rule(r) => {
                let twice = || err(line, format!("`{key}` is given twice"));
                match key {
                    "who" => {
                        if r.who.is_some() {
                            return Err(twice());
                        }
                        r.who = Some(names(value, key, line)?);
                    }
                    "use" => {
                        if r.views.is_some() {
                            return Err(twice());
                        }
                        r.views = Some(list(value, key, line)?);
                    }
                    "run" => {
                        if r.run.is_some() {
                            return Err(twice());
                        }
                        let run = names(value, key, line)?;
                        if let Names::Only(v) = &run
                            && let Some(bad) = v.iter().find(|n| !is_bare_name(n))
                        {
                            return Err(err(line, format!("`{bad}` is not a program name")));
                        }
                        r.run = Some(run);
                    }
                    "auth" => {
                        if r.auth.is_some() {
                            return Err(twice());
                        }
                        r.auth = Some(match value {
                            Value::Str(s) if s == "password" => Auth::Password,
                            Value::Str(s) if s == "none" => Auth::None,
                            _ => {
                                return Err(err(line, String::from("`auth` is \"password\" or \"none\"")));
                            }
                        });
                    }
                    _ => {
                        return Err(err(line, format!("a rule has `who`, `use`, `run` and `auth`, not `{key}`")));
                    }
                }
            }
        }
    }
    if let Section::Rule(r) = section {
        policy.rules.push(finish(r)?);
    }
    for rule in &policy.rules {
        for v in &rule.views {
            if !policy.profiles.iter().any(|p| &p.name == v) {
                let msg = format!("this rule uses `{v}`, which no profile defines");
                return Err(err(rule.line, msg));
            }
        }
    }
    Ok(policy)
}

/// **The policy a machine starts with, naming `name` its administrator**: written by the
/// build for the demo account and by `nxinstall` for the first account it makes, one text
/// for both, so an installed machine starts with the policy every gate runs under.
///
/// - **`admin`** grants everything, for every program, behind `name`'s password.
/// - **`install`** grants `disks` alone, for `nxinstall` alone: the rule a gate is refused by
///   when it asks for another program.
/// - **`power`** lets the person at the machine turn it off, as a desktop's power button does.
///
/// `name` is not checked here: the installer checks it with `libusers`' rule, which admits no
/// character a TOML string would need escaped.
pub fn seed(name: &str) -> String {
    format!(
        "# The view broker's policy: who may run what in which view (docs/spec/views-toml-schema.md).\n\
         # Made with this machine's root, by the build or by the installer.\n\
         \n\
         [profile.admin]\n\
         grants = [\"disks\", \"storage\", \"views\", \"accounts\", \"services\", \"power\", \"clock\", \"logs\", \
         \"kernel-log\", \"net-listen\"]\n\
         \n\
         [profile.install]\n\
         grants = [\"disks\"]\n\
         \n\
         [profile.power]\n\
         grants = [\"power\"]\n\
         \n\
         [[rule]]\n\
         who  = [\"{name}\"]\n\
         use  = [\"admin\"]\n\
         run  = [\"*\"]\n\
         auth = \"password\"\n\
         \n\
         [[rule]]\n\
         who  = [\"{name}\"]\n\
         use  = [\"install\"]\n\
         run  = [\"nxinstall\"]\n\
         auth = \"password\"\n\
         \n\
         # The person at the machine may power it off, as with a desktop's power button.\n\
         [[rule]]\n\
         who  = [\"*\"]\n\
         use  = [\"power\"]\n\
         run  = [\"shutdown\"]\n\
         auth = \"none\"\n"
    )
}

impl Policy {
    /// Decide whether `principal` may run `program` in `view`. **The first matching rule
    /// decides**; none matching is a denial. The reason names what was missing, so the
    /// person reading it can tell a view they may not use from a program they may not run.
    pub fn decide(&self, principal: &str, view: &str, program: &str) -> Decision<'_> {
        let Some(profile) = self.profiles.iter().find(|p| p.name == view) else {
            return Decision::Deny(format!("there is no view called `{view}`"));
        };
        let mut may_use = false;
        for rule in &self.rules {
            if !rule.who.allows(principal) || !rule.views.iter().any(|v| v == view) {
                continue;
            }
            may_use = true;
            if rule.run.allows(program) {
                return Decision::Allow { profile, auth: rule.auth, rule_line: rule.line };
            }
        }
        Decision::Deny(if may_use {
            format!("`{view}` does not let {principal} run `{program}`")
        } else {
            format!("no rule lets {principal} use `{view}`")
        })
    }

    /// **What a `Request` for `program` in `view` would be answered**, as the outcome and its
    /// reason — `Decide`'s answer. A `Request` refuses a program that is not a bare name before
    /// it reads the policy, so this does too; after that it is [`decide`](Self::decide), with
    /// the rule's `auth` as the outcome.
    pub fn would(&self, principal: &str, view: &str, program: &str) -> (librsproto::views::Outcome, String) {
        use librsproto::views::Outcome;
        if !is_bare_name(program) {
            return (Outcome::Denied { retry: false }, "a program is a bare name, resolved under /bin".to_string());
        }
        match self.decide(principal, view, program) {
            Decision::Deny(reason) => (Outcome::Denied { retry: false }, reason),
            Decision::Allow { auth: Auth::Password, .. } => (Outcome::NeedPassword, String::new()),
            Decision::Allow { auth: Auth::None, .. } => (Outcome::Started, String::new()),
        }
    }

    /// What `principal` may use: one row per view a rule lets them use — the view, the
    /// programs, and whether a password is asked for — in the policy's order.
    pub fn rows_for(&self, principal: &str) -> Vec<(String, String, bool)> {
        let mut rows = Vec::new();
        for rule in &self.rules {
            if !rule.who.allows(principal) {
                continue;
            }
            for v in &rule.views {
                rows.push((v.clone(), rule.run.describe(), rule.auth == Auth::Password));
            }
        }
        rows
    }

    /// **Who, of `accounts`, could administer the system under this policy**: the accounts a
    /// rule lets use, **for every program**, a view whose profile grants [`Grant::Views`].
    ///
    /// **To administer is to be able to change the policy again.** Nothing but the `views`
    /// grant changes it, so a policy under which no account could use that grant for
    /// everything could be replaced only from the live image. A view merely *named* `admin`
    /// is not enough: its profile must grant `views`.
    ///
    /// Narrow on purpose: a rule granting one program does not make an administrator, and a
    /// broad `who = ["*"]` rule letting everyone power off must not count, or removing the
    /// last real administrator would look safe. **Only accounts that exist count**:
    /// `who = ["kelby"]` names nobody if `kelby` has no account, and `who = ["*"]` names
    /// every account there is. In the order `accounts` gives them.
    pub fn administrators<'a>(&self, accounts: &[&'a str]) -> Vec<&'a str> {
        let grants_views =
            |view: &String| self.profiles.iter().any(|p| &p.name == view && p.grants.contains(&Grant::Views));
        accounts
            .iter()
            .copied()
            .filter(|a| {
                self.rules.iter().any(|r| r.run == Names::Any && r.who.allows(a) && r.views.iter().any(grants_views))
            })
            .collect()
    }
}

/// Judge a policy's text the way `with --check` and `Install` ask: it must read, and **an
/// account of `accounts` — the ones that exist — must be able to administer under it**
/// ([`Policy::administrators`]). A policy nobody could administer cannot be changed again
/// short of the live image.
pub fn check(text: &str, accounts: &[&str]) -> Result<Policy, PolicyError> {
    let policy = parse(text)?;
    if policy.administrators(accounts).is_empty() {
        return Err(err(
            0,
            String::from(
                "no account that exists could use `views` for every program, so nothing could \
                 change this policy again — only the live image could",
            ),
        ));
    }
    Ok(policy)
}
