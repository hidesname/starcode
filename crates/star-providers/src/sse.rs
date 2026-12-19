//! Incremental Server-Sent Events parser (byte-oriented, tolerant of chunk boundaries that
//! split lines or UTF-8 sequences, and of `\r\n` / `\n` / `\r` line endings).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` field, if any.
    pub event: Option<String>,
    /// All `data:` lines joined with `\n`.
    pub data: String,
}

#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    data: Vec<String>,
    event: Option<String>,
    has_data: bool,
    /// A lone `\r` ended the previous chunk; swallow a following `\n`.
    pending_cr: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed raw bytes; returns every event completed by them.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut out = Vec::new();
        let mut bytes = chunk;
        if self.pending_cr {
            if let Some(b'\n') = bytes.first() {
                bytes = &bytes[1..];
            }
            self.pending_cr = false;
        }
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\n' || b == b'\r' {
                self.buf.extend_from_slice(&bytes[start..i]);
                let line = std::mem::take(&mut self.buf);
                self.handle_line(&line, &mut out);
                if b == b'\r' {
                    if i + 1 < bytes.len() {
                        if bytes[i + 1] == b'\n' {
                            i += 1;
                        }
                    } else {
                        self.pending_cr = true;
                    }
                }
                start = i + 1;
            }
            i += 1;
        }
        self.buf.extend_from_slice(&bytes[start..]);
        out
    }

    /// Convenience wrapper for string input.
    pub fn push_str(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.push(chunk.as_bytes())
    }

    /// Flush a trailing event that was not terminated by a blank line.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            self.handle_line(&line, &mut out);
        }
        self.dispatch(&mut out);
        out
    }

    fn handle_line(&mut self, line: &[u8], out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        let line = String::from_utf8_lossy(line);
        if line.starts_with(':') {
            return; // comment / keep-alive
        }
        let (field, value) = match line.find(':') {
            Some(idx) => {
                let v = &line[idx + 1..];
                (&line[..idx], v.strip_prefix(' ').unwrap_or(v))
            }
            None => (line.as_ref(), ""),
        };
        match field {
            "data" => {
                self.data.push(value.to_string());
                self.has_data = true;
            }
            "event" => self.event = Some(value.to_string()),
            _ => {} // id / retry / unknown
        }
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        if self.has_data {
            out.push(SseEvent { event: self.event.take(), data: self.data.join("\n") });
        }
        self.data.clear();
        self.event = None;
        self.has_data = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_events() {
        let mut p = SseParser::new();
        let ev = p.push_str("data: {\"a\":1}\n\ndata: [DONE]\n\n");
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].data, "{\"a\":1}");
        assert_eq!(ev[0].event, None);
        assert_eq!(ev[1].data, "[DONE]");
    }

    #[test]
    fn handles_split_chunks_and_named_events() {
        let mut p = SseParser::new();
        assert!(p.push_str("event: content_block_delta\nda").is_empty());
        assert!(p.push_str("ta: {\"x\":").is_empty());
        let ev = p.push_str("\"y\"}\n\n");
        assert_eq!(ev, vec![SseEvent { event: Some("content_block_delta".into()), data: "{\"x\":\"y\"}".into() }]);
    }

    #[test]
    fn handles_crlf_and_split_cr() {
        let mut p = SseParser::new();
        let mut ev = p.push_str("data: one\r");
        ev.extend(p.push_str("\n\r\ndata: two\r\n\r\n"));
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].data, "one");
        assert_eq!(ev[1].data, "two");
    }

    #[test]
    fn multi_line_data_comments_and_no_space() {
        let mut p = SseParser::new();
        let ev = p.push_str(": keep-alive\ndata:line1\ndata: line2\nid: 7\nretry: 100\n\n");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].data, "line1\nline2");
    }

    #[test]
    fn utf8_split_across_chunks() {
        let mut p = SseParser::new();
        let bytes = "data: héllo ✓\n\n".as_bytes();
        let (a, b) = bytes.split_at(8); // splits inside 'é'
        assert!(p.push(a).is_empty());
        let ev = p.push(b);
        assert_eq!(ev[0].data, "héllo ✓");
    }

    #[test]
    fn finish_flushes_unterminated_event() {
        let mut p = SseParser::new();
        assert!(p.push_str("data: tail").is_empty());
        let ev = p.finish();
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].data, "tail");
        assert!(p.finish().is_empty());
    }

    #[test]
    fn blank_lines_without_data_dispatch_nothing() {
        let mut p = SseParser::new();
        assert!(p.push_str("\n\nevent: ping\n\n").is_empty());
    }
}
