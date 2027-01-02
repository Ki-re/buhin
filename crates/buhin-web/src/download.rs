//! Files that the web view hands out (ARCHITECTURE section 7, rule 8).

use std::fs::File;
use std::io::{self, Read};

use axum::body::{Body, Bytes};
use axum::http::HeaderValue;
use axum::http::header::{
    CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
};
use axum::response::Response;
use buhin_core::{Error, Result, normalize};
use http_body_util::channel::Channel;
use tokio::task::spawn_blocking;

use crate::page::percent_encoded;
use crate::temp::TempFile;

/// How much of a file is in memory at once.
const CHUNK: u64 = 64 * 1024;

/// The media types a browser cannot run a script from. Any other is `application/octet-stream`.
const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

const SANDBOX: HeaderValue = HeaderValue::from_static("sandbox; default-src 'none'");

/// The answer that saves `content` as a file, for a text in memory such as a BOM.
pub fn download(content: impl Into<Body>, filename: &str, media_type: &str) -> Result<Response> {
    let picture = PICTURES.into_iter().find(|picture| *picture == media_type);
    let media_type = HeaderValue::from_static(picture.unwrap_or("application/octet-stream"));
    let mut response = Response::new(content.into());
    let headers = response.headers_mut();
    headers.insert(CONTENT_DISPOSITION, disposition(filename)?);
    headers.insert(CONTENT_SECURITY_POLICY, SANDBOX);
    headers.insert(CONTENT_TYPE, media_type);
    Ok(response)
}

/// The same for a file that an operation wrote. It is removed when it was sent, or when the
/// client went away.
pub fn download_file(temp: TempFile, filename: &str, media_type: &str) -> Result<Response> {
    let (body, size) = stream(Bytes::new(), temp)?;
    let mut response = download(body, filename, media_type)?;
    let headers = response.headers_mut();
    headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
    Ok(response)
}

/// A body of `start` and then the file, and its length. The file is removed when it was sent, or
/// when the client went away.
pub(crate) fn stream(start: Bytes, temp: TempFile) -> Result<(Body, u64)> {
    let cannot_read = |error: io::Error| Error::io(format!("cannot read the file: {error}"));
    let file = File::open(temp.path()).map_err(cannot_read)?;
    let size = start.len() as u64 + file.metadata().map_err(cannot_read)?.len();
    let (mut sender, body) = Channel::<Bytes, io::Error>::new(1);
    // The order of the tuple closes the file before its path is removed, which Windows needs.
    let mut open = (file, temp);
    tokio::spawn(async move {
        if !start.is_empty() && sender.send_data(start).await.is_err() {
            return;
        }
        loop {
            let read = spawn_blocking(move || {
                let mut chunk = Vec::new();
                let result = open.0.by_ref().take(CHUNK).read_to_end(&mut chunk);
                (open, result.map(|_| chunk))
            });
            let Ok((back, result)) = read.await else {
                return;
            };
            open = back;
            match result {
                Ok(chunk) if chunk.is_empty() => return,
                // An error means that nobody reads the body any more.
                Ok(chunk) => {
                    if sender.send_data(chunk.into()).await.is_err() {
                        return;
                    }
                }
                Err(error) => {
                    sender.abort(error);
                    return;
                }
            }
        }
    });
    Ok((Body::new(body), size))
}

/// Both forms of a file name: `filename` for old clients, in ASCII, and `filename*`.
fn disposition(filename: &str) -> Result<HeaderValue> {
    let filename = normalize::safe_filename(filename);
    let ascii: String = filename
        .chars()
        .map(|c| match c {
            // Some browsers decode a percent sign.
            '%' => '_',
            ' '..='~' => c,
            _ => '_',
        })
        .collect();
    let encoded = percent_encoded(&filename);
    let value = format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}");
    HeaderValue::try_from(value)
        .map_err(|error| Error::internal(format!("cannot name a download: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_is_safe_in_both_forms() {
        for (filename, expected) in [
            (
                "reel.png",
                r#"filename="reel.png"; filename*=UTF-8''reel.png"#,
            ),
            (
                "Größe 5%.png",
                r#"filename="Gr__e 5_.png"; filename*=UTF-8''Gr%C3%B6%C3%9Fe%205%25.png"#,
            ),
            (
                "../../a\"\r\nX-Evil: 1;.txt",
                r#"filename="a_X-Evil_ 1;.txt"; filename*=UTF-8''a_X-Evil_%201%3B.txt"#,
            ),
            ("", r#"filename="file"; filename*=UTF-8''file"#),
        ] {
            let value = disposition(filename).unwrap();
            assert_eq!(value, format!("attachment; {expected}"));
        }
    }
}
