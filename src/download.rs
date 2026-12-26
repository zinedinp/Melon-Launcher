//! Downloads that a slow or shaky connection can finish: only silence times out, never the
//! transfer as a whole, and one that broke off goes on where it stopped.

use crate::cdn::{Progress, hex};
use sha2::Digest;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use ureq::RequestBuilder;
use ureq::http::{Response, header};
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};

/// For finding the server and for the connection with its TLS handshake, each.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest a transfer may stand still.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(60);
/// Tries in a row that bring nothing new.
const ATTEMPTS: u32 = 4;
/// The wait before the second try; it doubles with each further one.
const RETRY_WAIT: Duration = Duration::from_secs(1);
const REPORT_EVERY: Duration = Duration::from_millis(250);

/// How long a name lookup is used again.
const LOOKUP_KEPT: Duration = Duration::from_secs(300);

/// The agent every request goes through. Thousands of small files (a client's sounds, a Java
/// runtime) must cost a few name lookups and handshakes, not one each: so many lookups make a
/// home network's name server (a Pi-hole allows 1000 a minute) stop answering the whole
/// computer, and downloads fail with "Device or resource busy". Its connections are kept, more
/// per host than downloads run side by side, and its lookups too.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> =
        LazyLock::new(|| pooled(ureq::unversioned::resolver::DefaultResolver::default()));
    &AGENT
}

/// An agent that keeps its connections and `resolver`'s answers.
fn pooled(resolver: impl Resolver) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .max_idle_connections(32)
        .max_idle_connections_per_host(8)
        .build();
    ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::new(),
        Lookups {
            inner: resolver,
            kept: Mutex::new(HashMap::new()),
        },
    )
}

/// Name lookups, kept for [`LOOKUP_KEPT`]: ureq asks its resolver on every request, before it
/// looks for a kept connection. (`unversioned` is ureq's API outside its semver promise.)
struct Lookups<R> {
    inner: R,
    /// By scheme and host with port.
    kept: Mutex<HashMap<String, (ResolvedSocketAddrs, Instant)>>,
}

impl<R> std::fmt::Debug for Lookups<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lookups")
    }
}

impl<R: Resolver> Resolver for Lookups<R> {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let key = format!(
            "{}://{}",
            uri.scheme_str().unwrap_or_default(),
            uri.authority().map_or("", |a| a.as_str())
        );
        let kept = self
            .kept
            .lock()
            .ok()
            .and_then(|kept| kept.get(&key).cloned());
        if let Some((addrs, at)) = kept
            && at.elapsed() < LOOKUP_KEPT
        {
            return Ok(addrs);
        }
        let addrs = self.inner.resolve(uri, config, timeout)?;
        if let Ok(mut kept) = self.kept.lock() {
            kept.insert(key, (addrs.clone(), Instant::now()));
        }
        Ok(addrs)
    }
}

/// `request` with limits on silence instead of on its whole duration.
pub fn patient<B>(request: RequestBuilder<B>) -> RequestBuilder<B> {
    request
        .config()
        .timeout_resolve(Some(CONNECT_TIMEOUT))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(SILENCE_TIMEOUT))
        .timeout_per_write(Some(SILENCE_TIMEOUT))
        .build()
}

enum Failure {
    /// The connection's or the server's trouble: another try may do.
    Passing(String),
    Final(String),
}

/// Downloads `url` to `dest` through a `.part` file; with `expected`, the hex digest `D` of the
/// bytes has to match it. A refusal carries the start of the server's answer.
///
/// With `expected`, a download that failed keeps its `.part` file for the next one to go on from.
pub fn download_checked<D: Digest>(
    url: &str,
    user_agent: &str,
    dest: &Path,
    expected: Option<&str>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let part = dest.with_extension("part");
    if expected.is_none() {
        let _ = std::fs::remove_file(&part);
    }
    let mut from_before = size_of(&part) > 0;
    loop {
        let transfer = Transfer {
            url,
            user_agent,
            part: &part,
            checked: expected.is_some(),
            progress,
        };
        if let Err(error) = transfer.run() {
            if expected.is_none() {
                let _ = std::fs::remove_file(&part);
            }
            return Err(error);
        }
        let Some(expected) = expected else { break };
        let have = file_digest::<D>(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        if have.eq_ignore_ascii_case(expected) {
            break;
        }
        let _ = std::fs::remove_file(&part);
        // What an earlier download left may be of another file.
        if !std::mem::take(&mut from_before) {
            return Err(format!("hash mismatch (got {have})"));
        }
    }
    std::fs::rename(&part, dest).map_err(|e| format!("{}: {e}", dest.display()))
}

struct Transfer<'a> {
    url: &'a str,
    user_agent: &'a str,
    part: &'a Path,
    /// A hash decides at the end whether the pieces belong together.
    checked: bool,
    progress: &'a dyn Fn(Progress),
}

