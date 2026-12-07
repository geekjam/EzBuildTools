//! Fetching remote files.
//!
//! The engine never talks to the network directly: it asks a [`Fetcher`]. That keeps the parsers and
//! the package selection testable offline, and it is what the fixtures in `tests/` rely on.
//!
//! [`download_to_file`] adds the payload path: chunked writes into the workspace, a bounded progress
//! rate, retries and a `Content-Length` truncation check, all on top of the same trait.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use crate::error::{Error, Result};

/// Attempts a download makes before it gives up, matching the upstream retry loop's intent.
pub const ATTEMPTS: usize = 3;
/// Base backoff between attempts; attempt `n` waits `n ×` this, so a flaky server gets breathing room.
pub const BACKOFF: Duration = Duration::from_secs(1);
/// Read size, the upstream 16-page buffer rounded to something power-of-two.
pub const CHUNK: usize = 64 * 1024;
/// Progress is reported at most this often (or when a chunk of this size has arrived).
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// A streaming response body plus the size the server announced, when it did.
pub struct Response {
    /// The body, read forward only.
    pub reader: Box<dyn Read + Send>,
    /// `Content-Length`, used to detect a truncated transfer.
    pub length: Option<u64>,
}

/// Something that can retrieve a URL's bytes.
pub trait Fetcher: Send + Sync {
    /// Fetches `url` completely. Implementations return [`Error::Network`] on any failure.
    fn fetch(&self, url: &str) -> Result<Vec<u8>>;

    /// Opens `url` as a stream.
    ///
    /// The default implementation buffers through [`Fetcher::fetch`], which is fine for document
    /// fetchers and for tests; the real fetcher overrides it so payloads never sit in memory.
    fn open(&self, url: &str) -> Result<Response> {
        let body = self.fetch(url)?;
        let length = Some(body.len() as u64);
        Ok(Response {
            reader: Box::new(std::io::Cursor::new(body)),
            length,
        })
    }
}

/// Streams `url` into `path`, retrying as upstream does.
///
/// `progress` receives the bytes written so far and the announced total; returning `false` cancels
/// the run ([`Error::Cancelled`]) and removes the partial file. A body shorter than its
/// `Content-Length` is treated as a failed attempt, not as a valid download.
pub fn download_to_file(
    fetcher: &dyn Fetcher,
    url: &str,
    path: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<()> {
    download_with(fetcher, url, path, progress, ATTEMPTS, BACKOFF)
}

/// [`download_to_file`] with an explicit retry policy, so tests do not sleep.
pub(crate) fn download_with(
    fetcher: &dyn Fetcher,
    url: &str,
    path: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    attempts: usize,
    backoff: Duration,
) -> Result<()> {
    let mut last_error = None;
    for attempt in 1..=attempts {
        match download_once(fetcher, url, path, progress) {
            Ok(()) => return Ok(()),
            Err(error) if error.is_cancelled() => {
                let _ = std::fs::remove_file(path);
                return Err(error);
            }
            Err(error) => {
                let _ = std::fs::remove_file(path);
                last_error = Some(error);
                if attempt < attempts {
                    std::thread::sleep(backoff * attempt as u32);
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| Error::Network(format!("{url}: download failed"))))
}

/// One attempt: open, copy, verify the length.
fn download_once(
    fetcher: &dyn Fetcher,
    url: &str,
    path: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<()> {
    let mut response = fetcher.open(url)?;
    let mut file = std::io::BufWriter::new(
        std::fs::File::create(path)
            .map_err(|error| Error::io(format!("cannot create {}", path.display()), error))?,
    );
    let mut buffer = vec![0_u8; CHUNK];
    let mut done = 0_u64;
    let mut last_report = std::time::Instant::now();
    loop {
        let read = response
            .reader
            .read(&mut buffer)
            .map_err(|error| Error::Network(format!("{url}: {error}")))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| Error::io(format!("cannot write {}", path.display()), error))?;
        done += read as u64;
        if last_report.elapsed() >= PROGRESS_INTERVAL {
            last_report = std::time::Instant::now();
            if !progress(done, response.length) {
                return Err(Error::Cancelled);
            }
        }
    }
    file.flush()
        .map_err(|error| Error::io(format!("cannot write {}", path.display()), error))?;
    drop(file);
    if !progress(done, response.length) {
        return Err(Error::Cancelled);
    }
    if let Some(total) = response.length
        && done < total
    {
        return Err(Error::Network(format!(
            "{url}: truncated download ({done} of {total} bytes)"
        )));
    }
    Ok(())
}

/// The real fetcher: one reused `ureq` agent, native TLS (SChannel on Windows), gzip enabled.
pub struct HttpFetcher {
    agent: ureq::Agent,
}

impl HttpFetcher {
    /// Builds an agent with a user agent naming this program and a generous global timeout.
    ///
    /// The TLS provider must be named explicitly: `ureq` 3.6 defaults to Rustls, which this crate
    /// does not build, because Windows should use its own SChannel stack.
    pub fn new() -> Self {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(600)))
            .user_agent(concat!("ezbuildtools/", env!("CARGO_PKG_VERSION")))
            .tls_config(tls)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Default for HttpFetcher {
    fn default() -> Self {
        Self::new()
    }
}

/// The largest document `fetch` reads into memory.
///
/// The Build Tools manifest (`VisualStudio.vsman`) is about 19 MB today and grows with every release,
/// while `ureq`'s default limit is 10 MB. The limit exists to keep a hostile server from exhausting
/// memory, so it is raised to a size that still bounds the damage.
pub const MAX_DOCUMENT_BYTES: u64 = 256 * 1024 * 1024;

impl Fetcher for HttpFetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| Error::Network(format!("{url}: {error}")))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(Error::Network(format!("{url}: HTTP {status}")));
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_DOCUMENT_BYTES)
            .read_to_vec()
            .map_err(|error| Error::Network(format!("{url}: {error}")))
    }

    fn open(&self, url: &str) -> Result<Response> {
        let response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| Error::Network(format!("{url}: {error}")))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(Error::Network(format!("{url}: HTTP {status}")));
        }
        let length = response.body().content_length();
        Ok(Response {
            reader: Box::new(response.into_body().into_reader()),
            length,
        })
    }
}

