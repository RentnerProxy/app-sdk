use hyper::header::{HeaderMap, HeaderValue};

/// The value of a header that is present exactly once. A repeated header is ambiguous, so it
/// counts as absent.
pub(crate) fn unique<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a HeaderValue> {
    let mut values = headers.get_all(name).iter();
    let value = values.next();
    values.next().is_none().then_some(value).flatten()
}

/// Whether a header is present once with the given media type, ignoring parameters and case.
pub(crate) fn has_media_type(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    unique(headers, name).is_some_and(|value| {
        value.to_str().is_ok_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case(expected))
        })
    })
}
