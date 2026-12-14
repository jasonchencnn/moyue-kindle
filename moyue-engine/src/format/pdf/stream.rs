use std::borrow::Cow;
use std::io::Read;

use flate2::{Decompress, FlushDecompress, Status};
use lopdf::{filters::png, DecompressError, Dictionary, Document, Error, Object, Result, Stream};
use weezl::{decode::Decoder, BitOrder, LzwStatus};

pub(super) fn decode_stream(doc: &Document, stream: &Stream, limit: usize) -> Result<Vec<u8>> {
    let filters = match optional_entry(doc, &stream.dict, b"Filter")? {
        None | Some(Object::Null) => &[],
        Some(Object::Array(filters)) => filters.as_slice(),
        Some(filter) => std::slice::from_ref(filter),
    };
    if filters.len() > Stream::MAX_FILTERS {
        return Err(DecompressError::TooManyFilters {
            count: filters.len(),
            limit: Stream::MAX_FILTERS,
        }
        .into());
    }
    let params = optional_entry(doc, &stream.dict, b"DecodeParms")?;
    if let Some(Object::Array(params)) = params {
        if params.len() != filters.len() {
            return Err(invalid("DecodeParms", "参数数组长度与 Filter 不一致"));
        }
    }

    let mut data = Cow::Borrowed(stream.content.as_slice());
    for (index, filter) in filters.iter().enumerate() {
        let filter = doc.dereference(filter)?.1.as_name()?;
        let params = match params {
            Some(Object::Array(params)) => Some(doc.dereference(&params[index])?.1),
            value => value,
        };
        let params = match params {
            None | Some(Object::Null) => None,
            Some(value) => Some(value.as_dict()?),
        };
        let decoded = match filter {
            b"FlateDecode" | b"Fl" => predictor(inflate(&data, limit)?, params)?,
            b"LZWDecode" | b"LZW" => predictor(lzw(&data, params, limit)?, params)?,
            b"ASCIIHexDecode" | b"AHx" => ascii_hex(&data, limit)?,
            b"ASCII85Decode" | b"A85" => ascii85(&data, limit)?,
            b"RunLengthDecode" | b"RL" => run_length(&data, limit)?,
            b"BrotliDecode" => brotli(&data, limit)?,
            _ => {
                return Err(invalid(
                    "Filter",
                    format!("不支持 {}", String::from_utf8_lossy(filter)),
                ));
            }
        };
        data = Cow::Owned(decoded);
    }
    check_size(data.len(), limit)?;
    Ok(data.into_owned())
}

fn optional_entry<'a>(
    doc: &'a Document,
    dict: &'a Dictionary,
    key: &[u8],
) -> Result<Option<&'a Object>> {
    dict.get(key)
        .ok()
        .map(|value| doc.dereference(value).map(|(_, resolved)| resolved))
        .transpose()
}

fn inflate(input: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut decoder = Decompress::new(true);
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let input_at = decoder.total_in() as usize;
        let output_at = decoder.total_out() as usize;
        let status = decoder
            .decompress(&input[input_at..], &mut buffer, FlushDecompress::None)
            .map_err(|error| invalid("Flate", error))?;
        let output_end = decoder.total_out() as usize;
        append(&mut output, &buffer[..output_end - output_at], limit)?;
        let input_end = decoder.total_in() as usize;
        if status == Status::StreamEnd {
            return if input_end == input.len() {
                Ok(output)
            } else {
                Err(invalid("Flate", "结束标记后有多余数据"))
            };
        }
        if input_end == input_at && output_end == output_at {
            return Err(invalid("Flate", "数据流截断"));
        }
    }
}

