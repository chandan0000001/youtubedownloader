use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::Bytes;

/// RFC 9110 byte-range parse decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeDecision {
    Full,
    Single { start: u64, end: u64 },
    Unsatisfiable,
}

/// Evaluate `Range` + `If-Range` according to RFC 9110 §13.1.5 and §14.1.2.
pub fn evaluate_range_headers(
    range_header: Option<&str>,
    if_range_header: Option<&str>,
    etag: &str,
    last_modified: &str,
    total_len: u64,
) -> RangeDecision {
    let Some(raw_range) = range_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return RangeDecision::Full;
    };

    // Per RFC 9110 §13.1.5: if If-Range does not match validator, serve full 200 OK
    if let Some(if_range) = if_range_header.map(str::trim).filter(|s| !s.is_empty()) {
        if if_range != etag && if_range != last_modified {
            return RangeDecision::Full;
        }
    }

    parse_byte_range_rfc9110(raw_range, total_len)
}

pub fn parse_byte_range_rfc9110(raw: &str, total_len: u64) -> RangeDecision {
    let trimmed = raw.trim();
    // Case-insensitive "bytes=" prefix
    let Some((unit, spec)) = trimmed.split_once('=') else {
        return RangeDecision::Full;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return RangeDecision::Full;
    }

    let spec = spec.trim();
    if spec.is_empty() {
        return RangeDecision::Unsatisfiable;
    }

    // Multiple byte-ranges (e.g. "0-10, 20-30"): RFC 9110 §14.2 allows responding with full 200 OK
    // rather than multipart/byteranges when multi-range is unsupported.
    if spec.contains(',') {
        return RangeDecision::Full;
    }

    // Any byte range on an empty 0-byte file is unsatisfiable (RFC 9110 §14.1.2)
    if total_len == 0 {
        return RangeDecision::Unsatisfiable;
    }

    let Some((s_part, e_part)) = spec.split_once('-') else {
        return RangeDecision::Unsatisfiable;
    };
    let s_str = s_part.trim();
    let e_str = e_part.trim();

    if s_str.is_empty() {
        // Suffix byte range: bytes=-<suffix_length>
        let Ok(suffix_len) = e_str.parse::<u64>() else {
            return RangeDecision::Unsatisfiable;
        };
        if suffix_len == 0 {
            return RangeDecision::Unsatisfiable;
        }
        let start = total_len.saturating_sub(suffix_len);
        let end = total_len - 1;
        return RangeDecision::Single { start, end };
    }

    let Ok(start) = s_str.parse::<u64>() else {
        return RangeDecision::Unsatisfiable;
    };
    if start >= total_len {
        return RangeDecision::Unsatisfiable;
    }

    let end = if e_str.is_empty() {
        total_len - 1
    } else {
        let Ok(parsed_end) = e_str.parse::<u64>() else {
            return RangeDecision::Unsatisfiable;
        };
        if parsed_end < start {
            return RangeDecision::Unsatisfiable;
        }
        parsed_end.min(total_len - 1)
    };

    RangeDecision::Single { start, end }
}

/// Wrapper stream that holds a `TransferGuard` until streaming finishes or the client disconnects,
/// and refreshes activity timestamps on chunk delivery.
pub mod futures_core_stream_helper {
    use super::*;
    use protube_core::cleanup::TransferGuard;
    use protube_core::ProTubeEngine;
    use tokio_util::io::ReaderStream;

    pub struct GuardedFileStream<R> {
        inner: ReaderStream<R>,
        _guard: TransferGuard,
        engine: ProTubeEngine,
        job_id: String,
        bytes_since_refresh: usize,
        bytes_sent: u64,
        expected_len: u64,
        is_full_entity: bool,
        had_error: bool,
    }

    impl<R: tokio::io::AsyncRead + Unpin> GuardedFileStream<R> {
        pub fn new(
            reader: R,
            guard: TransferGuard,
            engine: ProTubeEngine,
            job_id: String,
            expected_len: u64,
            is_full_entity: bool,
        ) -> Self {
            Self {
                inner: ReaderStream::with_capacity(reader, 64 * 1024),
                _guard: guard,
                engine,
                job_id,
                bytes_since_refresh: 0,
                bytes_sent: 0,
                expected_len,
                is_full_entity,
                had_error: false,
            }
        }
    }

    impl<R: tokio::io::AsyncRead + Unpin> tokio_stream::Stream for GuardedFileStream<R> {
        type Item = Result<Bytes, std::io::Error>;

        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            let poll = Pin::new(&mut self.inner).poll_next(cx);
            match &poll {
                Poll::Ready(Some(Ok(chunk))) => {
                    self.bytes_sent = self.bytes_sent.saturating_add(chunk.len() as u64);
                    self.bytes_since_refresh += chunk.len();
                    if self.bytes_since_refresh >= 512 * 1024 {
                        self.bytes_since_refresh = 0;
                        self.engine.refresh_transfer_activity(&self.job_id);
                    }
                }
                Poll::Ready(Some(Err(_))) => {
                    self.had_error = true;
                }
                Poll::Ready(None) => {
                    if self.is_full_entity
                        && !self.had_error
                        && self.bytes_sent == self.expected_len
                    {
                        self._guard.mark_fully_served();
                    }
                }
                Poll::Pending => {}
            }
            poll
        }
    }
}

pub use futures_core_stream_helper::GuardedFileStream;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_standard_open_suffix_and_large_files() {
        let len_5gb: u64 = 5 * 1024 * 1024 * 1024;
        assert_eq!(
            parse_byte_range_rfc9110("bytes=0-1023", len_5gb),
            RangeDecision::Single {
                start: 0,
                end: 1023
            }
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=4294967296-", len_5gb),
            RangeDecision::Single {
                start: 4_294_967_296,
                end: len_5gb - 1
            }
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=-512", len_5gb),
            RangeDecision::Single {
                start: len_5gb - 512,
                end: len_5gb - 1
            }
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=-9999999999999", 1000),
            RangeDecision::Single { start: 0, end: 999 }
        );
        // Clamp end past EOF
        assert_eq!(
            parse_byte_range_rfc9110("bytes=500-99999", 1000),
            RangeDecision::Single {
                start: 500,
                end: 999
            }
        );
    }

    #[test]
    fn test_unsatisfiable_empty_and_multi_range() {
        assert_eq!(
            parse_byte_range_rfc9110("bytes=1000-2000", 1000),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=500-100", 1000),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=-0", 1000),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=0-0", 0),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            parse_byte_range_rfc9110("bytes=0-10, 20-30", 1000),
            RangeDecision::Full
        );
    }

    #[test]
    fn test_if_range_conditional() {
        assert_eq!(
            evaluate_range_headers(
                Some("bytes=0-99"),
                Some("\"abc\""),
                "\"abc\"",
                "Thu, 01 Jan 1970 00:00:00 GMT",
                1000
            ),
            RangeDecision::Single { start: 0, end: 99 }
        );
        assert_eq!(
            evaluate_range_headers(
                Some("bytes=0-99"),
                Some("\"old\""),
                "\"abc\"",
                "Thu, 01 Jan 1970 00:00:00 GMT",
                1000
            ),
            RangeDecision::Full
        );
    }
}