impl Transfer<'_> {
    /// Fills the part file, with new tries as long as they bring it further.
    fn run(&self) -> Result<(), String> {
        let mut etag = None;
        let mut furthest = size_of(self.part);
        let mut failed = 0;
        loop {
            let error = match self.receive(&mut etag) {
                Ok(()) => return Ok(()),
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Passing(error)) => error,
            };
            let have = size_of(self.part);
            if have > furthest {
                furthest = have;
                failed = 0;
            }
            failed += 1;
            if failed >= ATTEMPTS {
                return Err(error);
            }
            (self.progress)(Progress {
                line: format!("{error}, trying again..."),
                bytes: None,
            });
            std::thread::sleep(RETRY_WAIT * 2u32.pow(failed - 1));
        }
    }

    /// One request: the rest of the file if the server gives it, else the whole file.
    fn receive(&self, etag: &mut Option<String>) -> Result<(), Failure> {
        let have = if self.checked || etag.is_some() {
            size_of(self.part)
        } else {
            0
        };
        let mut request = agent()
            .get(self.url)
            .header(header::USER_AGENT, self.user_agent);
        if have > 0 {
            request = request.header(header::RANGE, format!("bytes={have}-"));
            if let Some(etag) = etag.as_deref() {
                request = request.header(header::IF_RANGE, etag);
            }
        }
        let mut response = patient(request)
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .map_err(|e| Failure::Passing(e.to_string()))?;
        let status = response.status();
        if status.as_u16() == 416 && have > 0 {
            let _ = std::fs::remove_file(self.part);
            return Err(Failure::Passing("the download starts over".into()));
        }
        if !status.is_success() {
            let text = response.body_mut().read_to_string().unwrap_or_default();
            let text: String = text.trim().chars().take(160).collect();
            let error = match text.is_empty() || text.starts_with('<') {
                true => format!("http {status}"),
                false => format!("http {status}: {text}"),
            };
            let passing = status.is_server_error() || matches!(status.as_u16(), 408 | 429);
            return Err(if passing {
                Failure::Passing(error)
            } else {
                Failure::Final(error)
            });
        }
        let (start, total) = if status.as_u16() == 206 {
            match content_range(&response) {
                Some((start, total)) if start == have => (have, total),
                _ => {
                    let _ = std::fs::remove_file(self.part);
                    return Err(Failure::Passing("the server sent another part".into()));
                }
            }
        } else {
            (0, response.body().content_length())
        };
        *etag = strong_etag(&response);
        self.save(&mut response.into_body().into_reader(), start, total)
    }

    /// Writes `body` to the part file from `start` on.
    fn save(&self, body: &mut dyn Read, start: u64, total: Option<u64>) -> Result<(), Failure> {
        let on_disk = |e: std::io::Error| Failure::Final(format!("{}: {e}", self.part.display()));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(start == 0)
            .append(start > 0)
            .open(self.part)
            .map_err(on_disk)?;
        let mut buf = [0u8; 64 * 1024];
        let mut done = start;
        let mut reported: Option<Instant> = None;
        loop {
            let n = body
                .read(&mut buf)
                .map_err(|e| Failure::Passing(e.to_string()))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(on_disk)?;
            done += n as u64;
            if reported.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
                reported = Some(Instant::now());
                (self.progress)(Progress {
                    line: format_progress(done, total),
                    bytes: total.filter(|t| *t > 0).map(|t| (done, t)),
                });
            }
        }
        match total {
            Some(total) if done < total => {
                Err(Failure::Passing("the connection closed early".into()))
            }
            _ => Ok(()),
        }
    }
}

/// `Content-Range: bytes <start>-<end>/<total>`: the start, and the total if it is known.
fn content_range<B>(response: &Response<B>) -> Option<(u64, Option<u64>)> {
    let value = response
        .headers()
        .get(header::CONTENT_RANGE)?
        .to_str()
        .ok()?;
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    Some((start.parse().ok()?, total.parse().ok()))
}

/// The `ETag`, unless it is a weak one: those don't vouch for the same bytes.
fn strong_etag<B>(response: &Response<B>) -> Option<String> {
    let etag = response.headers().get(header::ETAG)?.to_str().ok()?;
    etag.starts_with('"').then(|| etag.to_owned())
}

fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// The hex digest `D` of the file at `path`.
pub fn file_digest<D: Digest>(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = D::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(hasher.finalize().as_ref()));
        }
        hasher.update(&buf[..n]);
    }
}

