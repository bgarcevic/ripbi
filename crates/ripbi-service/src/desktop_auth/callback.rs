use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use oauth2::{AuthorizationCode, CsrfToken, url::form_urlencoded};

use super::{check_cancel, refused};
use crate::{Error, Result};

pub(super) struct Listener {
    socket: TcpListener,
    host: String,
}

impl Listener {
    pub(super) fn bind() -> Result<Self> {
        let listen_error = |err| {
            Error::Auth(format!(
                "Could not listen locally for Microsoft sign-in: {err}"
            ))
        };
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(listen_error)?;
        socket.set_nonblocking(true).map_err(listen_error)?;
        let port = socket.local_addr().map_err(listen_error)?.port();
        Ok(Self {
            socket,
            host: format!("localhost:{port}"),
        })
    }

    pub(super) fn redirect_uri(&self) -> String {
        format!("http://{}/", self.host)
    }

    pub(super) fn wait(self, state: &CsrfToken, cancel: &AtomicBool) -> Result<AuthorizationCode> {
        let deadline = Instant::now() + Duration::from_secs(300);
        while Instant::now() < deadline {
            check_cancel(cancel)?;
            match self.socket.accept() {
                Ok((mut stream, _)) => {
                    if let Some(result) = self.receive(&mut stream, state) {
                        return result;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    return Err(Error::Auth(
                        "Could not receive the local Microsoft sign-in response.".into(),
                    ));
                }
            }
        }
        Err(Error::Timeout("Microsoft sign-in".into()))
    }

    fn receive(
        &self,
        stream: &mut TcpStream,
        state: &CsrfToken,
    ) -> Option<Result<AuthorizationCode>> {
        stream.set_nonblocking(false).ok()?;
        stream
            .set_write_timeout(Some(Duration::from_millis(300)))
            .ok()?;
        let reader = CallbackStream {
            socket: stream,
            deadline: Instant::now() + Duration::from_secs(1),
        };
        let result = read_form(reader, &self.host).and_then(|body| parse_callback(&body, state));
        let (status, message) = match &result {
            Some(Ok(_)) => (
                "200 OK",
                "Return to ripbi to finish signing in. You may close this tab.",
            ),
            Some(Err(_)) => (
                "200 OK",
                "Microsoft sign-in did not finish. Return to ripbi for details.",
            ),
            None => (
                "400 Bad Request",
                "This request does not match the current ripbi sign-in.",
            ),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}",
            message.len()
        );
        result
    }
}

// Share one deadline across headers and body, even if they arrive a byte at a time.
struct CallbackStream<'a> {
    socket: &'a mut TcpStream,
    deadline: Instant,
}

impl Read for CallbackStream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.socket.set_read_timeout(Some(remaining))?;
        self.socket.read(buf)
    }
}

const HEADER_LIMIT: u64 = 32 * 1024;
const FORM_LIMIT: usize = 32 * 1024;

fn read_form(stream: impl Read, host: &str) -> Option<Vec<u8>> {
    let mut reader = BufReader::new(stream);
    let mut headers = reader.by_ref().take(HEADER_LIMIT);
    let mut line = String::new();
    headers.read_line(&mut line).ok()?;
    if line != "POST / HTTP/1.1\r\n" {
        return None;
    }
    let mut host_seen = false;
    let mut form_type_seen = false;
    let mut length = None;
    loop {
        line.clear();
        headers.read_line(&mut line).ok()?;
        let line = line.strip_suffix("\r\n")?;
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        if name.is_empty()
            || name
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return None;
        }
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if host_seen || !value.eq_ignore_ascii_case(host) {
                return None;
            }
            host_seen = true;
        } else if name.eq_ignore_ascii_case("content-type") {
            let media_type = value.split(';').next()?.trim();
            if form_type_seen
                || !media_type.eq_ignore_ascii_case("application/x-www-form-urlencoded")
            {
                return None;
            }
            form_type_seen = true;
        } else if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            length = Some(value.parse::<usize>().ok()?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
    }
    let length = length?;
    if !host_seen || !form_type_seen || !(1..=FORM_LIMIT).contains(&length) {
        return None;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(body)
}

