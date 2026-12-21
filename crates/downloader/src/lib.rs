//! HTTPS downloader with streaming progress, cancellation, incremental
//! SHA-256 verification, and staging cleanup on failure.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub bytes_downloaded: u64,
    pub total_bytes: Option<u64>,
}

impl DownloadProgress {
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total_bytes?;
        if total == 0 {
            return Some(0.0);
        }
        Some((self.bytes_downloaded as f32 / total as f32).clamp(0.0, 1.0))
    }
}

#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            if self.is_cancelled() {
                return;
            }
            self.notify.notified().await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("invalid download URL {url}: only https:// URLs are allowed")]
    InvalidUrlScheme { url: String },
    #[error("invalid download URL {url}: {reason}")]
    InvalidUrl { url: String, reason: String },
    #[error("invalid file name {0:?}")]
    InvalidFileName(String),
    #[error("invalid job id {0:?}")]
    InvalidJobId(String),
    #[error("failed to create staging directory {path}: {source}")]
    StagingDirectory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("HTTP request failed: {0}")]
    Request(String),
    #[error("download failed with HTTP status {status}")]
    HttpStatus { status: u16 },
    #[error("I/O error while writing {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("download stream failed: {0}")]
    Stream(String),
    #[error("download was cancelled")]
    Cancelled,
    #[error("download incomplete: expected {expected} bytes, received {actual}")]
    Incomplete { expected: u64, actual: u64 },
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("response exceeded the {limit} byte limit")]
    ResponseTooLarge { limit: usize },
    #[error("response was not valid UTF-8 text")]
    InvalidText,
    #[error("TLS configuration error: {0}")]
    Tls(String),
}

#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub job_id: String,
    pub url: String,
    pub expected_sha256: String,
    pub file_name: String,
    pub staging_root: PathBuf,
    pub cancel: CancelToken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedFile {
    pub path: PathBuf,
    pub sha256: String,
    pub bytes: u64,
    pub staging_dir: PathBuf,
}

pub struct Downloader {
    client: reqwest::Client,
}

impl Downloader {
    pub fn new() -> Result<Self, DownloadError> {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // `ring` is used as the crypto provider so builds do not require cmake
        // (aws-lc-rs). The deprecation note only concerns post-quantum support.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| DownloadError::Tls(error.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(config)
            .build()
            .map_err(|error| DownloadError::Request(error.to_string()))?;
        Ok(Self { client })
    }

    /// Validate and download an HTTPS artifact into
    /// `<staging_root>/<job_id>/<file_name>`. On any error the staging
    /// directory is removed.
    pub async fn download(
        &self,
        request: &DownloadRequest,
        on_progress: &mut (dyn FnMut(DownloadProgress) + Send),
    ) -> Result<DownloadedFile, DownloadError> {
        validate_https_url(&request.url)?;
        validate_simple_name(&request.job_id, true)?;
        validate_simple_name(&request.file_name, false)?;

        let staging_dir = request.staging_root.join(&request.job_id);
        if staging_dir.exists() {
            tokio::fs::remove_dir_all(&staging_dir)
                .await
                .map_err(|source| DownloadError::StagingDirectory {
                    path: staging_dir.clone(),
                    source,
                })?;
        }
        tokio::fs::create_dir_all(&staging_dir)
            .await
            .map_err(|source| DownloadError::StagingDirectory {
                path: staging_dir.clone(),
                source,
            })?;
        let dest = staging_dir.join(&request.file_name);

        let response = match self.client.get(&request.url).send().await {
            Ok(response) => response,
            Err(error) => {
                let _ = tokio::fs::remove_dir_all(&staging_dir).await;
                return Err(DownloadError::Request(error.to_string()));
            }
        };
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let _ = tokio::fs::remove_dir_all(&staging_dir).await;
            return Err(DownloadError::HttpStatus { status });
        }
        let total = response.content_length();
        let stream = response.bytes_stream();