fn lzw(data: &[u8], params: Option<&Dictionary>, limit: usize) -> Result<Vec<u8>> {
    let mut decoder = match parameter(params, b"EarlyChange", 1)? {
        0 => Decoder::new(BitOrder::Msb, 8),
        1 => Decoder::with_tiff_size_switch(BitOrder::Msb, 8),
        _ => return Err(invalid("LZW", "EarlyChange 必须为 0 或 1")),
    };
    let mut input = data;
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        // weezl can prefetch up to eight bytes. At the tail, drain buffered
        // output and codes before offering another byte.
        let result = if input.len() > 8 {
            decoder.decode_bytes(&input[..input.len() - 8], &mut buffer)
        } else {
            let buffered = decoder.decode_bytes(&[], &mut buffer);
            if buffered.consumed_out == 0
                && matches!(buffered.status, Ok(LzwStatus::Ok | LzwStatus::NoProgress))
            {
                decoder.decode_bytes(&input[..input.len().min(1)], &mut buffer)
            } else {
                buffered
            }
        };
        let status = result.status.map_err(|error| invalid("LZW", error))?;
        input = &input[result.consumed_in..];
        append(&mut output, &buffer[..result.consumed_out], limit)?;
        if matches!(status, LzwStatus::Done) {
            if !input.is_empty() {
                return Err(invalid("LZW", "结束标记后有多余数据"));
            }
            // EOD ends in 100000001 at every code width. Within the last
            // byte its final 1 can only be followed by up to seven zero bits.
            // A set padding bit cannot imitate EOD: the two patterns would
            // overlap its seven interior zeros.
            let [.., high, low] = data else {
                return Err(invalid("LZW", "数据流截断或缺少结束码"));
            };
            let tail = u16::from_be_bytes([*high, *low]);
            let padding = tail.trailing_zeros();
            if padding >= 8 || (tail >> padding) & 0x1ff != 257 {
                return Err(invalid("LZW", "结束码后有非零填充位"));
            }
            return Ok(output);
        }
        if result.consumed_in == 0 && result.consumed_out == 0 {
            return Err(invalid("LZW", "数据流截断或缺少结束码"));
        }
    }
}

fn brotli(input: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut decoder = brotli_decompressor::Decompressor::new(input, 4096);
    let mut output = Vec::new();
    (&mut decoder)
        .take(limit as u64 + 1)
        .read_to_end(&mut output)
        .map_err(|error| invalid("Brotli", error))?;
    check_size(output.len(), limit)?;
    // Read again so the decoder also checks bytes prefetched into its own buffer.
    let mut extra = [0];
    if decoder
        .read(&mut extra)
        .map_err(|error| invalid("Brotli", error))?
        != 0
        || !decoder.get_ref().is_empty()
    {
        return Err(invalid("Brotli", "结束标记后有多余数据"));
    }
    Ok(output)
}

fn ascii_hex(input: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut high = None;
    let mut input = input.iter().copied().filter(|&byte| !pdf_whitespace(byte));
    while let Some(byte) = input.next() {
        if byte == b'>' && input.next().is_none() {
            if let Some(high) = high {
                append(&mut output, &[high << 4], limit)?;
            }
            return Ok(output);
        }
        let digit = (byte as char)
            .to_digit(16)
            .ok_or_else(|| invalid("ASCIIHex", "无效字符或结束标记后有多余数据"))?
            as u8;
        if let Some(high) = high.take() {
            append(&mut output, &[(high << 4) | digit], limit)?;
        } else {
            high = Some(digit);
        }
    }
    Err(invalid("ASCIIHex", "缺少 > 结束标记"))
}

fn ascii85(input: &[u8], limit: usize) -> Result<Vec<u8>> {
    let end = input
        .iter()
        .rposition(|&byte| !pdf_whitespace(byte))
        .map_or(0, |i| i + 1);
    let data = input[..end]
        .strip_suffix(b"~>")
        .ok_or_else(|| invalid("ASCII85", "缺少 ~> 结束标记"))?;
    let mut output = Vec::new();
    let mut value = 0_u32;
    let mut count = 0;
    for byte in data.iter().copied().filter(|&byte| !pdf_whitespace(byte)) {
        match byte {
            b'z' if count == 0 => append(&mut output, &[0; 4], limit)?,
            b'!'..=b'u' => {
                value = ascii85_digit(value, byte - b'!')?;
                count += 1;
                if count == 5 {
                    append(&mut output, &value.to_be_bytes(), limit)?;
                    count = 0;
                    value = 0;
                }
            }
            _ => return Err(invalid("ASCII85", "无效字符或分组")),
        }
    }
    if count == 1 {
        return Err(invalid("ASCII85", "末尾分组只有一个字符"));
    }
    if count > 1 {
        for _ in count..5 {
            value = ascii85_digit(value, 84)?;
        }
        append(&mut output, &value.to_be_bytes()[..count - 1], limit)?;
    }
    Ok(output)
}

fn ascii85_digit(value: u32, digit: u8) -> Result<u32> {
    value
        .checked_mul(85)
        .and_then(|value| value.checked_add(u32::from(digit)))
        .ok_or_else(|| invalid("ASCII85", "分组数值超出 32 位"))
}

