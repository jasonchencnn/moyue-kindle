// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Pure frontend e-ink image processing:
// - 4 filters: Threshold line art, Floyd-Steinberg dithering, Atkinson dithering, 16-level grayscale
// - One-click white background removal
// - Area-average downsampling + compact Grayscale/Grayscale+Alpha PNG encoding (<= 40KB)

export const FILTER_MODES = Object.freeze({
  threshold: '黑白线稿 (Threshold)',
  floyd_steinberg: 'Floyd-Steinberg 抖动',
  atkinson: 'Atkinson 抖动',
  gray16: '16 级灰度',
});

export const DEFAULT_MAX_IMAGE_BYTES = 40 * 1024; // 40KB target budget

/**
 * Compute perceptual luminance (0..255) from RGB channels.
 */
export function rgbToLuma(r, g, b) {
  return 0.299 * r + 0.587 * g + 0.114 * b;
}

/**
 * Quantize a single 0..255 luminance value to one of the 16 discrete e-ink levels
 * (0, 17, 34, ..., 255).
 */
export function quantizeGray16(luma) {
  const level = Math.max(0, Math.min(15, Math.round((luma * 15) / 255)));
  return level * 17;
}

/**
 * One-click white background removal: converts near-white pixels to alpha=0.
 * Operates on a cloned Uint8ClampedArray so the caller's source buffer stays intact.
 */
export function removeWhiteBackground(rgba, width, height, { threshold = 240, feather = 10 } = {}) {
  const out = new Uint8ClampedArray(rgba);
  const low = Math.max(0, threshold - Math.max(0, feather));
  const span = Math.max(1, threshold - low);

  for (let i = 0; i < width * height * 4; i += 4) {
    const a = out[i + 3];
    if (a === 0) continue;
    const luma = rgbToLuma(out[i], out[i + 1], out[i + 2]);
    if (luma >= threshold) {
      out[i + 3] = 0;
    } else if (feather > 0 && luma > low) {
      const ratio = 1 - (luma - low) / span;
      out[i + 3] = Math.round(a * ratio);
    }
  }
  return out;
}

/**
 * Area-average RGBA downsampler (clean anti-aliased scaling prior to dithering).
 */
export function downsampleRgba(rgba, srcW, srcH, dstW, dstH) {
  const targetW = Math.max(1, Math.round(dstW));
  const targetH = Math.max(1, Math.round(dstH));
  if (targetW === srcW && targetH === srcH) {
    return { data: new Uint8ClampedArray(rgba), width: srcW, height: srcH };
  }

  const out = new Uint8ClampedArray(targetW * targetH * 4);
  const scaleX = srcW / targetW;
  const scaleY = srcH / targetH;

  for (let y = 0; y < targetH; y += 1) {
    const sy0 = Math.floor(y * scaleY);
    const sy1 = Math.max(sy0 + 1, Math.min(srcH, Math.ceil((y + 1) * scaleY)));
    for (let x = 0; x < targetW; x += 1) {
      const sx0 = Math.floor(x * scaleX);
      const sx1 = Math.max(sx0 + 1, Math.min(srcW, Math.ceil((x + 1) * scaleX)));

      let rSum = 0;
      let gSum = 0;
      let bSum = 0;
      let aSum = 0;
      let count = 0;
      for (let sy = sy0; sy < sy1; sy += 1) {
        const row = sy * srcW;
        for (let sx = sx0; sx < sx1; sx += 1) {
          const idx = (row + sx) * 4;
          const alpha = rgba[idx + 3];
          aSum += alpha;
          // Premultiply so transparent white doesn't bleed dark/bright halos
          const weight = alpha / 255;
          rSum += rgba[idx] * weight;
          gSum += rgba[idx + 1] * weight;
          bSum += rgba[idx + 2] * weight;
          count += 1;
        }
      }
      const dstIdx = (y * targetW + x) * 4;
      const avgAlpha = aSum / count;
      if (avgAlpha <= 0.5) {
        out[dstIdx] = 255;
        out[dstIdx + 1] = 255;
        out[dstIdx + 2] = 255;
        out[dstIdx + 3] = 0;
      } else {
        const wSum = aSum / 255;
        out[dstIdx] = Math.round(rSum / wSum);
        out[dstIdx + 1] = Math.round(gSum / wSum);
        out[dstIdx + 2] = Math.round(bSum / wSum);
        out[dstIdx + 3] = Math.round(avgAlpha);
      }
    }
  }
  return { data: out, width: targetW, height: targetH };
}