        write_stream(
            &staging_dir,
            &dest,
            stream,
            total,
            &request.expected_sha256,
            &request.cancel,
            on_progress,
        )
        .await
    }

    /// Fetch a small UTF-8 text document over HTTPS (e.g. a `SHASUMS256.txt`
    /// checksum file) without writing it to disk.
    pub async fn fetch_text(
        &self,
        url: &str,
        cancel: &CancelToken,
    ) -> Result<String, DownloadError> {
        const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
        validate_https_url(url)?;
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|error| DownloadError::Request(error.to_string()))?;
        if !response.status().is_success() {
            return Err(DownloadError::HttpStatus {
                status: response.status().as_u16(),
            });
        }
        if let Some(length) = response.content_length() {
            if length > MAX_TEXT_BYTES as u64 {
                return Err(DownloadError::ResponseTooLarge {
                    limit: MAX_TEXT_BYTES,
                });
            }
        }
        let bytes = tokio::select! {
            _ = cancel.cancelled() => return Err(DownloadError::Cancelled),
            result = response.bytes() => result.map_err(|error| DownloadError::Request(error.to_string()))?,
        };
        if bytes.len() > MAX_TEXT_BYTES {
            return Err(DownloadError::ResponseTooLarge {
                limit: MAX_TEXT_BYTES,
            });
        }
        String::from_utf8(bytes.to_vec()).map_err(|_| DownloadError::InvalidText)
    }
}

async fn write_stream<S, E>(
    staging_dir: &Path,
    dest: &Path,
    mut stream: S,
    total: Option<u64>,
    expected_sha256: &str,
    cancel: &CancelToken,
    on_progress: &mut (dyn FnMut(DownloadProgress) + Send),
) -> Result<DownloadedFile, DownloadError>
where
    S: Stream<Item = Result<Bytes, E>> + Unpin,
    E: std::fmt::Display,
{
    let result = async {
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|source| DownloadError::Io {
                path: dest.to_path_buf(),
                source,
            })?;
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;

        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(DownloadError::Cancelled),
                next = stream.next() => next,
            };
            let Some(chunk) = next else {
                break;
            };
            let chunk = chunk.map_err(|error| DownloadError::Stream(error.to_string()))?;
            if cancel.is_cancelled() {
                return Err(DownloadError::Cancelled);
            }
            if chunk.is_empty() {
                continue;
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|source| DownloadError::Io {
                    path: dest.to_path_buf(),
                    source,
                })?;
            downloaded += chunk.len() as u64;
            on_progress(DownloadProgress {
                bytes_downloaded: downloaded,
                total_bytes: total,
            });
        }

        file.flush().await.map_err(|source| DownloadError::Io {
            path: dest.to_path_buf(),
            source,
        })?;

        if let Some(expected) = total {
            if downloaded != expected {
                return Err(DownloadError::Incomplete {
                    expected,
                    actual: downloaded,
                });
            }
        }

        let actual = hex::encode(hasher.finalize());
        let expected = expected_sha256.trim().to_ascii_lowercase();
        if actual != expected {
            return Err(DownloadError::ChecksumMismatch { expected, actual });
        }

        Ok(DownloadedFile {
            path: dest.to_path_buf(),
            sha256: actual,
            bytes: downloaded,
            staging_dir: staging_dir.to_path_buf(),
        })
    }
    .await;

    if result.is_err() {
        let _ = tokio::fs::remove_dir_all(staging_dir).await;
    }
    result
}

/// Validate that `url` is an absolute `https://` URL with a host.
pub fn validate_https_url(url: &str) -> Result<(), DownloadError> {
    let parsed = url::Url::parse(url).map_err(|error| DownloadError::InvalidUrl {
        url: url.to_string(),
        reason: error.to_string(),
    })?;
    if parsed.scheme() != "https" {
        return Err(DownloadError::InvalidUrlScheme {
            url: url.to_string(),
        });
    }
    if parsed.host_str().is_none() {
        return Err(DownloadError::InvalidUrl {
            url: url.to_string(),
            reason: "missing host".to_string(),
        });
    }
    Ok(())
}

fn validate_simple_name(name: &str, allow_dash_underscore: bool) -> Result<(), DownloadError> {
    if name.is_empty() {
        return Err(if allow_dash_underscore {
            DownloadError::InvalidJobId(name.to_string())
        } else {
            DownloadError::InvalidFileName(name.to_string())
        });
    }
    let mut components = Path::new(name).components();
    let single_normal =
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
    if !single_normal || name.contains('\\') {
        return Err(if allow_dash_underscore {
            DownloadError::InvalidJobId(name.to_string())
        } else {
            DownloadError::InvalidFileName(name.to_string())
        });
    }
    if allow_dash_underscore
        && !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(DownloadError::InvalidJobId(name.to_string()));
    }
    Ok(())
}

