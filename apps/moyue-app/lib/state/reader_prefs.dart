import 'dart:convert';
import 'dart:io';

import '../theme/moyue_theme.dart';

/// Page turn animation mode for mobile and desktop readers.
enum PageTurnAnimation {
  curl('仿真翻页'),
  cover('覆盖翻页'),
  slide('左右平移'),
  fade('柔和淡入'),
  none('无动画');

  const PageTurnAnimation(this.label);

  final String label;
}

/// CJK script conversion mode matching the Kindle / native engine contract.
enum ReaderScriptConversion {
  original('原样'),
  simplified('简体'),
  traditional('繁体');

  const ReaderScriptConversion(this.label);

  final String label;
}

/// Body text underline guide style matching the Kindle / native engine contract.
enum ReaderUnderlineStyle {
  off('无'),
  solid('实线'),
  dotted('虚线');

  const ReaderUnderlineStyle(this.label);

  final String label;
}

/// Body text underline span matching the Kindle / native engine contract.
enum ReaderUnderlineScope {
  textOnly('文字划线', 'text_only'),
  fullLine('整行划线', 'full_line');

  const ReaderUnderlineScope(this.label, this.apiName);

  final String label;
  final String apiName;
}

/// Immutable snapshot of the reader appearance settings.
///
/// The settings are stored twice: once as the global default used for a book
/// that has never been opened, and once per book so reopening a book restores
/// exactly what the reader had chosen for it.
class ReaderPrefs {
  const ReaderPrefs({
    this.fontSize = defaultFontSize,
    this.lineHeight = defaultLineHeight,
    this.margin = defaultMargin,
    this.marginVertical = defaultMarginVertical,
    this.fontFace,
    this.fontWeight = defaultFontWeight,
    this.embeddedFonts = true,
    this.embeddedStyles = true,
    this.firstLineIndentEm = defaultFirstLineIndentEm,
    this.paragraphSpacingEm = defaultParagraphSpacingEm,
    this.letterSpacingEm = defaultLetterSpacingEm,
    this.punctuationTrim = true,
    this.scriptConversion = ReaderScriptConversion.original,
    this.underlineStyle = ReaderUnderlineStyle.off,
    this.underlineScope = ReaderUnderlineScope.textOnly,
    this.paper = ReaderPaper.plaster,
    this.themeStyle = MoyueThemeStyle.avantGarde,
    this.desktopReaderMode = DesktopReaderMode.asymmetricMarginalia,
    this.vertical = false,
    this.fineTypesetting = true,
    this.forceBwText = false,
    this.pageTurnAnimation = PageTurnAnimation.curl,
  });

  /// Factory defaults and bounds, matching the Kindle / crengine contract.
  static const double minFontSize = 12;
  static const double maxFontSize = 48;
  static const double defaultFontSize = 22;

  static const double minLineHeight = 1.0;
  static const double maxLineHeight = 2.6;
  static const double defaultLineHeight = 1.7;

  static const double minMargin = 8;
  static const double maxMargin = 96;
  static const double defaultMargin = 40;

  static const double minMarginVertical = 8;
  static const double maxMarginVertical = 96;
  static const double defaultMarginVertical = 36;

  static const int minFontWeight = 100;
  static const int maxFontWeight = 900;
  static const int defaultFontWeight = 400;

  static const double minFirstLineIndentEm = 0.0;
  static const double maxFirstLineIndentEm = 4.0;
  static const double defaultFirstLineIndentEm = 2.0;

  static const double minParagraphSpacingEm = 0.0;
  static const double maxParagraphSpacingEm = 2.0;
  static const double defaultParagraphSpacingEm = 0.3;

  static const double minLetterSpacingEm = -0.1;
  static const double maxLetterSpacingEm = 0.5;
  static const double defaultLetterSpacingEm = 0.0;

  final double fontSize;
  final double lineHeight;
  final double margin;
  final double marginVertical;
  final String? fontFace;
  final int fontWeight;
  final bool embeddedFonts;
  final bool embeddedStyles;
  final double firstLineIndentEm;
  final double paragraphSpacingEm;
  final double letterSpacingEm;
  final bool punctuationTrim;
  final ReaderScriptConversion scriptConversion;
  final ReaderUnderlineStyle underlineStyle;
  final ReaderUnderlineScope underlineScope;
  final ReaderPaper paper;
  final MoyueThemeStyle themeStyle;
  final DesktopReaderMode desktopReaderMode;