/**
 * Apply one of the 4 e-ink filters to an RGBA buffer.
 *
 * Modes:
 * - 'threshold': 1-bit black/white line art (0 or 255)
 * - 'floyd_steinberg': Floyd-Steinberg error diffusion (0 or 255)
 * - 'atkinson': Atkinson error diffusion (0 or 255, high contrast on e-ink)
 * - 'gray16': 16-level discrete e-ink grayscale (0, 17, ..., 255)
 */
export function applyDitherFilter(rgba, width, height, mode = 'atkinson', options = {}) {
  const {
    threshold = 140,
    removeWhite = false,
    whiteThreshold = 240,
    contrast = 1.0,
  } = options;

  const prepared = removeWhite
    ? removeWhiteBackground(rgba, width, height, { threshold: whiteThreshold })
    : new Uint8ClampedArray(rgba);

  const pixelCount = width * height;
  const lumas = new Float32Array(pixelCount);
  const alphas = new Uint8Array(pixelCount);

  for (let i = 0; i < pixelCount; i += 1) {
    const idx = i * 4;
    const alpha = prepared[idx + 3];
    alphas[i] = alpha;
    // Composite translucent pixels over white paper (255) before luminance calculation
    const aNorm = alpha / 255;
    const rawLuma = rgbToLuma(prepared[idx], prepared[idx + 1], prepared[idx + 2]);
    const composited = rawLuma * aNorm + 255 * (1 - aNorm);
    const adjusted = Math.max(0, Math.min(255, (composited - 128) * contrast + 128));
    lumas[i] = adjusted;
  }

  const out = new Uint8ClampedArray(pixelCount * 4);

  if (mode === 'threshold') {
    for (let i = 0; i < pixelCount; i += 1) {
      const v = lumas[i] >= threshold ? 255 : 0;
      const idx = i * 4;
      out[idx] = v;
      out[idx + 1] = v;
      out[idx + 2] = v;
      out[idx + 3] = alphas[i] < 128 ? 0 : 255;
    }
    return { data: out, width, height, mode, levels: 2 };
  }

  if (mode === 'gray16') {
    for (let i = 0; i < pixelCount; i += 1) {
      const v = quantizeGray16(lumas[i]);
      const idx = i * 4;
      out[idx] = v;
      out[idx + 1] = v;
      out[idx + 2] = v;
      out[idx + 3] = alphas[i] < 16 ? 0 : alphas[i];
    }
    return { data: out, width, height, mode, levels: 16 };
  }

  if (mode === 'floyd_steinberg') {
    const buf = new Float32Array(lumas);
    for (let y = 0; y < height; y += 1) {
      for (let x = 0; x < width; x += 1) {
        const i = y * width + x;
        const idx = i * 4;
        if (alphas[i] < 128) {
          out[idx] = 255;
          out[idx + 1] = 255;
          out[idx + 2] = 255;
          out[idx + 3] = 0;
          continue;
        }
        const oldVal = buf[i];
        const newVal = oldVal >= threshold ? 255 : 0;
        const err = oldVal - newVal;
        out[idx] = newVal;
        out[idx + 1] = newVal;
        out[idx + 2] = newVal;
        out[idx + 3] = 255;

        if (x + 1 < width) buf[i + 1] += (err * 7) / 16;
        if (y + 1 < height) {
          const nextRow = (y + 1) * width;
          if (x > 0) buf[nextRow + x - 1] += (err * 3) / 16;
          buf[nextRow + x] += (err * 5) / 16;
          if (x + 1 < width) buf[nextRow + x + 1] += (err * 1) / 16;
        }
      }
    }
    return { data: out, width, height, mode, levels: 2 };
  }

  // Default: Atkinson dithering (6 neighbors * 1/8 = 6/8 error diffused -> crisp highlights on e-ink)
  const buf = new Float32Array(lumas);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const i = y * width + x;
      const idx = i * 4;
      if (alphas[i] < 128) {
        out[idx] = 255;
        out[idx + 1] = 255;
        out[idx + 2] = 255;
        out[idx + 3] = 0;
        continue;
      }
      const oldVal = buf[i];
      const newVal = oldVal >= threshold ? 255 : 0;
      const share = (oldVal - newVal) / 8;
      out[idx] = newVal;
      out[idx + 1] = newVal;
      out[idx + 2] = newVal;
      out[idx + 3] = 255;

      if (x + 1 < width) buf[i + 1] += share;
      if (x + 2 < width) buf[i + 2] += share;
      if (y + 1 < height) {
        const r1 = (y + 1) * width;
        if (x > 0) buf[r1 + x - 1] += share;
        buf[r1 + x] += share;
        if (x + 1 < width) buf[r1 + x + 1] += share;
      }
      if (y + 2 < height) {
        buf[(y + 2) * width + x] += share;
      }
    }
  }
  return { data: out, width, height, mode: 'atkinson', levels: 2 };
}

