//! The command line, parsed against [`FLAGS`], which `--help` prints.

use std::time::Duration;

/// `--help`'s head.
const ABOUT: &str = "usage: fetch [-o FILE | -O] [-q] [--timeout SECONDS] URL

Fetch URL with a GET, over HTTPS or HTTP, and write its body to stdout, or to a
file. A URL with no scheme is fetched over HTTPS.";

/// A flag: its long name, its short one, what follows it, and its line of help.
pub struct Flag {
    long: &'static str,
    short: Option<char>,
    value: &'static str,
    help: &'static str,
}

/// Every flag `fetch` takes.
pub const FLAGS: [Flag; 6] = [
    Flag { long: "output", short: Some('o'), value: "FILE", help: "write the body to FILE, replacing it once whole" },
    Flag { long: "remote-name", short: Some('O'), value: "", help: "write it to the file the URL names, here" },
    Flag { long: "quiet", short: Some('q'), value: "", help: "say nothing of a body written whole" },
    Flag { long: "timeout", short: None, value: "SECONDS", help: "give up after SECONDS with no progress (30)" },
    Flag { long: "help", short: None, value: "", help: "show this help and exit" },
    Flag { long: "version", short: None, value: "", help: "show version information and exit" },
];

const TIMEOUT: Duration = Duration::from_secs(30);

/// The longest `--timeout`, a day: far below where a deadline overflows ureq's clock.
const MAX_TIMEOUT: u64 = 86_400;

/// What a run asks for.
#[derive(Debug, PartialEq)]
pub enum Run {
    /// `--help`'s text.
    Help,
    /// `--version`'s.
    Version,
    /// A fetch.
    Fetch(Asked),
}

/// A fetch asked for.
#[derive(Debug, PartialEq)]
pub struct Asked {
    /// What is fetched, its scheme added if it had none.
    pub url: String,
    /// Where the body goes.
    pub to: To,
    /// Whether a body written whole goes unsaid.
    pub quiet: bool,
    /// How long it may make no progress.
    pub timeout: Duration,
}

/// Where the body goes.
#[derive(Debug, PartialEq)]
pub enum To {
    /// stdout.
    Stdout,
    /// The file `-o` named.
    File(String),
    /// The file the URL names, in the working directory.
    Named,
}

/// The arguments after the program's name; else why not.
pub fn parse(args: &[String]) -> Result<Run, String> {
    let (mut given, mut operands) = (Vec::<(&str, Option<&str>)>::new(), Vec::new());
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let mut named = Vec::new();
        if arg == "--" {
            operands.extend(rest.by_ref());
            break;
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v)));
            named.push((flag(|f| f.long == name, arg)?, inline));
        } else if let Some(shorts) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            for c in shorts.chars() {
                named.push((flag(|f| f.short == Some(c), arg)?, None));
            }
        } else {
            operands.push(arg);
        }
        let last = named.len().saturating_sub(1);
        for (i, (f, inline)) in named.into_iter().enumerate() {
            let value = match (f.value.is_empty(), inline) {
                (true, None) => None,
                (true, Some(_)) => return Err(format!("--{} takes no value", f.long)),
                (false, Some(v)) => Some(v),
                (false, None) if i == last => Some(rest.next().ok_or(format!("`{arg}` needs {}", f.value))?),
                (false, None) => return Err(format!("`{arg}`: --{} needs {}, so comes last", f.long, f.value)),
            };
            if given.iter().any(|(g, _)| *g == f.long) {
                return Err(format!("--{} given twice", f.long));
            }
            given.push((f.long, value));
        }
    }
    let has = |long: &str| given.iter().find(|(g, _)| *g == long).map(|(_, v)| v.unwrap_or(""));
    if has("help").is_some() {
        return Ok(Run::Help);
    }
    if has("version").is_some() {
        return Ok(Run::Version);
    }
    let to = match (has("output"), has("remote-name")) {
        (Some(_), Some(_)) => return Err(String::from("-o and -O both name the file")),
        (Some(""), None) => return Err(String::from("-o needs a FILE, not an empty name")),
        (Some(file), None) => To::File(file.to_string()),
        (None, Some(_)) => To::Named,
        (None, None) => To::Stdout,
    };
    let timeout = match has("timeout").map(|s| (s, s.parse::<u64>())) {
        None => TIMEOUT,
        Some((_, Ok(n))) if (1..=MAX_TIMEOUT).contains(&n) => Duration::from_secs(n),
        Some((s, _)) => return Err(format!("--timeout takes whole seconds from 1 to {MAX_TIMEOUT}, not `{s}`")),
    };
    match operands[..] {
        [""] => Err(String::from("an empty URL")),
        [url] => Ok(Run::Fetch(Asked { url: with_scheme(url), to, quiet: has("quiet").is_some(), timeout })),
        [] => Err(String::from("no URL")),
        _ => Err(String::from("one URL at a time")),
    }
}

fn flag(matches: impl Fn(&Flag) -> bool, arg: &str) -> Result<&'static Flag, String> {
    FLAGS.iter().find(|f| matches(f)).ok_or(format!("unknown flag `{arg}`"))
}

/// `url`, over HTTPS if it names no scheme: never plain HTTP unasked, which anyone on the path
/// could force by refusing HTTPS. A scheme is letters, digits, `+`, `-` and `.` before the first
/// `://`; one later, in a path or a query, names none.
fn with_scheme(url: &str) -> String {
    let named = url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    match url {
        _ if named => url.to_string(),
        _ if url.starts_with("//") => format!("https:{url}"),
        _ => format!("https://{url}"),
    }
}

/// What `--help` prints: [`ABOUT`], then each flag with its help, lined up.
pub fn help() -> String {
    let spelled = |f: &Flag| {
        let short = f.short.map_or(String::from("    "), |s| format!("-{s}, "));
        let value = if f.value.is_empty() { String::new() } else { format!(" {}", f.value) };
        format!("{short}--{}{value}", f.long)
    };
    let column = FLAGS.iter().map(|f| spelled(f).len()).max().unwrap_or(0);
    let mut out = format!("{ABOUT}\n\n");
    for f in &FLAGS {
        out.push_str(&format!("  {:column$}  {}\n", spelled(f), f.help));
    }
    out
}

/// What `--version` prints.
pub fn version() -> String {
    format!("fetch (nitrox ports) {}\n", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
impl Flag {
    /// Its long name, which the manual must name too.
    pub fn long(&self) -> &'static str {
        self.long
    }
}
