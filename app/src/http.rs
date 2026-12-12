//! The little HTTP the daemon needs: HTTP/1.0 over loopback, so no chunked bodies and no TLS.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Artwork is some hundred kilobytes; this stops a wrong server from filling the memory.
const MAX_BODY: usize = 8 << 20;
const MAX_HEAD: usize = 16 << 10;
const MAX_LINE: u64 = 64 << 10;

#[derive(Debug)]
pub struct Head {
    pub status: u16,
    pub etag: Option<String>,
    pub content_length: Option<usize>,
}

impl Head {
    /// The artwork revision the daemon puts in its `ETag`, as `"7"`.
    pub fn revision(&self) -> Option<u64> {
        self.etag.as_deref()?.trim_matches('"').parse().ok()
    }
}

/// Reads the status line and headers, up to and including the blank line.
pub fn read_head(reader: &mut impl BufRead) -> Result<Head, String> {
    let mut line = String::new();
    let mut read = 0;
    let mut head = None;
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take(MAX_LINE)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        read += n;
        if n == 0 || read > MAX_HEAD {
            return Err("no complete HTTP header".into());
        }
        let text = line.trim_end();
        match &mut head {
            None => {
                let status = text.split_whitespace().nth(1).and_then(|s| s.parse().ok());
                if !text.starts_with("HTTP/") || status.is_none() {
                    return Err(format!("not an HTTP status line: {text:.40}"));
                }
                head = Some(Head {
                    status: status.unwrap_or_default(),
                    etag: None,
                    content_length: None,
                });
            }
            Some(_) if text.is_empty() => return Ok(head.expect("set on the first line")),
            Some(head) => {
                if let Some((name, value)) = text.split_once(':') {
                    let value = value.trim();
                    match name.to_ascii_lowercase().as_str() {
                        "etag" => head.etag = Some(value.to_owned()),
                        "content-length" => head.content_length = value.parse().ok(),
                        _ => {}
                    }
                }
            }
        }
    }
}

pub struct SseEvent {
    pub name: Option<String>,
    pub data: String,
}

/// Server-sent events from any reader. Comment lines and events without data are skipped.
pub struct Sse<R> {
    reader: R,
}

impl<R: BufRead> Sse<R> {
    pub fn new(reader: R) -> Self {
        Self { reader }
    }

    /// The next event, or `None` when the stream ends.
    pub fn next(&mut self) -> io::Result<Option<SseEvent>> {
        let (mut name, mut data) = (None, Vec::new());
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.reader.by_ref().take(MAX_LINE).read_line(&mut line)?;
            if n == 0 {
                return Ok(None);
            }
            let text = line.trim_end_matches(['\r', '\n']);
            if text.is_empty() {
                if data.is_empty() {
                    name = None;
                    continue;
                }
                return Ok(Some(SseEvent {
                    name,
                    data: data.join("\n"),
                }));
            }
            let Some((field, value)) = text.split_once(':') else {
                continue;
            };
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => name = Some(value.to_owned()),
                "data" => data.push(value.to_owned()),
                _ => {}
            }
        }
    }
}

/// Sends `GET path` and returns the parsed head with the connection, positioned at the body.
pub fn open(
    addr: &str,
    path: &str,
    timeout: Duration,
) -> Result<(Head, BufReader<TcpStream>), String> {
    send(
        addr,
        &format!("GET {path} HTTP/1.0\r\nHost: {addr}\r\n\r\n"),
        timeout,
    )
}

/// Posts `json` to `path` and returns the head of the answer.
pub fn post(addr: &str, path: &str, json: &str, timeout: Duration) -> Result<Head, String> {
    let request = format!(
        "POST {path} HTTP/1.0\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
        json.len()
    );
    send(addr, &request, timeout).map(|(head, _)| head)
}

