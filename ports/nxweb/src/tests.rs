use super::*;

/// **Flags first, then at most one URL.**
#[test]
fn flags_come_first_then_at_most_one_url() {
    let parse = |v: &[&str]| parse(v.iter().map(|s| s.to_string()).collect());
    assert_eq!(parse(&[]), Ok(Args::default()));
    let all = parse(&["--report", "--simd", "avx2", "example.com"]).unwrap();
    let url = Some(String::from("example.com"));
    assert_eq!(all, Args { simd: Some(String::from("avx2")), report: true, url, no_scripts: false });
    assert!(parse(&["--no-scripts"]).unwrap().no_scripts);
    for wrong in [&["a", "b"][..], &["--simd"], &["--zoom", "x"], &["--simd", "avx2", "a", "b"]] {
        assert!(parse(wrong).is_err(), "{wrong:?}");
    }
}
