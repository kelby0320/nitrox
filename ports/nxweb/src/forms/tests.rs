use libpage::blitz_traits::net::{Bytes, Entry, EntryValue};

use super::*;

fn form(fields: &[(&str, &str)]) -> Body {
    let entries = fields.iter().map(|(name, value)| Entry { name: name.to_string(), value: EntryValue::from(*value) });
    Body::Form(FormData(entries.collect()))
}

fn text(body: Option<(String, Vec<u8>)>) -> (String, String) {
    let (kind, bytes) = body.unwrap();
    (kind, String::from_utf8(bytes).unwrap())
}

/// **Each `enctype` encodes the fields as the HTML standard says.**
#[test]
fn each_enctype_encodes_the_fields_as_the_standard_says() {
    let fields = form(&[("q", "a b"), ("x", "&=")]);
    let url = text(encoded(&fields, Some(URLENCODED)));
    assert_eq!(url, (URLENCODED.to_string(), String::from("q=a+b&x=%26%3D")));
    assert_eq!(text(encoded(&fields, None)), url, "URL-encoded unless named otherwise");
    let plain = text(encoded(&fields, Some("text/plain")));
    assert_eq!(plain, (String::from("text/plain"), String::from("q=a b\r\nx=&=\r\n")));
    let (kind, body) = text(encoded(&fields, Some("multipart/form-data")));
    assert_eq!(kind, "multipart/form-data; boundary=nxweb-boundary");
    assert_eq!(
        body,
        "--nxweb-boundary\r\nContent-Disposition: form-data; name=\"q\"\r\n\r\na b\r\n\
         --nxweb-boundary\r\nContent-Disposition: form-data; name=\"x\"\r\n\r\n&=\r\n--nxweb-boundary--\r\n"
    );
}

/// **A multipart boundary is one no field holds**, and a name's quote and line ends are escaped.
#[test]
fn a_multipart_boundary_is_one_no_field_holds() {
    let fields = form(&[("say\"\r\n", "--nxweb-boundary and nxweb-boundary-")]);
    let (kind, body) = text(encoded(&fields, Some("multipart/form-data")));
    assert_eq!(kind, "multipart/form-data; boundary=nxweb-boundary--");
    assert!(body.contains("name=\"say%22%0D%0A\""), "{body}");
}

/// **Bytes are sent as they are, and no body is none.**
#[test]
fn bytes_are_sent_as_they_are_and_no_body_is_none() {
    let bytes = Body::Bytes(Bytes::from_static(b"\x00\x01"));
    assert_eq!(encoded(&bytes, Some("application/x-thing")), Some((String::from("application/x-thing"), vec![0, 1])));
    assert_eq!(encoded(&Body::Empty, Some(URLENCODED)), None);
}