  /// Vertical writing mode (竖排).
  final bool vertical;

  /// Multi-format fine typesetting (多看精排).
  final bool fineTypesetting;

  /// Force pure black text for e-ink (黑白强化).
  final bool forceBwText;

  /// Page turn animation for mobile and desktop readers (翻页动画).
  final PageTurnAnimation pageTurnAnimation;

  /// Two-page spread, derived from [desktopReaderMode] so the two names can
  /// never disagree.
  bool get twoPage => desktopReaderMode == DesktopReaderMode.dualPageSpread;

  factory ReaderPrefs.fromJson(Map<String, dynamic> json) {
    final savedMode = _enumByName(
      DesktopReaderMode.values,
      json['desktop_reader_mode'],
      DesktopReaderMode.asymmetricMarginalia,
    );
    final twoPage = json['two_page'];
    final mode = twoPage is bool
        ? (twoPage
              ? DesktopReaderMode.dualPageSpread
              : DesktopReaderMode.asymmetricMarginalia)
        : savedMode;
    final face = json['font_face'];
    return ReaderPrefs(
      fontSize: _readDouble(
        json['font_size'],
        defaultFontSize,
      ).clamp(minFontSize, maxFontSize).toDouble(),
      lineHeight: _readDouble(
        json['line_height'],
        defaultLineHeight,
      ).clamp(minLineHeight, maxLineHeight).toDouble(),
      margin: _readDouble(
        json['margin'],
        defaultMargin,
      ).clamp(minMargin, maxMargin).toDouble(),
      marginVertical: _readDouble(
        json['margin_vertical'],
        defaultMarginVertical,
      ).clamp(minMarginVertical, maxMarginVertical).toDouble(),
      fontFace: face is String && face.trim().isNotEmpty ? face : null,
      fontWeight: _readInt(
        json['font_weight'],
        defaultFontWeight,
      ).clamp(minFontWeight, maxFontWeight),
      embeddedFonts: _readBool(json['embedded_fonts'], true),
      embeddedStyles: _readBool(json['embedded_styles'], true),
      firstLineIndentEm: _readDouble(
        json['first_line_indent_em'],
        defaultFirstLineIndentEm,
      ).clamp(minFirstLineIndentEm, maxFirstLineIndentEm).toDouble(),
      paragraphSpacingEm: _readDouble(
        json['paragraph_spacing_em'],
        defaultParagraphSpacingEm,
      ).clamp(minParagraphSpacingEm, maxParagraphSpacingEm).toDouble(),
      letterSpacingEm: _readDouble(
        json['letter_spacing_em'],
        defaultLetterSpacingEm,
      ).clamp(minLetterSpacingEm, maxLetterSpacingEm).toDouble(),
      punctuationTrim: _readBool(json['punctuation_trim'], true),
      scriptConversion: _enumByName(
        ReaderScriptConversion.values,
        json['script_conversion'],
        ReaderScriptConversion.original,
      ),
      underlineStyle: _enumByName(
        ReaderUnderlineStyle.values,
        json['underline_style'] ?? json['underline'],
        ReaderUnderlineStyle.off,
      ),
      underlineScope: _parseUnderlineScope(json['underline_scope']),
      paper: _enumByName(
        ReaderPaper.values,
        json['paper'],
        ReaderPaper.plaster,
      ),
      themeStyle: _enumByName(
        MoyueThemeStyle.values,
        json['theme_style'],
        MoyueThemeStyle.avantGarde,
      ),
      desktopReaderMode: mode,
      vertical: _readBool(json['vertical'], false),
      fineTypesetting: _readBool(json['fine_typesetting'], true),
      forceBwText: _readBool(json['force_bw_text'], false),
      pageTurnAnimation: _enumByName(
        PageTurnAnimation.values,
        json['page_turn_animation'],
        PageTurnAnimation.curl,
      ),
    );
  }

  Map<String, dynamic> toJson() => {
    'font_size': fontSize,
    'line_height': lineHeight,
    'margin': margin,
    'margin_vertical': marginVertical,
    'font_face': fontFace,
    'font_weight': fontWeight,
    'embedded_fonts': embeddedFonts,
    'embedded_styles': embeddedStyles,
    'first_line_indent_em': firstLineIndentEm,
    'paragraph_spacing_em': paragraphSpacingEm,
    'letter_spacing_em': letterSpacingEm,
    'punctuation_trim': punctuationTrim,
    'script_conversion': scriptConversion.name,
    'underline_style': underlineStyle.name,
    'underline_scope': underlineScope.name,
    'paper': paper.name,
    'theme_style': themeStyle.name,
    'desktop_reader_mode': desktopReaderMode.name,
    'vertical': vertical,
    'fine_typesetting': fineTypesetting,
    'force_bw_text': forceBwText,
    'page_turn_animation': pageTurnAnimation.name,
    // Stored explicitly as well so older or external readers can read the
    // two-page flag without knowing the desktop mode enum.
    'two_page': twoPage,
  };

