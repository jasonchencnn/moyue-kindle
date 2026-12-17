import 'package:material_ui/material_ui.dart';

/// Selects the app chrome independently of reading layout and paper.
enum MoyueThemeStyle { avantGarde, editorial }

/// Arrangement of books on the desktop shelf.
enum ShelfViewMode { spineRack, staggeredGallery }

/// Arrangement of reading pages on a desktop.
enum DesktopReaderMode { asymmetricMarginalia, dualPageSpread }

/// Appearance of the reader's progress control.
enum ProgressBarStyle { vernierCaliper, minimalPill }

/// Independent paper samples used by all reader layouts.
enum ReaderPaper {
  plaster('石膏白', Color(0xfff5f4f0), Color(0xff111113)),
  beige('护眼米', Color(0xfff7f3e9), Color(0xff2a251d)),
  bamboo('淡竹绿', Color(0xffedf2e7), Color(0xff202b23)),
  obsidian('曜石夜', Color(0xff09090b), Color(0xffe0ddd5)),
  oled('OLED 纯黑', Colors.black, Color(0xffe0ddd5));

  const ReaderPaper(this.label, this.surface, this.ink);

  final String label;
  final Color surface;
  final Color ink;

  /// Remaps the SDK's fixed Xuan base colors to this paper and ink.
  ColorFilter get nativeColorFilter {
    const nativeInkRed = 26;
    const nativePaperRed = 250;
    List<double> channel(double paper, double ink) {
      final slope = (paper - ink) * 255 / (nativePaperRed - nativeInkRed);
      return [slope, 0, 0, 0, ink * 255 - slope * nativeInkRed];
    }

    return ColorFilter.matrix([
      ...channel(surface.r, ink.r),
      ...channel(surface.g, ink.g),
      ...channel(surface.b, ink.b),
      0,
      0,
      0,
      1,
      0,
    ]);
  }
}

/// Text colors for the transparent reading surface.
enum StealthInk {
  automatic('随纸张'),
  deep('深墨黑', Color(0xff111113)),
  warm('暖护眼', Color(0xffffefda)),
  pale('浅灰白', Color(0xfff0f1f3));

  const StealthInk(this.label, [this.color]);

  final String label;
  final Color? color;

  /// Picks a light tone for eye-comfort and dark paper modes.
  Color resolve(ReaderPaper paper) =>
      color ??
      switch (paper) {
        ReaderPaper.beige || ReaderPaper.bamboo => warm.color!,
        ReaderPaper.obsidian || ReaderPaper.oled => pale.color!,
        ReaderPaper.plaster => deep.color!,
      };
}

/// 8px-base spacing tokens shared across desktop and mobile surfaces.
abstract final class MoyueSpace {
  static const double xs = 4;
  static const double sm = 8;
  static const double md = 16;
  static const double lg = 24;
  static const double xl = 32;
  static const double xxl = 48;
}

/// Design tokens installed into Material's live theme.
@immutable
class MoyueThemeTokens extends ThemeExtension<MoyueThemeTokens> {
  const MoyueThemeTokens({
    required this.paper,
    required this.panel,
    this.elevated = const Color(0xfffaf9f5),
    required this.ink,
    required this.muted,
    required this.rule,
    this.hairline = const Color(0xffe6e3dc),
    required this.accent,
    this.accentSoft = const Color(0x1aff4d00),
    this.success = const Color(0xff247a4d),
    this.danger = const Color(0xffb42318),
    required this.console,
    required this.onConsole,
    required this.radius,
    required this.editorial,
  });

  static const avantGarde = MoyueThemeTokens(
    paper: Color(0xfff5f4f0),
    panel: Color(0xffefede7),
    elevated: Color(0xfffaf9f5),
    ink: Color(0xff111113),
    muted: Color(0xff63636b),
    rule: Color(0xffd9d6ce),
    hairline: Color(0xffe6e3dc),
    accent: Color(0xffff4d00),
    accentSoft: Color(0x1aff4d00),
    success: Color(0xff247a4d),
    danger: Color(0xffb42318),
    console: Color(0xff09090b),
    onConsole: Color(0xfff5f4f0),
    radius: 0,
    editorial: false,
  );

  static const editorialStyle = MoyueThemeTokens(
    paper: Color(0xfffafaf9),
    panel: Color(0xfff0f2f9),
    elevated: Color(0xffffffff),
    ink: Color(0xff111827),
    muted: Color(0xff525767),
    rule: Color(0xffdce1ec),
    hairline: Color(0xffe8ecf4),
    accent: Color(0xff2563eb),
    accentSoft: Color(0x142563eb),
    success: Color(0xff1e7b4c),
    danger: Color(0xffb42318),
    console: Color(0xffe7ecfc),
    onConsole: Color(0xff162540),
    radius: 16,
    editorial: true,
  );

  final Color paper;
  final Color panel;
  final Color elevated;
  final Color ink;
  final Color muted;
  final Color rule;
  final Color hairline;
  final Color accent;
  final Color accentSoft;
  final Color success;
  final Color danger;
  final Color console;
  final Color onConsole;
  final double radius;
  final bool editorial;

  double get cardRadius => editorial ? 16 : 0;
  double get controlRadius => editorial ? 12 : 0;
  double get pillRadius => editorial ? 999 : 0;

