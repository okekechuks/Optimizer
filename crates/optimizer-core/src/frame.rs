//! Message framing: 4-byte little-endian length, then that many bytes of
//! UTF-8 JSON. Frames above `MAX_FRAME_LEN` are refused before any buffer
//! is allocated, so a bad client cannot make the service allocate memory.

use std::fmt;
use std::io;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_FRAME_LEN: usize = 64 * 1024;

#[derive(Debug)]
pub enum FrameError {
    /// Peer closed the connection cleanly between frames.
    Closed,
    TooLarge(usize),
    Io(io::Error),
    Malformed(serde_json::Error),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Closed => write!(f, "connection closed"),
            FrameError::TooLarge(len) => {
                write!(
                    f,
                    "frame of {len} bytes exceeds the {MAX_FRAME_LEN}-byte limit"
                )
            }
            FrameError::Io(err) => write!(f, "I/O error: {err}"),
            FrameError::Malformed(err) => write!(f, "malformed message: {err}"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<io::Error> for FrameError {
    fn from(err: io::Error) -> Self {
        FrameError::Io(err)
    }
}

pub fn encode<T: Serialize>(message: &T) -> Result<Vec<u8>, FrameError> {
    let body = serde_json::to_vec(message).map_err(FrameError::Malformed)?;
    if body.len() > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(body.len()));
    }
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

pub async fn write<W, T>(writer: &mut W, message: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let frame = encode(message)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut header = [0u8; 4];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Err(FrameError::Closed),
        Err(err) => return Err(FrameError::Io(err)),
    }
    let len = u32::from_le_bytes(header) as usize;
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    serde_json::from_slice(&body).map_err(FrameError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Command, Request};

    #[tokio::test]
    async fn round_trip() {
        let request = Request::new(42, Command::GetStatus);
        let bytes = encode(&request).unwrap();
        let mut reader = bytes.as_slice();
        let decoded: Request = read(&mut reader).await.unwrap();
        assert_eq!(decoded, request);
    }

    #[tokio::test]
    async fn oversized_header_is_refused_without_reading_body() {
        let bytes = ((MAX_FRAME_LEN + 1) as u32).to_le_bytes();
        let mut reader = bytes.as_slice();
        let result: Result<Request, _> = read(&mut reader).await;
        assert!(matches!(result, Err(FrameError::TooLarge(_))));
    }

    #[tokio::test]
    async fn clean_eof_is_closed() {
        let mut reader: &[u8] = &[];
        let result: Result<Request, _> = read(&mut reader).await;
        assert!(matches!(result, Err(FrameError::Closed)));
    }

    #[tokio::test]
    async fn truncated_body_is_io_error() {
        let mut bytes = encode(&Request::new(1, Command::GetStatus)).unwrap();
        bytes.truncate(bytes.len() - 3);
        let mut reader = bytes.as_slice();
        let result: Result<Request, _> = read(&mut reader).await;
        assert!(matches!(result, Err(FrameError::Io(_))));
    }

    #[tokio::test]
    async fn garbage_body_is_malformed() {
        let mut bytes = 5u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(b"hello");
        let mut reader = bytes.as_slice();
        let result: Result<Request, _> = read(&mut reader).await;
        assert!(matches!(result, Err(FrameError::Malformed(_))));
    }
}
