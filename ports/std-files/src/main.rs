//! Files and directories through `std::fs`, under the working directory: each step checked, and a
//! line printed for each, which boot-probe matches. A step that fails panics, ending it crashed.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, SystemTime};

fn main() {
    let _ = fs::remove_dir_all("std-files");
    fs::create_dir("std-files").expect("made");
    assert_eq!(fs::create_dir("std-files").map_err(|e| e.kind()), Err(ErrorKind::AlreadyExists));
    std::env::set_current_dir("std-files").expect("moved into it");
    println!("made std-files, and moved into it");

    fs::write("notes.txt", b"hello, file\n").expect("written");
    assert_eq!(fs::read_to_string("notes.txt").expect("read"), "hello, file\n");
    println!("written and read: 12 bytes");

    let mut f = OpenOptions::new().read(true).write(true).open("notes.txt").expect("opened");
    f.seek(SeekFrom::Start(7)).expect("sought");
    f.write_all(b"FILE").expect("written over");
    assert_eq!(f.seek(SeekFrom::End(-1)).expect("from the end"), 11);
    f.seek(SeekFrom::Start(0)).expect("back");
    let mut text = String::new();
    f.read_to_string(&mut text).expect("read again");
    assert_eq!(text, "hello, FILE\n");
    println!("sought and written over: {}", text.trim_end());

    let mut log = OpenOptions::new().append(true).open("notes.txt").expect("opened to append");
    log.write_all(b"tail\n").expect("appended");
    assert_eq!(fs::read("notes.txt").expect("read").len(), 17);
    f.set_len(5).expect("cut");
    assert_eq!(fs::read_to_string("notes.txt").expect("read"), "hello");
    f.set_len(4100).expect("grown");
    let grown = fs::read("notes.txt").expect("read");
    assert!(grown.len() == 4100 && grown[5..].iter().all(|&b| b == 0), "a grow reads zeros");
    println!("appended, cut to 5 and grown to 4100");

    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    File::create("big.bin").expect("made").write_all(&big).expect("written");
    assert!(fs::read("big.bin").expect("read") == big, "the bytes came back");
    assert_eq!(fs::metadata("big.bin").expect("stated").len(), 300_000);
    println!("300000 bytes written, read back and stated");

    let mut sparse = File::create("sparse.bin").expect("made");
    sparse.seek(SeekFrom::Start(70_000)).expect("sought past the end");
    sparse.write_all(&big[..100_000]).expect("written across buffers");
    let back = fs::read("sparse.bin").expect("read");
    assert!(back.len() == 170_000 && back[..70_000].iter().all(|&b| b == 0), "zeros before the write");
    assert!(back[70_000..] == big[..100_000], "the bytes, from 70000");
    println!("a write past the end, at 70000, grew the file to 170000");

    assert_eq!(File::create_new("big.bin").map_err(|e| e.kind()).err(), Some(ErrorKind::AlreadyExists));
    File::create_new("fresh.txt").expect("made new");
    println!("create_new refused a taken name, and made a fresh one");

    fs::rename("notes.txt", "renamed.txt").expect("renamed");
    assert_eq!(fs::metadata("notes.txt").map_err(|e| e.kind()).err(), Some(ErrorKind::NotFound));
    assert_eq!(fs::copy("big.bin", "copy.bin").expect("copied"), 300_000);
    assert!(fs::read("copy.bin").expect("read") == big, "the copy is the file");
    println!("renamed, and copied 300000 bytes");

    fs::create_dir("sub").expect("made");
    fs::write("sub/inner.txt", b"inside").expect("written");
    let mut listed: Vec<(String, bool, u64)> = fs::read_dir(".")
        .expect("listed")
        .map(|e| {
            let e = e.expect("an entry");
            let meta = e.metadata().expect("its metadata");
            (e.file_name().into_string().expect("a name"), e.file_type().expect("its type").is_dir(), meta.len())
        })
        .collect();
    listed.sort();
    for (name, dir, len) in &listed {
        println!("listed {name}{}", if *dir { "/".to_string() } else { format!(" {len}") });
    }

    let sub = fs::metadata("sub").expect("stated");
    assert!(sub.is_dir() && !sub.is_file());
    let made = fs::metadata("big.bin").expect("stated").modified().expect("its time");
    let age = SystemTime::now().duration_since(made).unwrap_or_default();
    assert!(age < Duration::from_secs(3600), "made {age:?} ago");
    println!("stated a directory, and a file made within the hour");

    let canon = fs::canonicalize("sub/../copy.bin").expect("canonical");
    assert_eq!(canon, Path::new("/system/std-files/copy.bin"));
    assert_eq!(
        File::open("sub").expect("opened").read(&mut [0; 4]).map_err(|e| e.kind()).err(),
        Some(ErrorKind::IsADirectory)
    );
    println!("canonical: {}", canon.display());

    assert_eq!(fs::remove_dir("sub").map_err(|e| e.kind()).err(), Some(ErrorKind::DirectoryNotEmpty));
    fs::remove_file("sub/inner.txt").expect("removed");
    fs::remove_dir("sub").expect("removed");
    fs::remove_file("fresh.txt").expect("removed");
    std::env::set_current_dir("..").expect("moved out");
    fs::remove_dir_all("std-files").expect("removed whole");
    assert!(!Path::new("/system/std-files").exists());
    println!("removed a file, a directory, and the whole tree");
}