fn format_progress(done: u64, total: Option<u64>) -> String {
    let mb = |n: u64| n as f64 / 1_048_576.0;
    match total {
        Some(total) if total > 0 => format!("{:.1} / {:.1} MB", mb(done), mb(total)),
        _ => format!("{:.1} MB", mb(done)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Sha256;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    /// Answers every name with this computer, counting the lookups.
    #[derive(Debug)]
    struct Counting {
        port: u16,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Resolver for Counting {
        fn resolve(
            &self,
            _: &ureq::http::Uri,
            _: &ureq::config::Config,
            _: ureq::unversioned::transport::NextTimeout,
        ) -> Result<ResolvedSocketAddrs, ureq::Error> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut addrs = self.empty();
            addrs.push(std::net::SocketAddr::from(([127, 0, 0, 1], self.port)));
            Ok(addrs)
        }
    }

    /// A server answering "hello" to any number of requests on each connection.
    fn hello_server() -> u16 {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in server.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut stream = stream;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            let answer = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
                            if stream.write_all(answer.as_bytes()).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        });
        port
    }

    #[test]
    fn a_host_is_looked_up_once_for_many_requests() {
        let port = hello_server();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let agent = pooled(Counting {
            port,
            calls: std::sync::Arc::clone(&calls),
        });
        for i in 0..100 {
            let url = format!("http://assets.melon.invalid:{port}/objects/{i}");
            let body = agent
                .get(&url)
                .call()
                .unwrap()
                .body_mut()
                .read_to_string()
                .unwrap();
            assert_eq!(body, "hello");
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// Answers one connection with each of `answers`, then is gone; gives back the `Range`s.
    fn server(answers: Vec<Vec<u8>>) -> (String, JoinHandle<Vec<Option<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/melon", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut ranges = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut range = None;
                for line in BufReader::new(&stream).lines() {
                    let line = line.unwrap().to_ascii_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("range: ") {
                        range = Some(value.to_owned());
                    }
                }
                ranges.push(range);
                stream.write_all(&answer).unwrap();
            }
            ranges
        });
        (url, thread)
    }

    fn answer(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut bytes = format!("HTTP/1.1 {status}\r\n{headers}\r\n\r\n").into_bytes();
        bytes.extend_from_slice(body);
        bytes
    }

    fn sha(bytes: &[u8]) -> String {
        hex(Sha256::digest(bytes).as_ref())
    }

    #[test]
    fn a_broken_download_goes_on_where_it_stopped() {
        let dir = crate::store::scratch("download-resume");
        let dest = dir.join("melon");
        let (url, server) = server(vec![
            answer("200 OK", "Content-Length: 10", b"0123"),
            answer("503 Busy", "Content-Length: 0", b""),
            answer(
                "206 Partial Content",
                "Content-Length: 6\r\nContent-Range: bytes 4-9/10",
                b"456789",
            ),
        ]);
        let hash = sha(b"0123456789");
        download_checked::<Sha256>(&url, "test", &dest, Some(&hash), &|_| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"0123456789");
        let rest = Some("bytes=4-".to_owned());
        assert_eq!(server.join().unwrap(), [None, rest.clone(), rest]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stale_part_file_is_thrown_away() {
        let dir = crate::store::scratch("download-stale");
        let dest = dir.join("melon");
        std::fs::write(dest.with_extension("part"), b"old").unwrap();
        let (url, server) = server(vec![
            answer(
                "206 Partial Content",
                "Content-Length: 2\r\nContent-Range: bytes 3-4/5",
                b"34",
            ),
            answer("200 OK", "Content-Length: 5", b"01234"),
        ]);
        let hash = sha(b"01234");
        download_checked::<Sha256>(&url, "test", &dest, Some(&hash), &|_| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"01234");
        assert_eq!(server.join().unwrap(), [Some("bytes=3-".to_owned()), None]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_a_hash_or_etag_a_new_try_starts_over() {
        let dir = crate::store::scratch("download-unchecked");
        let dest = dir.join("plugin.wasm");
        let (url, server) = server(vec![
            answer("200 OK", "Content-Length: 5", b"01"),
            answer("200 OK", "Content-Length: 5", b"01234"),
        ]);
        download_checked::<Sha256>(&url, "test", &dest, None, &|_| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"01234");
        assert_eq!(server.join().unwrap(), [None, None]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refusal_is_not_tried_again() {
        let dir = crate::store::scratch("download-refused");
        let (url, server) = server(vec![answer("404 Not Found", "Content-Length: 4", b"gone")]);
        let error = download_checked::<Sha256>(&url, "test", &dir.join("x"), Some("0"), &|_| {})
            .unwrap_err();
        assert_eq!(error, "http 404 Not Found: gone");
        assert_eq!(server.join().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
