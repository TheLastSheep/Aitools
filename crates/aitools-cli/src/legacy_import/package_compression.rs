//! Single-stream decoding with observed consumption and output limits, not size hints.
use super::*;

/// Read through EOF with an observed byte cap, including empty-stream validation.
pub(super) fn bounded_read(input: &mut impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 32 * 1024];
    loop {
        let count = input.read(&mut chunk)?;
        if count == 0 {
            return Ok(bytes);
        }
        if count as u64 > limit.saturating_sub(bytes.len() as u64) {
            return Err(refusal("decompressed/read byte limit exceeded"));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
}

/// Decode exactly one gzip or standard-window Brotli stream within the ASAR cap.
pub(super) fn zpx(input: &[u8], limit: u64) -> Result<Vec<u8>> {
    if input.starts_with(&[0x1f, 0x8b]) {
        // bufread, not read: the decoder must not read ahead beyond its one member.
        let mut decoder = flate2::bufread::GzDecoder::new(input);
        let output = bounded_read(&mut decoder, limit)?;
        if !decoder.into_inner().is_empty() {
            return Err(refusal("trailing/multistream gzip ZPX refused"));
        }
        return Ok(output);
    }
    let mut state = brotli::BrotliState::new_strict(
        brotli::HeapAlloc::default(),
        brotli::HeapAlloc::default(),
        brotli::HeapAlloc::default(),
    );
    let mut available_in = input.len();
    let mut input_offset = 0;
    let mut total_out = 0;
    let mut output = Vec::new();
    loop {
        let mut chunk = [0; 32 * 1024];
        let mut available_out = chunk.len();
        let mut output_offset = 0;
        let before = input_offset;
        let status = brotli::BrotliDecompressStream(
            &mut available_in,
            &mut input_offset,
            input,
            &mut available_out,
            &mut output_offset,
            &mut chunk,
            &mut total_out,
            &mut state,
        );
        if output_offset as u64 > limit.saturating_sub(output.len() as u64) {
            return Err(refusal("ZPX decompressed ASAR byte limit exceeded"));
        }
        output.extend_from_slice(&chunk[..output_offset]);
        match status {
            brotli::BrotliResult::ResultSuccess => {
                if available_in != 0 || input_offset != input.len() || total_out != output.len() {
                    return Err(refusal("trailing/multistream Brotli ZPX refused"));
                }
                return Ok(output);
            }
            brotli::BrotliResult::NeedsMoreOutput
                if before != input_offset || output_offset != 0 => {}
            _ => return Err(refusal("malformed/truncated Brotli ZPX")),
        }
    }
}

// zip's Read abstraction validates CRC, but doesn't expose the inflater's consumed
// bytes. Independently require StreamEnd and exact consumption of the declared range.
/// Require a complete raw Deflate stream with exact input and output lengths.
pub(super) fn deflate_exact(input: &[u8], expected: u64) -> Result<()> {
    let mut decoder = flate2::Decompress::new(false);
    loop {
        let mut chunk = [0; 32 * 1024];
        let before_in = decoder.total_in();
        let before_out = decoder.total_out();
        let status = decoder
            .decompress(
                &input[before_in as usize..],
                &mut chunk,
                flate2::FlushDecompress::None,
            )
            .map_err(|e| refusal(format!("invalid ZIP deflate: {e}")))?;
        if decoder.total_out() > expected {
            return Err(refusal("ZIP actual bytes exceed declared size"));
        }
        if status == flate2::Status::StreamEnd {
            if decoder.total_in() != input.len() as u64 || decoder.total_out() != expected {
                return Err(refusal("ZIP deflate length/trailing/multistream mismatch"));
            }
            return Ok(());
        }
        if before_in == decoder.total_in() && before_out == decoder.total_out() {
            return Err(refusal("truncated ZIP deflate stream"));
        }
    }
}