// --- Pure JS compact Grayscale / Grayscale+Alpha PNG Encoder ---

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes) {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) {
    c = CRC_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function adler32(bytes) {
  let a = 1;
  let b = 0;
  for (let i = 0; i < bytes.length; i += 1) {
    a = (a + bytes[i]) % 65521;
    b = (b + a) % 65521;
  }
  return ((b << 16) | a) >>> 0;
}

function writeU32BE(buf, offset, value) {
  buf[offset] = (value >>> 24) & 0xff;
  buf[offset + 1] = (value >>> 16) & 0xff;
  buf[offset + 2] = (value >>> 8) & 0xff;
  buf[offset + 3] = value & 0xff;
}

function makePngChunk(typeStr, data) {
  const chunk = new Uint8Array(12 + data.length);
  writeU32BE(chunk, 0, data.length);
  for (let i = 0; i < 4; i += 1) {
    chunk[4 + i] = typeStr.charCodeAt(i);
  }
  chunk.set(data, 8);
  const crc = crc32(chunk.subarray(4, 8 + data.length));
  writeU32BE(chunk, 8 + data.length, crc);
  return chunk;
}

function zlibStoreFallback(raw) {
  const blocks = [];
  const maxBlock = 65535;
  let offset = 0;
  while (offset < raw.length || blocks.length === 0) {
    const len = Math.min(maxBlock, raw.length - offset);
    const isFinal = offset + len >= raw.length ? 1 : 0;
    const header = new Uint8Array(5);
    header[0] = isFinal;
    header[1] = len & 0xff;
    header[2] = (len >>> 8) & 0xff;
    const nlen = (~len) & 0xffff;
    header[3] = nlen & 0xff;
    header[4] = (nlen >>> 8) & 0xff;
    blocks.push(header, raw.subarray(offset, offset + len));
    offset += len;
  }
  const totalLen = 2 + blocks.reduce((acc, b) => acc + b.length, 0) + 4;
  const out = new Uint8Array(totalLen);
  out[0] = 0x78;
  out[1] = 0x01;
  let pos = 2;
  for (const part of blocks) {
    out.set(part, pos);
    pos += part.length;
  }
  writeU32BE(out, pos, adler32(raw));
  return out;
}

async function zlibDeflate(raw) {
  if (typeof CompressionStream === 'function') {
    const stream = new CompressionStream('deflate');
    const writer = stream.writable.getWriter();
    writer.write(raw);
    writer.close();
    const chunks = [];
    const reader = stream.readable.getReader();
    let total = 0;
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      chunks.push(value);
      total += value.length;
    }
    const merged = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
      merged.set(chunk, offset);
      offset += chunk.length;
    }
    return merged;
  }
  return zlibStoreFallback(raw);
}

/**
 * Encode an e-ink RGBA buffer into a minimal valid PNG:
 * - Uses 1-bit Grayscale (colorType=0, bitDepth=1) when opaque & 2-level -> ultra-compact!
 * - Uses 4-bit Grayscale (colorType=0, bitDepth=4) when opaque & 16-level -> 2x smaller than 8-bit!
 * - Uses 8-bit Grayscale+Alpha (colorType=4, bitDepth=8) when transparency is present.
 */