  ReaderPrefs copyWith({
    double? fontSize,
    double? lineHeight,
    double? margin,
    double? marginVertical,
    String? fontFace,
    int? fontWeight,
    bool? embeddedFonts,
    bool? embeddedStyles,
    double? firstLineIndentEm,
    double? paragraphSpacingEm,
    double? letterSpacingEm,
    bool? punctuationTrim,
    ReaderScriptConversion? scriptConversion,
    ReaderUnderlineStyle? underlineStyle,
    ReaderUnderlineScope? underlineScope,
    ReaderPaper? paper,
    MoyueThemeStyle? themeStyle,
    DesktopReaderMode? desktopReaderMode,
    bool? vertical,
    bool? fineTypesetting,
    bool? forceBwText,
    PageTurnAnimation? pageTurnAnimation,
  }) => ReaderPrefs(
    fontSize: fontSize ?? this.fontSize,
    lineHeight: lineHeight ?? this.lineHeight,
    margin: margin ?? this.margin,
    marginVertical: marginVertical ?? this.marginVertical,
    fontFace: fontFace ?? this.fontFace,
    fontWeight: fontWeight ?? this.fontWeight,
    embeddedFonts: embeddedFonts ?? this.embeddedFonts,
    embeddedStyles: embeddedStyles ?? this.embeddedStyles,
    firstLineIndentEm: firstLineIndentEm ?? this.firstLineIndentEm,
    paragraphSpacingEm: paragraphSpacingEm ?? this.paragraphSpacingEm,
    letterSpacingEm: letterSpacingEm ?? this.letterSpacingEm,
    punctuationTrim: punctuationTrim ?? this.punctuationTrim,
    scriptConversion: scriptConversion ?? this.scriptConversion,
    underlineStyle: underlineStyle ?? this.underlineStyle,
    underlineScope: underlineScope ?? this.underlineScope,
    paper: paper ?? this.paper,
    themeStyle: themeStyle ?? this.themeStyle,
    desktopReaderMode: desktopReaderMode ?? this.desktopReaderMode,
    vertical: vertical ?? this.vertical,
    fineTypesetting: fineTypesetting ?? this.fineTypesetting,
    forceBwText: forceBwText ?? this.forceBwText,
    pageTurnAnimation: pageTurnAnimation ?? this.pageTurnAnimation,
  );

  @override
  bool operator ==(Object other) =>
      other is ReaderPrefs &&
      other.fontSize == fontSize &&
      other.lineHeight == lineHeight &&
      other.margin == margin &&
      other.marginVertical == marginVertical &&
      other.fontFace == fontFace &&
      other.fontWeight == fontWeight &&
      other.embeddedFonts == embeddedFonts &&
      other.embeddedStyles == embeddedStyles &&
      other.firstLineIndentEm == firstLineIndentEm &&
      other.paragraphSpacingEm == paragraphSpacingEm &&
      other.letterSpacingEm == letterSpacingEm &&
      other.punctuationTrim == punctuationTrim &&
      other.scriptConversion == scriptConversion &&
      other.underlineStyle == underlineStyle &&
      other.underlineScope == underlineScope &&
      other.paper == paper &&
      other.themeStyle == themeStyle &&
      other.desktopReaderMode == desktopReaderMode &&
      other.vertical == vertical &&
      other.fineTypesetting == fineTypesetting &&
      other.forceBwText == forceBwText &&
      other.pageTurnAnimation == pageTurnAnimation;

  @override
  int get hashCode => Object.hashAll([
    fontSize,
    lineHeight,
    margin,
    marginVertical,
    fontFace,
    fontWeight,
    embeddedFonts,
    embeddedStyles,
    firstLineIndentEm,
    paragraphSpacingEm,
    letterSpacingEm,
    punctuationTrim,
    scriptConversion,
    underlineStyle,
    underlineScope,
    paper,
    themeStyle,
    desktopReaderMode,
    vertical,
    fineTypesetting,
    forceBwText,
    pageTurnAnimation,
  ]);
}