fn send(
    addr: &str,
    request: &str,
    timeout: Duration,
) -> Result<(Head, BufReader<TcpStream>), String> {
    let target = addr
        .to_socket_addrs()
        .map_err(|e| format!("{addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("{addr}: no address"))?;
    let mut stream =
        TcpStream::connect_timeout(&target, timeout).map_err(|e| format!("{addr}: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(|e| e.to_string())?;
    // One write, so the request leaves as one segment.
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader)?;
    Ok((head, reader))
}

/// A whole response: head and body.
pub fn get(addr: &str, path: &str, timeout: Duration) -> Result<(Head, Vec<u8>), String> {
    let (head, mut reader) = open(addr, path, timeout)?;
    let mut body = Vec::new();
    reader
        .by_ref()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() > MAX_BODY {
        return Err(format!("{path}: body over {MAX_BODY} bytes"));
    }
    if head.content_length.is_some_and(|n| n != body.len()) {
        return Err(format!("{path}: body cut off"));
    }
    Ok((head, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Answers one connection with `response`, then closes it. Returns the address.
    fn serve_once(response: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 512];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(&response);
        });
        addr
    }

    #[test]
    fn a_head_is_parsed() {
        let mut raw: &[u8] =
            b"HTTP/1.0 200 OK\r\nContent-Type: image/jpeg\r\netag: \"7\"\r\nContent-Length: 5\r\n\r\nbody";
        let head = read_head(&mut raw).unwrap();
        assert_eq!(head.status, 200);
        assert_eq!(head.content_length, Some(5));
        assert_eq!(head.revision(), Some(7));
        assert_eq!(raw, b"body");
    }

    #[test]
    fn a_bad_head_is_an_error() {
        assert!(read_head(&mut &b"garbage\r\n\r\n"[..]).is_err());
        assert!(read_head(&mut &b""[..]).is_err());
        let endless = std::io::repeat(b'x').take(1 << 20);
        assert!(read_head(&mut std::io::BufReader::new(endless)).is_err());
    }

    #[test]
    fn sse_events_are_split_on_blank_lines() {
        let stream = b": keepalive\n\ndata: {\"a\":1}\n\nevent: audio\ndata: one\ndata: two\n\ndata:no-space\r\n\r\n";
        let mut sse = Sse::new(&stream[..]);
        let first = sse.next().unwrap().unwrap();
        assert_eq!((first.name, first.data.as_str()), (None, "{\"a\":1}"));
        let second = sse.next().unwrap().unwrap();
        assert_eq!(second.name.as_deref(), Some("audio"));
        assert_eq!(second.data, "one\ntwo");
        assert_eq!(sse.next().unwrap().unwrap().data, "no-space");
        assert!(sse.next().unwrap().is_none());
    }

    #[test]
    fn post_sends_the_body_with_its_length() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let n = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        let head = post(&addr, "/x", r#"{"a":1}"#, Duration::from_secs(2)).unwrap();
        assert_eq!(head.status, 200);
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /x HTTP/1.0\r\n"), "{request}");
        assert!(request.contains("Content-Length: 7\r\n"), "{request}");
        assert!(request.ends_with("\r\n\r\n{\"a\":1}"), "{request}");
    }

    #[test]
    fn get_returns_the_head_and_the_body() {
        let addr = serve_once(b"HTTP/1.0 200 OK\r\nContent-Length: 4\r\n\r\nbody".to_vec());
        let (head, body) = get(&addr, "/x", Duration::from_secs(2)).unwrap();
        assert_eq!((head.status, body), (200, b"body".to_vec()));
    }

    #[test]
    fn a_body_over_the_cap_is_an_error() {
        let mut response = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
        response.resize(response.len() + MAX_BODY + 1, 0);
        let addr = serve_once(response);
        assert!(get(&addr, "/x", Duration::from_secs(5)).is_err());
    }

    #[test]
    fn a_cut_off_body_is_an_error() {
        let addr = serve_once(b"HTTP/1.0 200 OK\r\nContent-Length: 10\r\n\r\nshort".to_vec());
        assert!(get(&addr, "/x", Duration::from_secs(2)).is_err());
    }

    /// A head of exactly `total` bytes: a status line, one padding header and the blank line.
    fn head_of(total: usize) -> Vec<u8> {
        let mut head = b"HTTP/1.0 200 OK\r\nx-pad: ".to_vec();
        let tail = b"\r\n\r\n";
        head.resize(total - tail.len(), b'a');
        head.extend_from_slice(tail);
        assert_eq!(head.len(), total);
        head
    }

    #[test]
    fn a_head_may_be_16_kib_and_not_a_byte_more() {
        assert!(read_head(&mut &head_of(MAX_HEAD)[..]).is_ok());
        assert!(read_head(&mut &head_of(MAX_HEAD + 1)[..]).is_err());
    }

    #[test]
    fn many_short_headers_add_up_to_too_much() {
        let mut raw = b"HTTP/1.0 200 OK\r\n".to_vec();
        for _ in 0..1000 {
            raw.extend_from_slice(b"x-n: 0123456789012345678901234567890\r\n");
        }
        raw.extend_from_slice(b"\r\n");
        assert!(raw.len() > MAX_HEAD);
        assert!(read_head(&mut &raw[..]).is_err());
    }

    #[test]
    fn a_head_that_ends_before_its_blank_line_is_an_error() {
        assert!(read_head(&mut &b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n"[..]).is_err());
        assert!(read_head(&mut &b"HTTP/1.0 200 OK\r\n"[..]).is_err());
    }

    #[test]
    fn a_status_line_needs_both_the_protocol_and_a_number() {
        assert!(
            read_head(&mut &b"HTTP/1.0 abc OK\r\n\r\n"[..]).is_err(),
            "no number"
        );
        assert!(
            read_head(&mut &b"HTTP/1.0\r\n\r\n"[..]).is_err(),
            "no status at all"
        );
        assert!(
            read_head(&mut &b"FOO/1.0 200 OK\r\n\r\n"[..]).is_err(),
            "not HTTP"
        );
        assert_eq!(
            read_head(&mut &b"HTTP/1.1 404 Not Found\r\n\r\n"[..])
                .unwrap()
                .status,
            404
        );
    }

    #[test]
    fn a_body_may_be_exactly_the_cap_and_not_a_byte_more() {
        let mut response = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
        response.resize(response.len() + MAX_BODY, 0);
        let (_, body) = get(&serve_once(response), "/x", Duration::from_secs(10)).unwrap();
        assert_eq!(body.len(), MAX_BODY);
    }
}