export async function encodeGrayPng(rgba, width, height) {
  let hasAlpha = false;
  let isBinary = true;
  let isGray16 = true;

  for (let i = 0; i < width * height * 4; i += 4) {
    if (rgba[i + 3] < 255) {
      hasAlpha = true;
      break;
    }
    const v = rgba[i];
    if (v !== 0 && v !== 255) isBinary = false;
    if (v % 17 !== 0) isGray16 = false;
  }

  let bitDepth;
  let colorType;
  let scanlines;

  if (!hasAlpha && isBinary) {
    bitDepth = 1;
    colorType = 0;
    const rowBytes = Math.ceil(width / 8);
    scanlines = new Uint8Array((rowBytes + 1) * height);
    for (let y = 0; y < height; y += 1) {
      const rowStart = y * (rowBytes + 1);
      scanlines[rowStart] = 0; // filter None
      for (let x = 0; x < width; x += 1) {
        const v = rgba[(y * width + x) * 4];
        if (v >= 128) {
          scanlines[rowStart + 1 + (x >> 3)] |= (0x80 >> (x & 7));
        }
      }
    }
  } else if (!hasAlpha && isGray16) {
    bitDepth = 4;
    colorType = 0;
    const rowBytes = Math.ceil(width / 2);
    scanlines = new Uint8Array((rowBytes + 1) * height);
    for (let y = 0; y < height; y += 1) {
      const rowStart = y * (rowBytes + 1);
      scanlines[rowStart] = 0;
      for (let x = 0; x < width; x += 1) {
        const nibble = Math.round(rgba[(y * width + x) * 4] / 17) & 0x0f;
        const byteIdx = rowStart + 1 + (x >> 1);
        if ((x & 1) === 0) {
          scanlines[byteIdx] |= nibble << 4;
        } else {
          scanlines[byteIdx] |= nibble;
        }
      }
    }
  } else if (!hasAlpha) {
    bitDepth = 8;
    colorType = 0;
    scanlines = new Uint8Array((width + 1) * height);
    for (let y = 0; y < height; y += 1) {
      const rowStart = y * (width + 1);
      scanlines[rowStart] = 0;
      for (let x = 0; x < width; x += 1) {
        scanlines[rowStart + 1 + x] = rgba[(y * width + x) * 4];
      }
    }
  } else {
    bitDepth = 8;
    colorType = 4; // Grayscale + Alpha
    scanlines = new Uint8Array((width * 2 + 1) * height);
    for (let y = 0; y < height; y += 1) {
      const rowStart = y * (width * 2 + 1);
      scanlines[rowStart] = 0;
      for (let x = 0; x < width; x += 1) {
        const idx = (y * width + x) * 4;
        scanlines[rowStart + 1 + x * 2] = rgba[idx];
        scanlines[rowStart + 1 + x * 2 + 1] = rgba[idx + 3];
      }
    }
  }

  const ihdr = new Uint8Array(13);
  writeU32BE(ihdr, 0, width);
  writeU32BE(ihdr, 4, height);
  ihdr[8] = bitDepth;
  ihdr[9] = colorType;
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const compressed = await zlibDeflate(scanlines);
  const sig = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdrChunk = makePngChunk('IHDR', ihdr);
  const idatChunk = makePngChunk('IDAT', compressed);
  const iendChunk = makePngChunk('IEND', new Uint8Array(0));

  const png = new Uint8Array(sig.length + ihdrChunk.length + idatChunk.length + iendChunk.length);
  let pos = 0;
  for (const part of [sig, ihdrChunk, idatChunk, iendChunk]) {
    png.set(part, pos);
    pos += part.length;
  }
  return png;
}

export function uint8ToBase64(bytes) {
  if (typeof Buffer !== 'undefined') {
    return Buffer.from(bytes).toString('base64');
  }
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/**
 * Full pipeline: downsample (keeping aspect ratio) -> apply e-ink filter (+ optional white cutout)
 * -> encode compact grayscale PNG -> iteratively shrink dimensions until byteLength <= maxBytes (default 40KB).
 */
export async function processImageToEinkPng(rgba, srcWidth, srcHeight, options = {}) {
  const {
    mode = 'atkinson',
    threshold = 140,
    removeWhite = false,
    whiteThreshold = 240,
    contrast = 1.0,
    maxDimension = 360,
    maxBytes = DEFAULT_MAX_IMAGE_BYTES,
  } = options;

  let scale = Math.min(1, maxDimension / Math.max(srcWidth, srcHeight));
  let bestResult = null;

  for (let attempt = 0; attempt < 8; attempt += 1) {
    const targetW = Math.max(16, Math.round(srcWidth * scale));
    const targetH = Math.max(16, Math.round(srcHeight * scale));
    const resized = downsampleRgba(rgba, srcWidth, srcHeight, targetW, targetH);
    const filtered = applyDitherFilter(resized.data, resized.width, resized.height, mode, {
      threshold,
      removeWhite,
      whiteThreshold,
      contrast,
    });
    const pngBytes = await encodeGrayPng(filtered.data, filtered.width, filtered.height);
    bestResult = {
      pngBytes,
      dataUrl: `data:image/png;base64,${uint8ToBase64(pngBytes)}`,
      rgba: filtered.data,
      width: filtered.width,
      height: filtered.height,
      byteLength: pngBytes.length,
      withinBudget: pngBytes.length <= maxBytes,
      mode: filtered.mode,
    };
    if (pngBytes.length <= maxBytes || (targetW <= 24 && targetH <= 24)) {
      break;
    }
    scale *= 0.78;
  }

  return bestResult;
}
