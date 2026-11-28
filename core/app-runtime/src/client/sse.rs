use std::collections::VecDeque;

use rentnerproxy_app_contracts::MAX_JSON_BYTES;

use super::EventError;

/// Room for a field name such as `data: ` and a trailing carriage return on one line.
const MAX_LINE_BYTES: usize = MAX_JSON_BYTES + 16;
const BOM: &[u8] = b"\xef\xbb\xbf";

/// Decodes the data of Server-Sent Events from the bytes of a stream.
///
/// Lines end with CR, LF or CRLF. A CR completes its line at once, so an event is not held back
/// on an idle stream; an LF that follows it, also in the next chunk, is skipped. The data lines
/// of an event are joined with LF. Comments and other fields carry no data; the cursor is part
/// of the event data. An event over the JSON size limit, a line that could never fit, and
/// invalid UTF-8 are rejected however the chunks split, because an incomplete line counts as it
/// will once complete. A leading byte order mark is skipped.
#[derive(Default)]
pub(super) struct SseDecoder {
    /// The bytes of the stream start until they can no longer begin a byte order mark.
    start: Option<Vec<u8>>,
    started: bool,
    /// The incomplete current line, and how much of it is known to be valid UTF-8.
    line: Vec<u8>,
    valid: usize,
    skip_lf: bool,
    /// The joined data of the current event, and whether it has a data line yet.
    data: Vec<u8>,
    has_data: bool,
}

impl SseDecoder {
    /// Add one chunk. Events completed before a failure are still queued, in order.
    pub(super) fn push(
        &mut self,
        chunk: &[u8],
        events: &mut VecDeque<String>,
    ) -> Result<(), EventError> {
        if !self.started {
            let start = self.start.get_or_insert_with(Vec::new);
            start.extend_from_slice(chunk);
            if start.len() < BOM.len() && BOM.starts_with(start) {
                return Ok(());
            }
            self.started = true;
            let start = self.start.take().unwrap_or_default();
            let bytes = start.strip_prefix(BOM).unwrap_or(&start);
            return self.lines(bytes, events);
        }
        self.lines(chunk, events)
    }

    /// End the stream. Data after the last blank line is no event; a stream that ends inside a
    /// UTF-8 sequence carries an undecodable event.
    pub(super) fn finish(&mut self, events: &mut VecDeque<String>) -> Result<(), EventError> {
        if let Some(start) = self.start.take() {
            self.started = true;
            self.lines(&start, events)?;
        }
        self.check_line()?;
        if self.valid != self.line.len() {
            return Err(EventError::InvalidUtf8);
        }
        Ok(())
    }

    fn lines(&mut self, mut bytes: &[u8], events: &mut VecDeque<String>) -> Result<(), EventError> {
        while let Some((&first, rest)) = bytes.split_first() {
            if self.skip_lf {
                self.skip_lf = false;
                if first == b'\n' {
                    bytes = rest;
                    continue;
                }
            }
            let Some(end) = bytes
                .iter()
                .position(|&byte| byte == b'\r' || byte == b'\n')
            else {
                self.line.extend_from_slice(bytes);
                break;
            };
            self.line.extend_from_slice(&bytes[..end]);
            self.check_line()?;
            // A line break never ends a UTF-8 sequence, so the line must decode completely.
            if self.valid != self.line.len() {
                return Err(EventError::InvalidUtf8);
            }
            let line = std::mem::take(&mut self.line);
            self.valid = 0;
            self.dispatch(&line, events)?;
            self.skip_lf = bytes[end] == b'\r';
            bytes = &bytes[end + 1..];
        }
        self.check_line()?;
        if self.data.len() + self.data_bytes(&self.line) > MAX_JSON_BYTES {
            return Err(EventError::Oversized);
        }
        Ok(())
    }

    /// Validate the new bytes of the current line and bound its length.
    fn check_line(&mut self) -> Result<(), EventError> {
        if self.line.len() > MAX_LINE_BYTES {
            return Err(EventError::Oversized);
        }
        match std::str::from_utf8(&self.line[self.valid..]) {
            Ok(_) => self.valid = self.line.len(),
            // An incomplete sequence at the end may still be completed by the next chunk.
            Err(error) if error.error_len().is_none() => self.valid += error.valid_up_to(),
            Err(_) => return Err(EventError::InvalidUtf8),
        }
        Ok(())
    }

    /// The bytes a `data:` line adds to its event: the value, plus the LF that joins it.
    fn data_bytes(&self, line: &[u8]) -> usize {
        data_value(line).map_or(0, |value| value.len() + usize::from(self.has_data))
    }

    fn dispatch(&mut self, line: &[u8], events: &mut VecDeque<String>) -> Result<(), EventError> {
        if line.is_empty() {
            if self.has_data {
                let data = String::from_utf8(std::mem::take(&mut self.data))
                    .map_err(|_| EventError::InvalidUtf8)?;
                events.push_back(data);
            }
            self.data.clear();
            self.has_data = false;
        } else if let Some(value) = data_value(line) {
            if self.data.len() + self.data_bytes(line) > MAX_JSON_BYTES {
                return Err(EventError::Oversized);
            }
            if self.has_data {
                self.data.push(b'\n');
            }
            self.data.extend_from_slice(value);
            self.has_data = true;
        }
        Ok(())
    }
}