fn run_length(mut input: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    while let Some((&length, rest)) = input.split_first() {
        match length {
            128 if rest.is_empty() => return Ok(output),
            128 => return Err(invalid("RunLength", "结束标记后有多余数据")),
            0..=127 => {
                let (literal, remaining) = rest
                    .split_at_checked(usize::from(length) + 1)
                    .ok_or_else(|| invalid("RunLength", "字面量截断"))?;
                append(&mut output, literal, limit)?;
                input = remaining;
            }
            _ => {
                let (&byte, remaining) = rest
                    .split_first()
                    .ok_or_else(|| invalid("RunLength", "重复字节缺失"))?;
                let end = output.len() + 257 - usize::from(length);
                check_size(end, limit)?;
                output.resize(end, byte);
                input = remaining;
            }
        }
    }
    Err(invalid("RunLength", "缺少结束标记"))
}

fn predictor(mut data: Vec<u8>, params: Option<&Dictionary>) -> Result<Vec<u8>> {
    let kind = parameter(params, b"Predictor", 1)?;
    match kind {
        1 => return Ok(data),
        2 | 10..=15 => {}
        _ => return Err(invalid("Predictor", "不支持的预测器")),
    }
    let positive = |key, default| {
        usize::try_from(parameter(params, key, default)?)
            .ok()
            .filter(|&value| value > 0)
            .ok_or_else(|| invalid("Predictor", "列数和颜色数必须为正整数"))
    };
    let colors = positive(b"Colors", 1)?;
    let columns = positive(b"Columns", 1)?;
    let bits = match parameter(params, b"BitsPerComponent", 8)? {
        bits @ (1 | 2 | 4 | 8 | 16) => bits as usize,
        _ => return Err(invalid("Predictor", "无效的 BitsPerComponent")),
    };
    let pixel_bits = colors.checked_mul(bits);
    let row_bits = pixel_bits
        .and_then(|width| width.checked_mul(columns))
        .ok_or_else(|| invalid("Predictor", "行宽溢出"))?;
    let row_bytes = row_bits.div_ceil(8);
    if kind != 2 {
        let bpp = (colors * bits).div_ceil(8);
        return png::decode_frame(&data, bpp, row_bytes)
            .map_err(|error| invalid("PNG Predictor", error));
    }
    if !data.len().is_multiple_of(row_bytes) {
        return Err(invalid("TIFF Predictor", "数据流包含不完整的行"));
    }
    for row in data.chunks_exact_mut(row_bytes) {
        reverse_tiff_row(row, row_bits, colors * bits, bits);
    }
    Ok(data)
}

fn reverse_tiff_row(row: &mut [u8], row_bits: usize, pixel_bits: usize, bits: usize) {
    for offset in (pixel_bits..row_bits).step_by(bits) {
        let prior = offset - pixel_bits;
        if bits == 16 {
            let value = |at: usize| u16::from_be_bytes([row[at / 8], row[at / 8 + 1]]);
            let sum = value(offset).wrapping_add(value(prior));
            row[offset / 8..offset / 8 + 2].copy_from_slice(&sum.to_be_bytes());
        } else {
            let mask = ((1_u16 << bits) - 1) as u8;
            let shift = 8 - bits - offset % 8;
            let prior_shift = 8 - bits - prior % 8;
            let value = (row[offset / 8] >> shift) & mask;
            let left = (row[prior / 8] >> prior_shift) & mask;
            let sum = value.wrapping_add(left) & mask;
            row[offset / 8] = (row[offset / 8] & !(mask << shift)) | (sum << shift);
        }
    }
}

fn parameter(params: Option<&Dictionary>, key: &[u8], default: i64) -> Result<i64> {
    params
        .and_then(|dict| dict.get(key).ok())
        .map_or(Ok(default), Object::as_i64)
}

fn pdf_whitespace(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 12 | b'\r' | b' ')
}

fn append(output: &mut Vec<u8>, data: &[u8], limit: usize) -> Result<()> {
    check_size(output.len() + data.len(), limit)?;
    output.extend_from_slice(data);
    Ok(())
}

fn check_size(size: usize, limit: usize) -> Result<()> {
    if size > limit {
        return Err(DecompressError::MemoryLimitExceeded { limit }.into());
    }
    Ok(())
}

fn invalid(filter: &str, detail: impl std::fmt::Display) -> Error {
    Error::InvalidStream(format!("PDF {filter}：{detail}"))
}
