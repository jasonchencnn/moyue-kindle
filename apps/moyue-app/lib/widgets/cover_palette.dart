import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/painting.dart';

/// Averages the opaque pixels of a RGBA image into one spindle colour.
///
/// Saturated pixels weigh more than grey ones so a cover's accent colour wins
/// over its paper background. The result is pinned to a dark lightness so the
/// white spine title keeps its contrast. Pure function: no decoding, so shelf
/// tests can check it with synthetic pixels.
Color coverThemeColor(
  Uint8List rgba, {
  required int width,
  required int height,
  int? stride,
}) {
  final rowBytes = stride ?? width * 4;
  var red = 0.0;
  var green = 0.0;
  var blue = 0.0;
  var weight = 0.0;
  for (var y = 0; y < height; y++) {
    final row = y * rowBytes;
    for (var x = 0; x < width; x++) {
      final at = row + x * 4;
      if (at + 3 >= rgba.length) break;
      if (rgba[at + 3] < 128) continue;
      final r = rgba[at];
      final g = rgba[at + 1];
      final b = rgba[at + 2];
      final maxChannel = r > g ? (r > b ? r : b) : (g > b ? g : b);
      final minChannel = r < g ? (r < b ? r : b) : (g < b ? g : b);
      final luminance = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
      if (luminance < .05 || luminance > .96) continue;
      final saturation = maxChannel == 0
          ? 0.0
          : (maxChannel - minChannel) / maxChannel;
      final sample = .35 + saturation * 1.6;
      red += r * sample;
      green += g * sample;
      blue += b * sample;
      weight += sample;
    }
  }
  if (weight == 0) return const Color(0xff55524a);
  final average = Color.fromARGB(
    255,
    (red / weight).round().clamp(0, 255),
    (green / weight).round().clamp(0, 255),
    (blue / weight).round().clamp(0, 255),
  );
  final hsl = HSLColor.fromColor(average);
  return hsl
      .withSaturation(hsl.saturation.clamp(.18, .72))
      .withLightness(.30)
      .toColor();
}

/// Decodes a cover once per book and caches the resulting theme colour.
class CoverPalette {
  CoverPalette._();

  static final _cache = <String, Future<Color?>>{};

  /// Returns the cached theme colour for [bytes] under [key].
  static Future<Color?> of(String key, Uint8List bytes) =>
      _cache.putIfAbsent(key, () => _extract(bytes));

  static Future<Color?> _extract(Uint8List bytes) async {
    ui.Codec? codec;
    ui.Image? image;
    try {
      codec = await ui.instantiateImageCodec(
        bytes,
        targetWidth: 32,
        targetHeight: 48,
      );
      image = (await codec.getNextFrame()).image;
      final data = await image.toByteData(format: ui.ImageByteFormat.rawRgba);
      if (data == null) return null;
      return coverThemeColor(
        data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes),
        width: image.width,
        height: image.height,
        stride: image.width * 4,
      );
    } catch (_) {
      // A broken cover keeps the shelf's generated colour.
      return null;
    } finally {
      image?.dispose();
      codec?.dispose();
    }
  }
}