  TextStyle get mono => const TextStyle(
    fontFamily: 'IBM Plex Mono',
    fontFamilyFallback: ['Menlo', 'Consolas', 'monospace'],
    fontFeatures: [FontFeature.tabularFigures()],
    fontSize: 11,
    letterSpacing: 0.6,
  );

  TextStyle get display => TextStyle(
    color: ink,
    fontSize: 56,
    fontWeight: FontWeight.w800,
    letterSpacing: editorial ? -1.0 : -1.2,
    height: 1.08,
  );

  TextStyle get pageTitle => TextStyle(
    color: ink,
    fontSize: 28,
    fontWeight: FontWeight.w800,
    letterSpacing: -0.5,
    height: 1.2,
  );

  TextStyle get sectionTitle => TextStyle(
    color: ink,
    fontSize: 18,
    fontWeight: FontWeight.w700,
    letterSpacing: -0.2,
    height: 1.3,
  );

  TextStyle get cardTitle => TextStyle(
    color: ink,
    fontSize: 15,
    fontWeight: FontWeight.w700,
    height: 1.35,
  );

  TextStyle get body => TextStyle(color: ink, fontSize: 14, height: 1.5);

  TextStyle get caption => TextStyle(color: muted, fontSize: 12, height: 1.45);

  TextStyle get overline => mono.copyWith(
    color: muted,
    fontSize: 11,
    letterSpacing: 0.6,
    fontWeight: FontWeight.w600,
  );

  @override
  MoyueThemeTokens copyWith({
    Color? paper,
    Color? panel,
    Color? elevated,
    Color? ink,
    Color? muted,
    Color? rule,
    Color? hairline,
    Color? accent,
    Color? accentSoft,
    Color? success,
    Color? danger,
    Color? console,
    Color? onConsole,
    double? radius,
    bool? editorial,
  }) => MoyueThemeTokens(
    paper: paper ?? this.paper,
    panel: panel ?? this.panel,
    elevated: elevated ?? this.elevated,
    ink: ink ?? this.ink,
    muted: muted ?? this.muted,
    rule: rule ?? this.rule,
    hairline: hairline ?? this.hairline,
    accent: accent ?? this.accent,
    accentSoft: accentSoft ?? this.accentSoft,
    success: success ?? this.success,
    danger: danger ?? this.danger,
    console: console ?? this.console,
    onConsole: onConsole ?? this.onConsole,
    radius: radius ?? this.radius,
    editorial: editorial ?? this.editorial,
  );

  @override
  MoyueThemeTokens lerp(MoyueThemeTokens? other, double t) {
    if (other == null) return this;
    return MoyueThemeTokens(
      paper: Color.lerp(paper, other.paper, t)!,
      panel: Color.lerp(panel, other.panel, t)!,
      elevated: Color.lerp(elevated, other.elevated, t)!,
      ink: Color.lerp(ink, other.ink, t)!,
      muted: Color.lerp(muted, other.muted, t)!,
      rule: Color.lerp(rule, other.rule, t)!,
      hairline: Color.lerp(hairline, other.hairline, t)!,
      accent: Color.lerp(accent, other.accent, t)!,
      accentSoft: Color.lerp(accentSoft, other.accentSoft, t)!,
      success: Color.lerp(success, other.success, t)!,
      danger: Color.lerp(danger, other.danger, t)!,
      console: Color.lerp(console, other.console, t)!,
      onConsole: Color.lerp(onConsole, other.onConsole, t)!,
      radius: radius + (other.radius - radius) * t,
      editorial: t < .5 ? editorial : other.editorial,
    );
  }
}

/// Convenience access to the active theme extension.
extension MoyueThemeContext on BuildContext {
  MoyueThemeTokens get moyue => Theme.of(this).extension<MoyueThemeTokens>()!;
}

/// The body font stack allows platform CJK serif fallbacks.
const readingTypeface = TextStyle(
  fontFamily: 'Noto Serif SC',
  fontFamilyFallback: ['Songti SC', 'SimSun', 'serif'],
);

/// Creates the Material theme and installs the app's visual tokens.
ThemeData moyueTheme(MoyueThemeStyle style) {
  final tokens = switch (style) {
    MoyueThemeStyle.avantGarde => MoyueThemeTokens.avantGarde,
    MoyueThemeStyle.editorial => MoyueThemeTokens.editorialStyle,
  };
  final shape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.editorial ? 12 : 0),
  );
  final scheme = ColorScheme.fromSeed(seedColor: tokens.accent).copyWith(
    primary: tokens.accent,
    onPrimary: tokens.editorial ? Colors.white : tokens.ink,
    surface: tokens.paper,
    onSurface: tokens.ink,
    onSurfaceVariant: tokens.muted,
    outline: tokens.rule,
    secondaryContainer: tokens.panel,
    onSecondaryContainer: tokens.ink,
  );
  final base = ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    scaffoldBackgroundColor: tokens.paper,
    dividerColor: tokens.rule,
    fontFamily: 'Inter',
    fontFamilyFallback: ['PingFang SC', 'Microsoft YaHei', 'Noto Sans SC'],
    extensions: [tokens],
  );
  return base.copyWith(
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(shape: shape),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        foregroundColor: tokens.ink,
        shape: shape,
      ),
    ),
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: SegmentedButton.styleFrom(shape: shape),
    ),
    inputDecorationTheme: InputDecorationThemeData(
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(tokens.editorial ? 12 : 0),
      ),
    ),
  );
}
