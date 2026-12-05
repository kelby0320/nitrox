//! A child for `std-process` to start, doing what its first argument says.

use std::io::{Read, Write};
use std::{env, io, process, thread, time};

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("echo") => {
            let mut input = Vec::new();
            io::stdin().read_to_end(&mut input).expect("its stdin");
            io::stdout().write_all(&input.to_ascii_uppercase()).expect("its stdout");
            eprintln!("read {} bytes", input.len());
        }
        Some("exit") => {
            let code: i32 = args[2].parse().expect("a code");
            if let Some(ms) = args.get(3) {
                thread::sleep(time::Duration::from_millis(ms.parse().expect("a time")));
            }
            println!("child exits {code}");
            process::exit(code);
        }
        Some("env") => {
            println!("GREETING={}", env::var("GREETING").unwrap_or_default());
            println!("REMOVED {}", if env::var("REMOVED").is_ok() { "set" } else { "unset" });
            println!("cwd {}", env::current_dir().expect("a cwd").display());
            println!("PATH={}", env::var("PATH").unwrap_or_default());
        }
        // Said on stderr, then a sleep with stdin unread.
        Some("wait") => {
            let ms: u64 = args[2].parse().expect("a time");
            eprintln!("std-child: waits {ms} ms");
            thread::sleep(time::Duration::from_millis(ms));
            println!("std-child: waited {ms} ms");
        }
        Some("cwd") => println!("cwd {}", env::current_dir().expect("a cwd").display()),
        Some("line") => match io::stdin().lines().next() {
            Some(line) => println!("line: {}", line.expect("its line")),
            None => println!("no line"),
        },
        Some("id") => println!("{}", process::id()),
        Some("panic") => panic!("std-child panics on purpose"),
        other => panic!("std-child does not know {other:?}"),
    }
}