/// The on-disk preference document: one global default plus a snapshot for
/// every book that has ever been customized.
class ReaderPrefsData {
  ReaderPrefsData({
    this.global = const ReaderPrefs(),
    Map<String, ReaderPrefs>? books,
  }) : books = books ?? <String, ReaderPrefs>{};

  ReaderPrefs global;
  final Map<String, ReaderPrefs> books;

  factory ReaderPrefsData.fromJson(Map<String, dynamic> json) {
    final books = <String, ReaderPrefs>{};
    final savedBooks = json['books'];
    if (savedBooks is Map) {
      for (final entry in savedBooks.entries) {
        final key = entry.key;
        final value = entry.value;
        if (key is String && key.isNotEmpty && value is Map) {
          books[key] = ReaderPrefs.fromJson(Map<String, dynamic>.from(value));
        }
      }
    }
    final global = json['global'];
    return ReaderPrefsData(
      global: global is Map
          ? ReaderPrefs.fromJson(Map<String, dynamic>.from(global))
          : const ReaderPrefs(),
      books: books,
    );
  }

  Map<String, dynamic> toJson() => {
    'global': global.toJson(),
    'books': {
      for (final entry in books.entries) entry.key: entry.value.toJson(),
    },
  };
}

/// Reads and writes `<dataDirectory>/reader_prefs.json`.
///
/// Writes are synchronous and atomic (temporary file + rename) so a setting
/// can never be lost because the process was killed right after it changed.
class ReaderPrefsStore {
  ReaderPrefsStore(Directory directory)
    : file = File(
        '${directory.path}${Platform.pathSeparator}reader_prefs.json',
      ),
      legacyFontFile = File(
        '${directory.path}${Platform.pathSeparator}typography.json',
      );

  static const int schemaVersion = 1;

  final File file;

  /// Previous versions stored only the typeface here; it is read once as a
  /// migration source and never written again.
  final File legacyFontFile;

  /// Returns null when no preference has been saved yet or the file is damaged.
  ReaderPrefsData? load() {
    try {
      if (!file.existsSync()) return null;
      final decoded = jsonDecode(file.readAsStringSync());
      if (decoded is! Map) return null;
      return ReaderPrefsData.fromJson(Map<String, dynamic>.from(decoded));
    } on FormatException {
      return null;
    } on FileSystemException {
      return null;
    } on TypeError {
      return null;
    }
  }

  String? readLegacyFontFace() {
    try {
      if (!legacyFontFile.existsSync()) return null;
      final decoded = jsonDecode(legacyFontFile.readAsStringSync());
      if (decoded is! Map) return null;
      final face = decoded['font_face'];
      return face is String && face.trim().isNotEmpty ? face : null;
    } on FormatException {
      return null;
    } on FileSystemException {
      return null;
    }
  }

  void save(ReaderPrefsData data) {
    try {
      final parent = file.parent;
      if (!parent.existsSync()) parent.createSync(recursive: true);
      final payload = jsonEncode({
        'version': schemaVersion,
        'global': data.global.toJson(),
        'books': {
          for (final entry in data.books.entries)
            entry.key: entry.value.toJson(),
        },
      });
      final staging = File('${file.path}.tmp');
      staging.writeAsStringSync(payload, flush: true);
      try {
        staging.renameSync(file.path);
      } on FileSystemException {
        // Windows cannot always replace an existing file with rename.
        if (file.existsSync()) file.deleteSync();
        staging.renameSync(file.path);
      }
    } on FileSystemException {
      // Persistence is best effort; the in-memory values stay usable.
    }
  }
}

double _readDouble(Object? value, double fallback) =>
    value is num && value.isFinite ? value.toDouble() : fallback;

int _readInt(Object? value, int fallback) =>
    value is num && value.isFinite ? value.round() : fallback;

bool _readBool(Object? value, bool fallback) =>
    value is bool ? value : fallback;

ReaderUnderlineScope _parseUnderlineScope(Object? value) {
  if (value == 'text_only') return ReaderUnderlineScope.textOnly;
  if (value == 'full_line') return ReaderUnderlineScope.fullLine;
  return _enumByName(
    ReaderUnderlineScope.values,
    value,
    ReaderUnderlineScope.textOnly,
  );
}

T _enumByName<T extends Enum>(List<T> values, Object? name, T fallback) {
  if (name is String) {
    for (final value in values) {
      if (value.name == name) return value;
    }
  }
  return fallback;
}
