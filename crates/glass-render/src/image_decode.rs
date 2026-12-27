//! Decoders for JPEG, GIF, and WebP images.
//!
//! Every decoder returns straight RGBA pixels in the same layout as the PNG
//! decoder. Dimension checks run before pixel buffers are allocated.

use std::io::Cursor;

pub(crate) const MAX_SIDE: u32 = 4096;
pub(crate) const MAX_PIXELS: u64 = 8_000_000;

pub(crate) fn check_dimensions(label: &str, width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(format!(
            "{label} is too large ({width}x{height}; limit {MAX_SIDE} per side and {MAX_PIXELS} pixels)"
        ));
    }
    Ok(())
}

/// Decode a JPEG image into RGBA pixels.
pub(crate) fn decode_jpeg(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    decoder
        .read_info()
        .map_err(|e| format!("cannot read JPEG header: {e}"))?;
    let info = decoder
        .info()
        .ok_or_else(|| "JPEG header is missing".to_string())?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    check_dimensions("JPEG", width, height)?;
    let pixels = (width as usize) * (height as usize);
    let decoded = decoder
        .decode()
        .map_err(|e| format!("cannot decode JPEG: {e}"))?;
    let data = match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => {
            if decoded.len() != pixels {
                return Err("unexpected JPEG buffer size".to_string());
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for &gray in &decoded {
                out.extend_from_slice(&[gray, gray, gray, 255]);
            }
            out
        }
        jpeg_decoder::PixelFormat::RGB24 => {
            if decoded.len() != pixels * 3 {
                return Err("unexpected JPEG buffer size".to_string());
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for pixel in decoded.as_chunks::<3>().0 {
                out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
            out
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            if decoded.len() != pixels * 4 {
                return Err("unexpected JPEG buffer size".to_string());
            }
            // The JPEG decoder stores inverted CMYK samples. Convert to RGB
            // with the standard (1 - C)(1 - K) formula.
            let mut out = Vec::with_capacity(pixels * 4);
            for pixel in decoded.as_chunks::<4>().0 {
                let c = u16::from(pixel[0]);
                let m = u16::from(pixel[1]);
                let y = u16::from(pixel[2]);
                let k = u16::from(pixel[3]);
                let r = (255 - c) * (255 - k) / 255;
                let g = (255 - m) * (255 - k) / 255;
                let b = (255 - y) * (255 - k) / 255;
                out.extend_from_slice(&[r as u8, g as u8, b as u8, 255]);
            }
            out
        }
        jpeg_decoder::PixelFormat::L16 => {
            return Err("16-bit grayscale JPEG is not supported".to_string());
        }
    };
    Ok((width, height, data))
}

/// Decode the first frame of a GIF into RGBA pixels. The result uses the
/// logical screen size, with the frame drawn at its offset.
pub(crate) fn decode_gif(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options.set_memory_limit(gif::MemoryLimit::Bytes(
        std::num::NonZeroU64::new(32 * 1024 * 1024).expect("nonzero GIF memory limit"),
    ));
    let mut decoder = options
        .read_info(Cursor::new(bytes))
        .map_err(|e| format!("cannot read GIF header: {e}"))?;
    let width = u32::from(decoder.width());
    let height = u32::from(decoder.height());
    check_dimensions("GIF", width, height)?;
    let frame = decoder
        .read_next_frame()
        .map_err(|e| format!("cannot decode GIF: {e}"))?
        .ok_or_else(|| "GIF has no frames".to_string())?;
    let frame_w = usize::from(frame.width);
    let frame_h = usize::from(frame.height);
    let left = usize::from(frame.left);
    let top = usize::from(frame.top);
    let canvas_w = width as usize;
    let canvas_h = height as usize;
    if frame_w == 0 || frame_h == 0 {
        return Err("GIF frame is empty".to_string());
    }
    if frame_w.checked_mul(frame_h).is_none()
        || left
            .checked_add(frame_w)
            .is_none_or(|right| right > canvas_w)
        || top
            .checked_add(frame_h)
            .is_none_or(|bottom| bottom > canvas_h)
        || frame.buffer.len() != frame_w * frame_h * 4
    {
        return Err("GIF frame does not fit the image".to_string());
    }
    let mut data = vec![0u8; canvas_w * canvas_h * 4];
    for row in 0..frame_h {
        let source = &frame.buffer[row * frame_w * 4..(row + 1) * frame_w * 4];
        let start = ((top + row) * canvas_w + left) * 4;
        data[start..start + frame_w * 4].copy_from_slice(source);
    }
    Ok((width, height, data))
}

/// Decode a WebP image (lossy, lossless, or the first frame of an animation)
/// into RGBA pixels.
pub(crate) fn decode_webp(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes))
        .map_err(|e| format!("cannot read WebP header: {e}"))?;
    let (width, height) = decoder.dimensions();
    check_dimensions("WebP", width, height)?;
    let has_alpha = decoder.has_alpha();
    let expected = (width as usize) * (height as usize) * if has_alpha { 4 } else { 3 };
    if decoder.output_buffer_size() != Some(expected) {
        return Err("WebP output buffer size is invalid".to_string());
    }
    let mut raw = vec![0u8; expected];
    decoder
        .read_image(&mut raw)
        .map_err(|e| format!("cannot decode WebP: {e}"))?;
    let data = if has_alpha {
        raw
    } else {
        let pixels = (width as usize) * (height as usize);
        let mut out = Vec::with_capacity(pixels * 4);
        for pixel in raw.as_chunks::<3>().0 {
            out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
        out
    };
    Ok((width, height, data))
}
