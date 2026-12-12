use super::*;

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| String::from(*s)).collect()
}

#[test]
fn a_port_is_one_to_65535_in_digits() {
    assert_eq!(parse_port("65535"), Some(65535));
    assert_eq!(parse_port("65536"), None);
    assert_eq!(parse_port("1"), Some(1));
    assert_eq!(parse_port("0"), None);
    assert_eq!(parse_port(""), None);
    assert_eq!(parse_port("+80"), None);
    assert_eq!(parse_port("8 0"), None);
}

#[test]
fn host_and_port_split_at_the_last_colon() {
    assert_eq!(parse_host_port("10.0.2.2:7"), Some(("10.0.2.2", 7)));
    assert_eq!(parse_host_port("example.com:65535"), Some(("example.com", 65535)));
    assert_eq!(parse_host_port("example.com:65536"), None);
    assert_eq!(parse_host_port("example.com:0"), None);
    assert_eq!(parse_host_port("example.com"), None);
    assert_eq!(parse_host_port(":80"), None);
    assert_eq!(parse_host_port("example.com:"), None);
}

#[test]
fn a_server_has_a_port_or_53() {
    assert_eq!(parse_server("1.1.1.1"), Some(NetEndpoint { addr: [1, 1, 1, 1], port: 53 }));
    assert_eq!(parse_server("10.0.2.3:5353"), Some(NetEndpoint { addr: [10, 0, 2, 3], port: 5353 }));
    assert_eq!(parse_server("10.0.2.3:65535").map(|e| e.port), Some(65535));
    assert_eq!(parse_server("10.0.2.3:65536"), None);
    assert_eq!(parse_server("10.0.2.3:"), None);
    assert_eq!(parse_server("10.0.2"), None);
    assert_eq!(parse_server("256.0.0.1"), None);
    assert_eq!(parse_server("example.com"), None);
}

#[test]
fn a_count_is_one_to_a_thousand() {
    assert_eq!(parse_count("1"), Some(1));
    assert_eq!(parse_count("1000"), Some(1000));
    assert_eq!(parse_count("1001"), None);
    assert_eq!(parse_count("0"), None);
    assert_eq!(parse_count("-1"), None);
    assert_eq!(parse_count("4x"), None);
    assert_eq!(parse_count(""), None);
}

#[test]
fn a_flags_value_is_taken_from_either_spelling() {
    let (rest, v) = take_value(&argv(&["ping", "--count", "3", "host"]), "count").unwrap();
    assert_eq!((rest, v), (argv(&["ping", "--count", "host"]), Some(String::from("3"))));
    let (rest, v) = take_value(&argv(&["ping", "host", "--count=3"]), "count").unwrap();
    assert_eq!((rest, v), (argv(&["ping", "host", "--count"]), Some(String::from("3"))));
    let (rest, v) = take_value(&argv(&["ping", "host"]), "count").unwrap();
    assert_eq!((rest, v), (argv(&["ping", "host"]), None));
}

#[test]
fn a_flag_without_its_value_or_given_twice_is_refused() {
    assert!(take_value(&argv(&["ping", "host", "--count"]), "count").is_none());
    assert!(take_value(&argv(&["ping", "--count", "1", "--count", "2"]), "count").is_none());
    assert!(take_value(&argv(&["ping", "--count", "1", "--count=2"]), "count").is_none());
}

#[test]
fn what_follows_a_bare_double_dash_is_not_a_flag() {
    let (rest, v) = take_value(&argv(&["lookup", "--", "--server", "x"]), "server").unwrap();
    assert_eq!((rest, v), (argv(&["lookup", "--", "--server", "x"]), None));
}

#[test]
fn lines_keep_a_partial_until_its_newline_or_the_end() {
    let mut l = Lines::new();
    assert!(l.push(b"he").is_empty());
    assert_eq!(l.push(b"llo\nwor"), [b"hello".to_vec()]);
    assert_eq!(l.push(b"ld\n\nend"), [b"world".to_vec(), Vec::new()]);
    assert_eq!(l.finish(), Some(b"end".to_vec()));
    assert_eq!(l.finish(), None);
}

#[test]
fn a_stream_ending_on_a_newline_has_no_partial() {
    let mut l = Lines::new();
    assert_eq!(l.push(b"a\n"), [b"a".to_vec()]);
    assert_eq!(l.finish(), None);
}

#[test]
fn a_typed_stream_renders_a_row_a_line() {
    let schema = Schema::new().field("a", TypeTag::String, TypeModifiers::NONE).field(
        "b",
        TypeTag::Int,
        TypeModifiers::NULLABLE,
    );
    let mut w = TableWriter::new(Vec::<u8>::new());
    w.write_schema(StreamFlags::NONE, &schema).unwrap();
    w.write_row(&[Value::Str(String::from("x")), Value::Int(7)]).unwrap();
    w.write_row(&[Value::Str(String::from("y")), Value::Null]).unwrap();
    w.finish_with_status(0).unwrap();
    let bytes = w.into_sink();
    assert_eq!(render_lines(&bytes), Some(alloc::vec![String::from("x\t7"), String::from("y\t")]));
    assert_eq!(render_lines(b"not a stream"), None);
}

#[test]
fn a_lookups_refusal_is_said_by_its_error() {
    let e = |kerror| libnet::Error { kerror, code: 0 };
    assert_eq!(lookup_refusal("a.b", e(KError::NotFound)), "lookup: a.b: no such name");
    assert_eq!(lookup_refusal("a.b", e(KError::TimedOut)), "lookup: a.b: no server answered");
    assert_eq!(lookup_refusal("a.b", e(KError::IoError)), "lookup: a.b: the server failed to answer it");
    assert_eq!(lookup_refusal("a.b", e(KError::TooLarge)), "lookup: a.b: the name is too long");
    assert_eq!(lookup_refusal("a.b", e(KError::InvalidArgument)), "lookup: a.b: not a name");
    assert_eq!(lookup_refusal("a.b", e(KError::WouldBlock)), "lookup: too many lookups at once; try again");
    assert_eq!(lookup_refusal("a.b", e(KError::PeerClosed)), "lookup: a.b: the socket has closed");
}
