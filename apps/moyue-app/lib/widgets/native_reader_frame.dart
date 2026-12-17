import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';

/// Measures the native page area after all reader controls and padding.
class ReaderViewport extends StatelessWidget {
  const ReaderViewport({
    super.key,
    required this.state,
    required this.child,
    this.spread = false,
    this.secondary = false,
  });

  final AppState state;
  final Widget child;
  final bool spread;
  final bool secondary;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      state.setReaderViewport(
        constraints.maxWidth,
        constraints.maxHeight,
        MediaQuery.devicePixelRatioOf(context),
        spread: spread,
        secondary: secondary,
      );
      return child;
    },
  );
}

class _DecodedFrameEntry {
  _DecodedFrameEntry({
    required this.pixels,
    required this.width,
    required this.height,
    required this.stride,
    required this.image,
  });

  final Object pixels;
  final int width;
  final int height;
  final int stride;
  final ui.Image image;

  bool matches(ReaderFrame frame) =>
      identical(pixels, frame.pixels) &&
      width == frame.width &&
      height == frame.height &&
      stride == frame.stride;
}

/// Small bounded LRU cache of decoded [ui.Image] frames keyed by pixel buffer
/// identity, avoiding async decode blank-frame flicker when a page frame is
/// remounted or revisited.
class _DecodedFrameCache {
  static const int _maxEntries = 8;
  static final List<_DecodedFrameEntry> _entries = [];

  static ui.Image? takeClone(ReaderFrame frame) {
    if (frame.pixels == null) return null;
    for (var i = _entries.length - 1; i >= 0; i--) {
      final entry = _entries[i];
      if (entry.matches(frame)) {
        _entries.removeAt(i);
        _entries.add(entry);
        return entry.image.clone();
      }
    }
    return null;
  }

  static void put(ReaderFrame frame, ui.Image image) {
    final pixels = frame.pixels;
    if (pixels == null) return;
    for (var i = _entries.length - 1; i >= 0; i--) {
      if (_entries[i].matches(frame)) {
        final existing = _entries.removeAt(i);
        existing.image.dispose();
        break;
      }
    }
    _entries.add(
      _DecodedFrameEntry(
        pixels: pixels,
        width: frame.width,
        height: frame.height,
        stride: frame.stride,
        image: image.clone(),
      ),
    );
    while (_entries.length > _maxEntries) {
      _entries.removeAt(0).image.dispose();
    }
  }
}

class NativeReaderFrame extends StatefulWidget {
  const NativeReaderFrame({super.key, required this.frame});

  final ReaderFrame frame;

  @override
  State<NativeReaderFrame> createState() => _NativeReaderFrameState();
}

class _NativeReaderFrameState extends State<NativeReaderFrame> {
  ui.Image? _image;
  int _revision = 0;
  final List<ui.Image> _staleImages = [];

  @override
  void initState() {
    super.initState();
    _image = _DecodedFrameCache.takeClone(widget.frame);
    if (_image == null) {
      _decode();
    }
  }

  @override
  void didUpdateWidget(covariant NativeReaderFrame oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_shouldDecode(oldWidget.frame, widget.frame)) {
      final cached = _DecodedFrameCache.takeClone(widget.frame);
      if (cached != null) {
        _revision++;
        final previous = _image;
        _image = cached;
        if (previous != null) _scheduleDispose(previous);
      } else {
        _decode();
      }
    }
  }

  bool _shouldDecode(ReaderFrame oldFrame, ReaderFrame newFrame) =>
      !identical(oldFrame.pixels, newFrame.pixels) ||
      oldFrame.width != newFrame.width ||
      oldFrame.height != newFrame.height ||
      oldFrame.stride != newFrame.stride;

  void _decode() {
    final frame = widget.frame;
    final pixels = frame.pixels;
    if (pixels == null || frame.width <= 0 || frame.height <= 0) return;
    final revision = ++_revision;
    ui.decodeImageFromPixels(
      pixels,
      frame.width,
      frame.height,
      ui.PixelFormat.rgba8888,
      (image) {
        _DecodedFrameCache.put(frame, image);
        if (!mounted || revision != _revision) {
          image.dispose();
          return;
        }
        final previous = _image;
        setState(() => _image = image);
        if (previous != null) _scheduleDispose(previous);
      },
      rowBytes: frame.stride,
    );
  }

  /// Defers disposing the replaced image until after the next frame has
  /// painted the new texture, preventing blank-frame flicker on Android/GPU.
  void _scheduleDispose(ui.Image image) {
    _staleImages.add(image);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_staleImages.remove(image)) {
        image.dispose();
      }
    });
  }

  @override
  void dispose() {
    _revision++;
    _image?.dispose();
    _image = null;
    for (final stale in _staleImages) {
      stale.dispose();
    }
    _staleImages.clear();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => RawImage(
    image: _image,
    scale: MediaQuery.devicePixelRatioOf(context),
    fit: BoxFit.scaleDown,
    filterQuality: FilterQuality.low,
  );
}
