import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../state/reader_prefs.dart';

/// Animated page-turn transition for mobile and desktop readers.
///
/// Supports five modes (`curl`, `cover`, `slide`, `fade`, `none`), tracks
/// forward/backward direction via [pageIndex], and automatically degrades to
/// an instant switch when [MediaQuery.disableAnimationsOf] is true.
class PageTurnTransition extends StatefulWidget {
  const PageTurnTransition({
    super.key,
    required this.pageKey,
    required this.pageIndex,
    required this.mode,
    required this.child,
    this.paperColor = const Color(0xFFFAF8F5),
    this.duration = const Duration(milliseconds: 260),
  });

  /// Unique identifier for the current page (e.g. `'<bookHash>:<page>'`).
  /// Updating [child] with the same [pageKey] updates in-place without
  /// re-triggering a page-turn animation.
  final Object pageKey;

  /// Zero-based page index used to determine forward vs. backward direction.
  final int pageIndex;

  /// Selected page-turn animation style.
  final PageTurnAnimation mode;

  /// Current page widget.
  final Widget child;

  /// Paper background color used to tint the curled page back in `curl` mode.
  final Color paperColor;

  /// Duration of the page-turn animation.
  final Duration duration;

  @override
  State<PageTurnTransition> createState() => _PageTurnTransitionState();
}