fn parse_callback(body: &[u8], expected_state: &CsrfToken) -> Option<Result<AuthorizationCode>> {
    // The form decoder tolerates malformed escapes. Discard these callbacks.
    let mut bytes = body.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte == b'%' && !(bytes.next()?.is_ascii_hexdigit() && bytes.next()?.is_ascii_hexdigit())
        {
            return None;
        }
    }
    let mut state = None;
    let mut code = None;
    let mut error = None;
    let mut description = None;
    for (name, value) in form_urlencoded::parse(body) {
        let field = match name.as_ref() {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            "error_description" => &mut description,
            _ => continue,
        };
        if field.replace(value).is_some() {
            return None;
        }
    }
    if &CsrfToken::new(state?.into_owned()) != expected_state {
        return None;
    }
    match (code, error) {
        (Some(code), None)
            if !code.is_empty() && code.bytes().all(|b| (0x20..=0x7e).contains(&b)) =>
        {
            Some(Ok(AuthorizationCode::new(code.into_owned())))
        }
        (None, Some(error)) => Some(Err(refused(&error, description.as_deref()))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_state_and_form_encoded_code_can_finish_the_prompt() {
        let body = b"state=ours&code=sample%2Bcode%2Fmore";
        let headers = format!(
            "POST / HTTP/1.1\r\nHost: localhost:42\r\nContent-Type: application/x-www-form-urlencoded; charset=UTF-8\r\nContent-Length: {}\r\n\r\n",
            body.len(),
        );
        // The delimiter and body can arrive in separate reads from the browser.
        let parts = headers
            .trim_end_matches('\n')
            .as_bytes()
            .chain(&b"\n"[..])
            .chain(&body[..]);
        let received = read_form(parts, "localhost:42").unwrap();
        let state = CsrfToken::new("ours".into());
        let code = parse_callback(&received, &state).unwrap().unwrap();
        assert_eq!(code.secret(), "sample+code/more");
    }

    #[test]
    fn invalid_or_mismatched_form_cannot_complete_sign_in() {
        let state = CsrfToken::new("ours".into());
        for form in [
            "state=stale&code=sample",
            "state=ours&state=ours&code=sample",
            "state=ours&code=first&code=second",
            "state=ours&error=access_denied&code=sample",
            "state=ours&code=",
            "state=ours&code=sample%2",
            "state=ours&code=sample%XX",
            "state=ours&code=sample%FF",
            "state=ours&code=sample%0D",
        ] {
            assert!(parse_callback(form.as_bytes(), &state).is_none());
        }
        let refused = parse_callback(b"state=ours&error=access_denied", &state).unwrap();
        assert!(matches!(refused, Err(Error::Auth(message)) if message.contains("denied")));
    }

    #[test]
    fn only_bounded_form_posts_to_the_loopback_redirect_are_accepted() {
        let valid = "POST / HTTP/1.1\r\nHost: localhost:42\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\na=b";
        for (from, to) in [
            ("POST /", "GET /"),
            ("POST / ", "POST /wrong "),
            ("Host: localhost:42", "Host: other:42"),
            (
                "Host: localhost:42",
                "Host: localhost:42\r\nHost: localhost:42",
            ),
            ("Content-Type:", "X-Content-Type:"),
            ("application/x-www-form-urlencoded", "text/plain"),
            (
                "Content-Length: 3",
                "Content-Length: 3\r\nContent-Length: 3",
            ),
            (
                "Content-Length: 3",
                "Transfer-Encoding: chunked\r\nContent-Length: 3",
            ),
            ("Content-Length: 3", "X-Content-Length: 3"),
            ("Content-Length: 3", "Content-Length: +3"),
            ("Content-Length: 3", "Content-Length: 32769"),
            ("a=b", "a="),
        ] {
            assert!(
                read_form(valid.replace(from, to).as_bytes(), "localhost:42").is_none(),
                "{to}"
            );
        }
        let oversized = valid.replace(
            "Host:",
            &format!("X-Pad: {}\r\nHost:", "a".repeat(32 * 1024)),
        );
        assert!(read_form(oversized.as_bytes(), "localhost:42").is_none());
    }
}
