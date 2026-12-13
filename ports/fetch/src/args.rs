//! The command line.

/// What a run asks for.
#[derive(Debug, PartialEq)]
pub struct Asked {
    /// What is fetched.
    pub url: String,
    /// The file the body goes to, or `None` for stdout.
    pub to: Option<String>,
}

/// The arguments after the program's name, or the usage line.
pub fn parse(args: &[String]) -> Result<Asked, String> {
    let usage = || String::from("usage: fetch [-o <file>] <url>");
    match args {
        [url] if !url.starts_with('-') => Ok(Asked { url: url.clone(), to: None }),
        [o, file, url] if o == "-o" && !url.starts_with('-') => Ok(Asked { url: url.clone(), to: Some(file.clone()) }),
        _ => Err(usage()),
    }
}
