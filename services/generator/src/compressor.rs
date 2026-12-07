// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use prost::bytes::{BufMut, BytesMut};

#[derive(Debug, thiserror::Error)]
pub enum CompressorError {
    #[error("zstd decompression failed: {0}")]
    Decompress(#[from] std::io::Error),
}

pub fn decompress(input: &[u8], out: &mut BytesMut) -> Result<(), CompressorError> {
    let mut decoder = zstd::Decoder::new(input)?;
    std::io::copy(&mut decoder, &mut out.writer())?;
    Ok(())
}

pub fn max_compressed_size(src_size: usize) -> usize {
    zstd::zstd_safe::compress_bound(src_size)
}

pub fn compress(input: &[u8], level: i32, out: &mut [u8]) -> std::io::Result<usize> {
    zstd::bulk::compress_to_buffer(input, out, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_bytes() {
        let mut structured: Vec<Vec<u8>> = Vec::new();
        for i in 0..10_000u32 {
            let mut v = Vec::new();
            v.extend_from_slice(&(i % 251).to_le_bytes());
            structured.push(v);
        }
        let concatenated = structured.concat();
        let payloads: Vec<&[u8]> = vec![b"", b"hello", &[0u8; 64 * 1024], concatenated.as_slice()];

        for payload in payloads {
            let mut compressed = vec![0u8; max_compressed_size(payload.len())];
            let n = compress(payload, 4, &mut compressed).unwrap();
            compressed.truncate(n);

            let mut decompressed = BytesMut::new();
            decompress(&compressed, &mut decompressed).unwrap();
            assert_eq!(decompressed, payload);
        }
    }

    #[test]
    fn bound_is_an_upper_bound() {
        for len in [0usize, 1, 100, 64 * 1024] {
            let payload = vec![7u8; len];
            let mut out = vec![0u8; max_compressed_size(len)];
            let n = compress(&payload, 4, &mut out).unwrap();
            assert!(n <= out.len(), "compressed {n} exceeds bound {}", out.len());
        }
    }
}