fn data_value(line: &[u8]) -> Option<&[u8]> {
    let value = line.strip_prefix(b"data:")?;
    Some(value.strip_prefix(b" ").unwrap_or(value))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use rentnerproxy_app_contracts::MAX_JSON_BYTES;

    use super::{EventError, SseDecoder};

    fn decode(chunks: &[&[u8]]) -> (Vec<String>, Result<(), EventError>) {
        let mut decoder = SseDecoder::default();
        let mut events = VecDeque::new();
        let outcome = chunks
            .iter()
            .try_for_each(|chunk| decoder.push(chunk, &mut events))
            .and_then(|()| decoder.finish(&mut events));
        (events.into(), outcome)
    }

    /// Every way to split `bytes` into two chunks.
    fn splits(bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
        (0..=bytes.len()).map(move |index| bytes.split_at(index))
    }

    #[test]
    fn lines_end_with_cr_lf_or_crlf_however_the_chunks_split() {
        let lf = b"id: 1\ndata: one\n\n: keepalive\ndata: two\ndata: lines\n\n".to_vec();
        let cr: Vec<u8> = lf
            .iter()
            .map(|&b| if b == b'\n' { b'\r' } else { b })
            .collect();
        let crlf = String::from_utf8(lf.clone())
            .unwrap()
            .replace('\n', "\r\n")
            .into_bytes();
        for stream in [lf, cr, crlf] {
            for (first, second) in splits(&stream) {
                assert_eq!(
                    decode(&[first, second]),
                    (vec!["one".to_owned(), "two\nlines".to_owned()], Ok(()))
                );
            }
        }
    }

    #[test]
    fn a_cr_completes_an_event_without_waiting_for_more_bytes() {
        let mut decoder = SseDecoder::default();
        let mut events = VecDeque::new();
        decoder.push(b"data: one\r\r", &mut events).unwrap();
        assert_eq!(events, ["one"]);
        // The LF of a CRLF split across chunks is not a second, empty line.
        decoder.push(b"data: two\r", &mut events).unwrap();
        decoder.push(b"\ndata: three\r", &mut events).unwrap();
        decoder.push(b"\n\r", &mut events).unwrap();
        assert_eq!(events, ["one", "two\nthree"]);
    }

    #[test]
    fn data_after_the_last_blank_line_and_other_fields_are_no_event() {
        assert_eq!(
            decode(&[b"event: x\nid: 7\nretry: 1\ndata\n\ndata: open"]),
            (vec![], Ok(()))
        );
        assert_eq!(decode(&[b"data:x\ndata:  y\n\n"]).0, ["x\n y"]);
    }

    #[test]
    fn a_leading_byte_order_mark_is_skipped_once() {
        let stream = b"\xef\xbb\xbfdata: one\n\n\xef\xbb\xbfdata: two\n\n";
        for (first, second) in splits(stream) {
            let (events, outcome) = decode(&[first, second]);
            assert_eq!(outcome, Ok(()));
            assert_eq!(events, ["one"]);
        }
    }

    #[test]
    fn an_event_at_the_size_limit_is_accepted_however_its_line_splits() {
        let value = "x".repeat(MAX_JSON_BYTES);
        for stream in [
            format!("data: {value}\n\n"),
            format!("data: {value}\r\n\r\n"),
        ] {
            let bytes = stream.as_bytes();
            for index in [0, 6, bytes.len() / 2, bytes.len() - 3, bytes.len()] {
                let (first, second) = bytes.split_at(index);
                let (events, outcome) = decode(&[first, second]);
                assert_eq!(outcome, Ok(()));
                assert_eq!(events.len(), 1);
            }
        }
    }

    #[test]
    fn an_oversized_event_is_rejected_before_it_completes() {
        let value = "x".repeat(MAX_JSON_BYTES + 1);
        let mut decoder = SseDecoder::default();
        let mut events = VecDeque::new();
        let line = format!("data: {value}");
        assert_eq!(
            decoder.push(line.as_bytes(), &mut events),
            Err(EventError::Oversized)
        );
        // Joined data lines count their separator.
        let half = "x".repeat(MAX_JSON_BYTES / 2);
        let joined = format!("data: {half}\ndata: {half}\n\n");
        assert_eq!(decode(&[joined.as_bytes()]).1, Err(EventError::Oversized));
        // A line that could never fit is rejected even without data.
        let comment = format!(":{}", "x".repeat(MAX_JSON_BYTES + 16));
        assert_eq!(decode(&[comment.as_bytes()]).1, Err(EventError::Oversized));
    }

    #[test]
    fn events_before_a_failing_line_are_still_delivered() {
        let value = "x".repeat(MAX_JSON_BYTES + 1);
        let stream = format!("data: one\n\ndata: {value}\n\n");
        assert_eq!(
            decode(&[stream.as_bytes()]),
            (vec!["one".to_owned()], Err(EventError::Oversized))
        );
    }

    #[test]
    fn invalid_or_truncated_utf8_is_final() {
        let invalid: &[u8] = b"data: {\"x\":\"\xff\"}\n\n";
        for (first, second) in splits(invalid) {
            assert_eq!(
                decode(&[first, second]),
                (vec![], Err(EventError::InvalidUtf8))
            );
        }
        // A split multibyte sequence decodes; one cut off by the end of the stream does not.
        let text = "data: \u{e4}\n\n".as_bytes();
        for (first, second) in splits(text) {
            assert_eq!(
                decode(&[first, second]),
                (vec!["\u{e4}".to_owned()], Ok(()))
            );
        }
        assert_eq!(
            decode(&[b"data: {\"x\":\"", b"\xc3"]),
            (vec![], Err(EventError::InvalidUtf8))
        );
        assert_eq!(
            decode(&[b"\xef\xbb"]),
            (vec![], Err(EventError::InvalidUtf8))
        );
        // A line break inside a sequence is invalid too.
        assert_eq!(
            decode(&[b"data: \xc3\n\n"]),
            (vec![], Err(EventError::InvalidUtf8))
        );
        assert_eq!(
            decode(&[b": \xff\n"]),
            (vec![], Err(EventError::InvalidUtf8))
        );
    }
}
