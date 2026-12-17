//! A form's fields as the body a `POST` carries, in the encoding its `enctype` names.

use libpage::blitz_traits::net::{Body, FormData};

const URLENCODED: &str = "application/x-www-form-urlencoded";

/// The type and bytes of the body `body` is, encoded as `content_type` names; `None` for no body.
pub fn encoded(body: &Body, content_type: Option<&str>) -> Option<(String, Vec<u8>)> {
    match body {
        Body::Empty => None,
        Body::Bytes(bytes) => Some((content_type.unwrap_or("application/octet-stream").to_string(), bytes.to_vec())),
        Body::Form(form) => Some(match content_type.unwrap_or(URLENCODED) {
            "multipart/form-data" => multipart(form),
            "text/plain" => (String::from("text/plain"), plain(form)),
            _ => (String::from(URLENCODED), urlencoded(form)),
        }),
    }
}

fn urlencoded(form: &FormData) -> Vec<u8> {
    let pairs = form.iter().map(|entry| (entry.name.as_str(), entry.value.as_ref()));
    form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish().into_bytes()
}

fn plain(form: &FormData) -> Vec<u8> {
    form.iter().map(|entry| format!("{}={}\r\n", entry.name, entry.value.as_ref())).collect::<String>().into_bytes()
}

/// Each field a part, between boundaries no field holds: the boundary grows until none does.
fn multipart(form: &FormData) -> (String, Vec<u8>) {
    let mut boundary = String::from("nxweb-boundary");
    while form.iter().any(|entry| entry.name.contains(&boundary) || entry.value.as_ref().contains(&boundary)) {
        boundary.push('-');
    }
    let mut body = String::new();
    for entry in form.iter() {
        // The HTML standard's escapes for a name in a header's quotes.
        let name = entry.name.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
        body += &format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n");
        body += entry.value.as_ref();
        body += "\r\n";
    }
    body += &format!("--{boundary}--\r\n");
    (format!("multipart/form-data; boundary={boundary}"), body.into_bytes())
}

#[cfg(test)]
mod tests;