/// A fetcher that serves canned documents, for tests and for anything that must not touch the
/// network. Keys are matched exactly against the requested URL.
#[derive(Debug, Default, Clone)]
pub struct StaticFetcher {
    documents: std::collections::BTreeMap<String, Vec<u8>>,
}

impl StaticFetcher {
    /// An empty fetcher; every request fails.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a document for `url`.
    pub fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        self.documents.insert(url.to_string(), body.into());
        self
    }
}

impl Fetcher for StaticFetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        self.documents
            .get(url)
            .cloned()
            .ok_or_else(|| Error::Network(format!("{url}: no canned document")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_static_fetcher_returns_what_was_put_in() {
        let fetcher = StaticFetcher::new().with("https://example/a", "hello");
        assert_eq!(fetcher.fetch("https://example/a").unwrap(), b"hello");
    }

    #[test]
    fn the_static_fetcher_reports_unknown_urls() {
        let error = StaticFetcher::new().fetch("https://example/a").unwrap_err();
        assert!(matches!(error, Error::Network(_)));
        assert!(error.to_string().contains("no canned document"));
    }

    #[test]
    fn the_real_fetcher_names_itself() {
        let fetcher = HttpFetcher::new();
        // The agent is built lazily; the only observable contract here is that construction works
        // and that the type is usable as a trait object.
        let _: &dyn Fetcher = &fetcher;
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-download-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_download_writes_the_file_and_reports_its_size() {
        let fetcher = StaticFetcher::new().with("https://example/a", "hello world");
        let path = scratch("ok");
        let mut seen = Vec::new();
        download_to_file(&fetcher, "https://example/a", &path, &mut |done, total| {
            seen.push((done, total));
            true
        })
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hello world");
        assert_eq!(seen.last(), Some(&(11, Some(11))));
        let _ = std::fs::remove_file(&path);
    }

    /// A fetcher that reports a length it does not deliver, to exercise the truncation check.
    struct ShortFetcher;

    impl Fetcher for ShortFetcher {
        fn fetch(&self, _url: &str) -> Result<Vec<u8>> {
            Err(Error::Network("unused".to_string()))
        }

        fn open(&self, _url: &str) -> Result<Response> {
            Ok(Response {
                reader: Box::new(std::io::Cursor::new(b"short".to_vec())),
                length: Some(100),
            })
        }
    }

    #[test]
    fn a_truncated_body_fails_after_the_configured_attempts() {
        let path = scratch("truncated");
        let error = download_with(
            &ShortFetcher,
            "https://example/a",
            &path,
            &mut |_, _| true,
            2,
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(error.to_string().contains("truncated download"), "{error}");
        assert!(!path.exists(), "a failed attempt leaves no partial file");
    }

    #[test]
    fn a_cancelling_callback_stops_the_download_and_removes_the_partial_file() {
        let fetcher = StaticFetcher::new().with("https://example/a", "hello world");
        let path = scratch("cancelled");
        let error =
            download_to_file(&fetcher, "https://example/a", &path, &mut |_, _| false).unwrap_err();
        assert!(error.is_cancelled());
        assert!(!path.exists());
    }

    #[test]
    fn a_missing_canned_document_is_retried_and_then_reported() {
        let path = scratch("missing");
        let error = download_with(
            &StaticFetcher::new(),
            "https://example/a",
            &path,
            &mut |_, _| true,
            1,
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(matches!(error, Error::Network(_)));
    }
}
