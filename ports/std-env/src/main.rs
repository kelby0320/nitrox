//! The environment and the working directory through `std::env`, each printed as a line boot-probe
//! matches; a step that fails panics, ending it crashed.

use std::env;
use std::io::ErrorKind;
use std::path::Path;

fn main() {
    let args: Vec<String> = env::args().collect();
    println!("args: {}", args.join(" | "));
    let mut vars: Vec<(String, String)> = env::vars().collect();
    vars.sort();
    for (k, v) in &vars {
        println!("var {k}={v}");
    }
    let path = env::var_os("PATH").expect("a PATH");
    let dirs: Vec<String> = env::split_paths(&path).map(|p| p.display().to_string()).collect();
    println!("PATH splits into {}", dirs.join(", "));
    assert_eq!(env::join_paths(&dirs).expect("joined"), path);

    println!("current dir: {}", env::current_dir().expect("one").display());
    env::set_current_dir("..").expect("moved up");
    println!("moved up to {}", env::current_dir().expect("one").display());
    env::set_current_dir("system/").expect("moved down");
    assert_eq!(env::var("PWD").as_deref(), Ok("/system"), "PWD is the working directory");
    assert_eq!(env::set_current_dir("nowhere").map_err(|e| e.kind()).err(), Some(ErrorKind::NotFound));
    let file = env::args().nth(1).expect("a file to move into");
    assert_eq!(env::set_current_dir(&file).map_err(|e| e.kind()).err(), Some(ErrorKind::NotADirectory));
    println!("moved down to {}, and refused nowhere and a file", env::current_dir().expect("one").display());

    // SAFETY: the program has one thread, so nothing reads the environment as it changes.
    unsafe { env::set_var("ADDED", "yes") };
    // SAFETY: as above.
    unsafe { env::remove_var("GREETING") };
    println!("set ADDED={}, removed GREETING: {}", env::var("ADDED").expect("set"), env::var("GREETING").is_err());
    println!("home {}, temp {}", env::home_dir().expect("a home").display(), env::temp_dir().display());
    assert!(Path::new(&file).is_file());
}
