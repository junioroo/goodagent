//! Reads server-sent events: `event:` and `data:` lines, one event per blank line.

use std::io::BufRead;

pub struct Event {
    /// "message" when the server names no event type.
    pub kind: String,
    pub data: String,
}

pub struct Events<R> {
    reader: R,
}

impl<R: BufRead> Events<R> {
    pub fn new(reader: R) -> Self {
        Self { reader }
    }
}

impl<R: BufRead> Iterator for Events<R> {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        let mut kind = String::new();
        let mut data: Vec<String> = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            let read = self.reader.read_line(&mut line).ok()?;
            let text = line.trim_end_matches(['\r', '\n']);
            if read == 0 || text.is_empty() {
                if !data.is_empty() {
                    return Some(event(kind, data));
                }
                if read == 0 {
                    return None;
                }
                continue;
            }
            if let Some(value) = field(text, "event") {
                kind = value.to_string();
            } else if let Some(value) = field(text, "data") {
                data.push(value.to_string());
            }
        }
    }
}

fn event(kind: String, data: Vec<String>) -> Event {
    let kind = if kind.is_empty() {
        "message".to_string()
    } else {
        kind
    };
    Event {
        kind,
        data: data.join("\n"),
    }
}

/// The value of `name: value`, without the one optional space after the colon.
fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let value = line.strip_prefix(name)?.strip_prefix(':')?;
    Some(value.strip_prefix(' ').unwrap_or(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_split_on_blank_lines_and_join_data_lines() {
        let stream =
            ": comment\nevent: endpoint\ndata: /messages?id=1\n\ndata: {\"a\":\ndata: 1}\r\n\r\n";
        let events: Vec<Event> = Events::new(stream.as_bytes()).collect();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, "endpoint");
        assert_eq!(events[0].data, "/messages?id=1");
        assert_eq!(events[1].kind, "message");
        assert_eq!(events[1].data, "{\"a\":\n1}");
    }

    #[test]
    fn a_last_event_without_a_blank_line_still_counts() {
        let events: Vec<Event> = Events::new("data: x".as_bytes()).collect();
        assert_eq!(events[0].data, "x");
    }
}