/// Compute the SHA-256 of an existing file (lowercase hex).
pub fn sha256_file(path: &Path) -> Result<String, DownloadError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|source| DownloadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|source| DownloadError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }

    fn chunk_stream(
        chunks: Vec<&'static [u8]>,
    ) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Unpin {
        futures_util::stream::iter(
            chunks
                .into_iter()
                .map(|chunk| Ok(Bytes::from_static(chunk)))
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn url_validation_requires_https() {
        assert!(validate_https_url(
            "https://github.com/axllent/mailpit/releases/download/v1/x.tar.gz"
        )
        .is_ok());
        assert!(matches!(
            validate_https_url("http://example.com/file.tar.gz"),
            Err(DownloadError::InvalidUrlScheme { .. })
        ));
        assert!(matches!(
            validate_https_url("file:///etc/passwd"),
            Err(DownloadError::InvalidUrlScheme { .. })
        ));
        assert!(matches!(
            validate_https_url("not a url"),
            Err(DownloadError::InvalidUrl { .. })
        ));
    }

    #[tokio::test]
    async fn writes_file_verifies_checksum_and_reports_progress() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("staging");
        let job_dir = staging.join("job-1");
        tokio::fs::create_dir_all(&job_dir).await.unwrap();
        let dest = job_dir.join("artifact.bin");
        let payload = b"hello devora download";
        let expected = sha256_hex(payload);
        let cancel = CancelToken::new();
        let mut progress = Vec::new();

        let result = write_stream(
            &job_dir,
            &dest,
            chunk_stream(vec![b"hello ", b"devora ", b"download"]),
            Some(payload.len() as u64),
            &expected,
            &cancel,
            &mut |update| progress.push(update),
        )
        .await
        .unwrap();

        assert_eq!(result.sha256, expected);
        assert_eq!(result.bytes, payload.len() as u64);
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert_eq!(progress.len(), 3);
        assert_eq!(
            progress.last().unwrap().bytes_downloaded,
            payload.len() as u64
        );
        assert_eq!(progress.last().unwrap().fraction(), Some(1.0));
    }

    #[tokio::test]
    async fn checksum_mismatch_removes_staging_directory() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("staging");
        let job_dir = staging.join("job-bad");
        tokio::fs::create_dir_all(&job_dir).await.unwrap();
        let dest = job_dir.join("artifact.bin");
        let cancel = CancelToken::new();

        let error = write_stream(
            &job_dir,
            &dest,
            chunk_stream(vec![b"tampered"]),
            Some(8),
            &"0".repeat(64),
            &cancel,
            &mut |_| {},
        )
        .await
        .unwrap_err();

        assert!(matches!(error, DownloadError::ChecksumMismatch { .. }));
        assert!(!job_dir.exists(), "staging directory must be removed");
    }

    #[tokio::test]
    async fn cancellation_mid_download_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("staging");
        let job_dir = staging.join("job-cancel");
        tokio::fs::create_dir_all(&job_dir).await.unwrap();
        let dest = job_dir.join("artifact.bin");
        let cancel = CancelToken::new();

        let stream = futures_util::stream::iter(vec![Ok::<Bytes, std::io::Error>(
            Bytes::from_static(b"first-chunk"),
        )])
        .chain(futures_util::stream::pending::<Result<Bytes, std::io::Error>>());

        let cancel_handle = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            cancel_handle.cancel();
        });

        let error = write_stream(
            &job_dir,
            &dest,
            stream,
            Some(1000),
            &sha256_hex(b"first-chunk"),
            &cancel,
            &mut |_| {},
        )
        .await
        .unwrap_err();

        assert!(matches!(error, DownloadError::Cancelled));
        assert!(!job_dir.exists(), "staging directory must be removed");
    }

    #[tokio::test]
    async fn stream_error_removes_staging_directory() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("staging");
        let job_dir = staging.join("job-err");
        tokio::fs::create_dir_all(&job_dir).await.unwrap();
        let dest = job_dir.join("artifact.bin");
        let cancel = CancelToken::new();
        let stream = futures_util::stream::iter(vec![
            Ok::<Bytes, std::io::Error>(Bytes::from_static(b"partial")),
            Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "connection reset",
            )),
        ]);

        let error = write_stream(
            &job_dir,
            &dest,
            stream,
            Some(100),
            &sha256_hex(b"partial"),
            &cancel,
            &mut |_| {},
        )
        .await
        .unwrap_err();

        assert!(matches!(error, DownloadError::Stream(_)));
        assert!(!job_dir.exists(), "staging directory must be removed");
    }

    #[test]
    fn invalid_names_are_rejected() {
        assert!(validate_simple_name("../escape", false).is_err());
        assert!(validate_simple_name("a/b", false).is_err());
        assert!(validate_simple_name("", false).is_err());
        assert!(validate_simple_name("mailpit.tar.gz", false).is_ok());
        assert!(validate_simple_name("job-1", true).is_ok());
        assert!(validate_simple_name("job/1", true).is_err());
    }
}