class _PageTurnTransitionState extends State<PageTurnTransition>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller =
      AnimationController(vsync: this, duration: widget.duration)
        ..addStatusListener((status) {
          if (status == AnimationStatus.completed && mounted) {
            setState(() {
              _outgoingChild = null;
              _outgoingSlotKey = null;
            });
          }
        });

  late Widget _currentChild;
  late Object _currentKey;
  late int _currentIndex;
  GlobalKey _currentSlotKey = GlobalKey();
  Widget? _outgoingChild;
  GlobalKey? _outgoingSlotKey;
  bool _forward = true;

  @override
  void initState() {
    super.initState();
    _currentChild = widget.child;
    _currentKey = widget.pageKey;
    _currentIndex = widget.pageIndex;
  }

  @override
  void didUpdateWidget(covariant PageTurnTransition oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.duration != widget.duration) {
      _controller.duration = widget.duration;
    }

    if (widget.pageKey == _currentKey) {
      _currentChild = widget.child;
      _currentIndex = widget.pageIndex;
      return;
    }

    final disableAnimations =
        widget.mode == PageTurnAnimation.none ||
        MediaQuery.disableAnimationsOf(context);
    if (disableAnimations) {
      _controller.stop();
      _outgoingChild = null;
      _outgoingSlotKey = null;
      _currentChild = widget.child;
      _currentKey = widget.pageKey;
      _currentIndex = widget.pageIndex;
      return;
    }

    _forward = widget.pageIndex >= _currentIndex;
    _outgoingChild = _currentChild;
    _outgoingSlotKey = _currentSlotKey;
    _currentChild = widget.child;
    _currentSlotKey = GlobalKey();
    _currentKey = widget.pageKey;
    _currentIndex = widget.pageIndex;
    _controller.forward(from: 0);
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final current = KeyedSubtree(key: _currentSlotKey, child: _currentChild);
    final outgoing = _outgoingChild;
    if (outgoing == null ||
        widget.mode == PageTurnAnimation.none ||
        !_controller.isAnimating) {
      return current;
    }

    final keyedOutgoing = KeyedSubtree(key: _outgoingSlotKey, child: outgoing);

    return ClipRect(
      child: LayoutBuilder(
        builder: (context, constraints) {
          final width = constraints.maxWidth.isFinite
              ? constraints.maxWidth
              : MediaQuery.sizeOf(context).width;
          return AnimatedBuilder(
            animation: _controller,
            builder: (context, _) {
              final t = Curves.easeOutCubic.transform(_controller.value);
              return switch (widget.mode) {
                PageTurnAnimation.none => current,
                PageTurnAnimation.fade => _buildFade(keyedOutgoing, current, t),
                PageTurnAnimation.slide => _buildSlide(
                  keyedOutgoing,
                  current,
                  width,
                  t,
                ),
                PageTurnAnimation.cover => _buildCover(
                  keyedOutgoing,
                  current,
                  width,
                  t,
                ),
                PageTurnAnimation.curl => _buildCurl(
                  keyedOutgoing,
                  current,
                  width,
                  t,
                ),
              };
            },
          );
        },
      ),
    );
  }

  Widget _buildFade(Widget outgoing, Widget current, double t) => Stack(
    fit: StackFit.expand,
    children: [
      IgnorePointer(
        child: Opacity(opacity: (1 - t).clamp(0.0, 1.0), child: outgoing),
      ),
      Opacity(opacity: t.clamp(0.0, 1.0), child: current),
    ],
  );

  Widget _buildSlide(Widget outgoing, Widget current, double width, double t) {
    final direction = _forward ? 1.0 : -1.0;
    return Stack(
      fit: StackFit.expand,
      children: [
        IgnorePointer(
          child: Transform.translate(
            offset: Offset(-direction * width * t, 0),
            child: outgoing,
          ),
        ),
        Transform.translate(
          offset: Offset(direction * width * (1 - t), 0),
          child: current,
        ),
      ],
    );
  }

  Widget _buildCover(Widget outgoing, Widget current, double width, double t) {
    if (_forward) {
      final offsetX = -width * t;
      return Stack(
        fit: StackFit.expand,
        children: [
          current,
          IgnorePointer(
            child: Transform.translate(
              offset: Offset(offsetX, 0),
              child: outgoing,
            ),
          ),
          IgnorePointer(
            child: CustomPaint(
              painter: _CoverEdgeShadowPainter(
                edgeX: width + offsetX,
                intensity: (1 - t).clamp(0.0, 1.0),
              ),
            ),
          ),
        ],
      );
    }

    final offsetX = -width * (1 - t);
    return Stack(
      fit: StackFit.expand,
      children: [
        IgnorePointer(child: outgoing),
        Transform.translate(offset: Offset(offsetX, 0), child: current),
        IgnorePointer(
          child: CustomPaint(
            painter: _CoverEdgeShadowPainter(
              edgeX: width + offsetX,
              intensity: t.clamp(0.0, 1.0),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildCurl(Widget outgoing, Widget current, double width, double t) {
    final foldFraction = _forward ? (1 - t) : t;
    final bottomChild = _forward ? current : outgoing;
    final topChild = _forward ? outgoing : current;

    return Stack(
      fit: StackFit.expand,
      children: [
        if (_forward) bottomChild else IgnorePointer(child: bottomChild),
        ClipRect(
          clipper: _HorizontalSliceClipper(fraction: foldFraction),
          child: _forward ? IgnorePointer(child: topChild) : topChild,
        ),
        IgnorePointer(
          child: CustomPaint(
            painter: _PageCurlPainter(
              foldFraction: foldFraction,
              paperColor: widget.paperColor,
            ),
          ),
        ),
      ],
    );
  }
}

class _HorizontalSliceClipper extends CustomClipper<Rect> {
  const _HorizontalSliceClipper({required this.fraction});

  final double fraction;

  @override
  Rect getClip(Size size) =>
      Rect.fromLTWH(0, 0, size.width * fraction.clamp(0.0, 1.0), size.height);

  @override
  bool shouldReclip(covariant _HorizontalSliceClipper oldClipper) =>
      oldClipper.fraction != fraction;
}

class _CoverEdgeShadowPainter extends CustomPainter {
  const _CoverEdgeShadowPainter({
    required this.edgeX,
    required this.intensity,
  });

  final double edgeX;
  final double intensity;

  @override
  void paint(Canvas canvas, Size size) {
    if (intensity <= 0.001 || edgeX <= 0 || edgeX >= size.width) return;
    final shadowWidth = math.min(28.0, size.width - edgeX);
    if (shadowWidth <= 0) return;
    final rect = Rect.fromLTWH(edgeX, 0, shadowWidth, size.height);
    final paint = Paint()
      ..shader = LinearGradient(
        colors: [
          Colors.black.withValues(alpha: 0.22 * intensity),
          Colors.black.withValues(alpha: 0.06 * intensity),
          Colors.transparent,
        ],
        stops: const [0.0, 0.35, 1.0],
      ).createShader(rect);
    canvas.drawRect(rect, paint);
  }

  @override
  bool shouldRepaint(covariant _CoverEdgeShadowPainter oldDelegate) =>
      oldDelegate.edgeX != edgeX || oldDelegate.intensity != intensity;
}

class _PageCurlPainter extends CustomPainter {
  const _PageCurlPainter({
    required this.foldFraction,
    required this.paperColor,
  });

  final double foldFraction;
  final Color paperColor;

  @override
  void paint(Canvas canvas, Size size) {
    final f = foldFraction.clamp(0.0, 1.0);
    if (f <= 0.001 || f >= 0.999) return;

    final foldX = size.width * f;
    final arch = math.sin(f * math.pi);

    // 1. Cast shadow onto the revealed page to the right of the fold crease.
    final castWidth = math.min(size.width - foldX, 34.0 * arch + 8.0);
    if (castWidth > 0) {
      final castRect = Rect.fromLTWH(foldX, 0, castWidth, size.height);
      final castPaint = Paint()
        ..shader = LinearGradient(
          colors: [
            Colors.black.withValues(alpha: 0.24 * arch),
            Colors.black.withValues(alpha: 0.07 * arch),
            Colors.transparent,
          ],
          stops: const [0.0, 0.38, 1.0],
        ).createShader(castRect);
      canvas.drawRect(castRect, castPaint);
    }

    // 2. Curled back-of-page strip to the left of the fold crease.
    final curlWidth = math.min(foldX, size.width * 0.22 * arch + 6.0);
    if (curlWidth > 0) {
      final curlLeft = foldX - curlWidth;
      final curlRect = Rect.fromLTWH(curlLeft, 0, curlWidth, size.height);

      final backHighlight = Color.lerp(paperColor, Colors.white, 0.28)!;
      final backMid = Color.lerp(paperColor, Colors.black, 0.05)!;
      final backCrease = Color.lerp(paperColor, Colors.black, 0.18)!;

      final curlPaint = Paint()
        ..shader = LinearGradient(
          colors: [
            backCrease.withValues(alpha: 0.88),
            backHighlight.withValues(alpha: 0.96),
            backMid.withValues(alpha: 0.92),
            backCrease.withValues(alpha: 0.82),
          ],
          stops: const [0.0, 0.32, 0.72, 1.0],
        ).createShader(curlRect);
      canvas.drawRect(curlRect, curlPaint);

      // Subtle shadow behind the curled edge.
      final rimWidth = math.min(curlLeft, 12.0 * arch);
      if (rimWidth > 0) {
        final rimRect = Rect.fromLTWH(
          curlLeft - rimWidth,
          0,
          rimWidth,
          size.height,
        );
        final rimPaint = Paint()
          ..shader = LinearGradient(
            colors: [
              Colors.transparent,
              Colors.black.withValues(alpha: 0.14 * arch),
            ],
          ).createShader(rimRect);
        canvas.drawRect(rimRect, rimPaint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant _PageCurlPainter oldDelegate) =>
      oldDelegate.foldFraction != foldFraction ||
      oldDelegate.paperColor != paperColor;
}
