import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/state/reader_prefs.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

class _RecordingStyleSdk extends MemorySdk {
  static final _books = <Json>[
    {
      'book_hash': 'parity-book',
      'title': '排版对齐测试',
      'author': '墨阅',
      'format': 'TXT',
      'local_path': '/books/parity.txt',
      'current_page': 1,
      'total_pages': 18,
    },
  ];

  final openedStyles = <Json>[];

  @override
  bool get isDemo => false;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'library_list':
        return [for (final book in _books) Map<String, dynamic>.from(book)];
      case 'library_info':
        return {'managed_books_dir': '/books'};
      case 'reader_open':
        openedStyles.add(Map<String, dynamic>.from(request['style'] as Json));
        // Keep the in-memory reader behind the non-demo screen metrics so the
        // test observes the real reader_open/reader_restyle payloads.
        return super.call(method, {
          'book_hash': 'demo-0',
          'style': request['style'],
        });
      case 'reader_restyle':
        return super.call(method, {
          'handle': request['handle'],
          'style': request['style'],
        });
    }
    return super.call(method, request);
  }
}

Finder _key(String value) => find.byKey(ValueKey(value));

Future<void> _tapKey(WidgetTester tester, String key) async {
  final target = _key(key).first;
  await tester.ensureVisible(target);
  await tester.pumpAndSettle();
  await tester.tap(target);
  await tester.pumpAndSettle();
}

Future<void> _tapSlider(
  WidgetTester tester,
  String key,
  double fraction,
) async {
  final target = _key(key).first;
  await tester.ensureVisible(target);
  await tester.pumpAndSettle();
  final rect = tester.getRect(target);
  await tester.tapAt(Offset(rect.left + rect.width * fraction, rect.center.dy));
  await tester.pumpAndSettle();
}

Future<AppState> _startMobile(WidgetTester tester, {double width = 390}) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = Size(width, 852);
  final state = AppState(MemorySdk());
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    state.dispose();
    debugDefaultTargetPlatformOverride = null;
    tester.view
      ..resetPhysicalSize()
      ..resetDevicePixelRatio();
  });
  await tester.pumpWidget(MoyueApp(state: state));
  await tester.pumpAndSettle();
  await state.openBook(state.books.first);
  await tester.pumpAndSettle();
  return state;
}

Future<AppState> _startDesktop(WidgetTester tester) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.macOS;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = const Size(1440, 900);
  final state = AppState(MemorySdk());
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    state.dispose();
    debugDefaultTargetPlatformOverride = null;
    tester.view
      ..resetPhysicalSize()
      ..resetDevicePixelRatio();
  });
  await tester.pumpWidget(MoyueApp(state: state));
  await tester.pumpAndSettle();
  await state.openBook(state.books.first);
  await tester.pumpAndSettle();
  return state;
}

void main() {
  test('ReaderPrefs JSON roundtrip preserves every Kindle parity field', () {
    const prefs = ReaderPrefs(
      fontSize: 48,
      lineHeight: 2.6,
      margin: 96,
      marginVertical: 88,
      fontFace: 'Noto Serif SC',
      fontWeight: 700,
      embeddedFonts: false,
      embeddedStyles: false,
      firstLineIndentEm: 3.5,
      paragraphSpacingEm: 1.5,
      letterSpacingEm: 0.25,
      punctuationTrim: false,
      scriptConversion: ReaderScriptConversion.traditional,
      underlineStyle: ReaderUnderlineStyle.dotted,
      underlineScope: ReaderUnderlineScope.fullLine,
      paper: ReaderPaper.bamboo,
      themeStyle: MoyueThemeStyle.editorial,
      desktopReaderMode: DesktopReaderMode.dualPageSpread,
      vertical: true,
      fineTypesetting: false,
      forceBwText: true,
      pageTurnAnimation: PageTurnAnimation.fade,
    );

    final encoded = jsonEncode(prefs.toJson());
    final json = jsonDecode(encoded) as Map<String, dynamic>;
    expect(json['font_size'], 48);
    expect(json['line_height'], 2.6);
    expect(json['margin'], 96);
    expect(json['margin_vertical'], 88);
    expect(json['font_weight'], 700);
    expect(json['embedded_fonts'], isFalse);
    expect(json['embedded_styles'], isFalse);
    expect(json['first_line_indent_em'], 3.5);
    expect(json['paragraph_spacing_em'], 1.5);
    expect(json['letter_spacing_em'], 0.25);
    expect(json['punctuation_trim'], isFalse);
    expect(json['script_conversion'], 'traditional');
    expect(json['underline_style'], 'dotted');
    expect(json['underline_scope'], 'fullLine');
    expect(json['two_page'], isTrue);

    expect(ReaderPrefs.fromJson(json), prefs);
  });

  test(
    'ReaderPrefs clamps typography fields to the Kindle contract bounds',
    () {
      final low = ReaderPrefs.fromJson(<String, dynamic>{
        'font_size': 1,
        'line_height': 0.1,
        'margin': -10,
        'margin_vertical': 0,
        'font_weight': 10,
        'first_line_indent_em': -3,
        'paragraph_spacing_em': -1,
        'letter_spacing_em': -5,
      });
      expect(low.fontSize, ReaderPrefs.minFontSize);
      expect(low.lineHeight, ReaderPrefs.minLineHeight);
      expect(low.margin, ReaderPrefs.minMargin);
      expect(low.marginVertical, ReaderPrefs.minMarginVertical);
      expect(low.fontWeight, ReaderPrefs.minFontWeight);
      expect(low.firstLineIndentEm, ReaderPrefs.minFirstLineIndentEm);
      expect(low.paragraphSpacingEm, ReaderPrefs.minParagraphSpacingEm);
      expect(low.letterSpacingEm, ReaderPrefs.minLetterSpacingEm);

      final high = ReaderPrefs.fromJson(<String, dynamic>{
        'font_size': 999,
        'line_height': 9,
        'margin': 999,
        'margin_vertical': 999,
        'font_weight': 9999,
        'first_line_indent_em': 9,
        'paragraph_spacing_em': 9,
        'letter_spacing_em': 9,
      });
      expect(high.fontSize, ReaderPrefs.maxFontSize);
      expect(high.lineHeight, ReaderPrefs.maxLineHeight);
      expect(high.margin, ReaderPrefs.maxMargin);
      expect(high.marginVertical, ReaderPrefs.maxMarginVertical);
      expect(high.fontWeight, ReaderPrefs.maxFontWeight);
      expect(high.firstLineIndentEm, ReaderPrefs.maxFirstLineIndentEm);
      expect(high.paragraphSpacingEm, ReaderPrefs.maxParagraphSpacingEm);
      expect(high.letterSpacingEm, ReaderPrefs.maxLetterSpacingEm);

      final bounds = ReaderPrefs.fromJson(<String, dynamic>{
        'font_size': 12,
        'line_height': 1.0,
        'margin': 8,
        'margin_vertical': 8,
        'font_weight': 100,
        'first_line_indent_em': 0.0,
        'paragraph_spacing_em': 0.0,
        'letter_spacing_em': -0.1,
      });
      expect(bounds.fontSize, 12);
      expect(bounds.lineHeight, 1.0);
      expect(bounds.margin, 8);
      expect(bounds.marginVertical, 8);
      expect(bounds.fontWeight, 100);
      expect(bounds.firstLineIndentEm, 0.0);
      expect(bounds.paragraphSpacingEm, 0.0);
      expect(bounds.letterSpacingEm, -0.1);

      final upperBounds = ReaderPrefs.fromJson(<String, dynamic>{
        'font_size': 48,
        'line_height': 2.6,
        'margin': 96,
        'margin_vertical': 96,
        'font_weight': 900,
        'first_line_indent_em': 4.0,
        'paragraph_spacing_em': 2.0,
        'letter_spacing_em': 0.5,
      });
      expect(upperBounds.fontSize, 48);
      expect(upperBounds.lineHeight, 2.6);
      expect(upperBounds.margin, 96);
      expect(upperBounds.marginVertical, 96);
      expect(upperBounds.fontWeight, 900);
      expect(upperBounds.firstLineIndentEm, 4.0);
      expect(upperBounds.paragraphSpacingEm, 2.0);
      expect(upperBounds.letterSpacingEm, 0.5);
    },
  );

  test('ReaderPrefs loads legacy JSON missing new keys with safe defaults', () {
    final legacy = <String, dynamic>{
      'font_size': 31,
      'line_height': 2.1,
      'margin': 72,
      'font_face': 'Source Han Serif',
      'paper': 'beige',
      'theme_style': 'editorial',
      'desktop_reader_mode': 'dualPageSpread',
      'vertical': true,
      'fine_typesetting': false,
      'force_bw_text': true,
      'page_turn_animation': 'fade',
      'two_page': true,
    };

    final prefs = ReaderPrefs.fromJson(legacy);
    expect(prefs.fontSize, 31);
    expect(prefs.lineHeight, 2.1);
    expect(prefs.margin, 72);
    expect(prefs.fontFace, 'Source Han Serif');
    expect(prefs.paper, ReaderPaper.beige);
    expect(prefs.themeStyle, MoyueThemeStyle.editorial);
    expect(prefs.desktopReaderMode, DesktopReaderMode.dualPageSpread);
    expect(prefs.twoPage, isTrue);
    expect(prefs.vertical, isTrue);
    expect(prefs.fineTypesetting, isFalse);
    expect(prefs.forceBwText, isTrue);
    expect(prefs.pageTurnAnimation, PageTurnAnimation.fade);

    expect(prefs.marginVertical, ReaderPrefs.defaultMarginVertical);
    expect(prefs.fontWeight, ReaderPrefs.defaultFontWeight);
    expect(prefs.embeddedFonts, isTrue);
    expect(prefs.embeddedStyles, isTrue);
    expect(prefs.firstLineIndentEm, ReaderPrefs.defaultFirstLineIndentEm);
    expect(prefs.paragraphSpacingEm, ReaderPrefs.defaultParagraphSpacingEm);
    expect(prefs.letterSpacingEm, ReaderPrefs.defaultLetterSpacingEm);
    expect(prefs.punctuationTrim, isTrue);
    expect(prefs.scriptConversion, ReaderScriptConversion.original);
    expect(prefs.underlineStyle, ReaderUnderlineStyle.off);
    expect(prefs.underlineScope, ReaderUnderlineScope.textOnly);

    // The pre-rename `underline` alias is still recovered for old snapshots.
    final aliased = ReaderPrefs.fromJson(<String, dynamic>{
      'underline': 'solid',
      'underline_scope': 'full_line',
    });
    expect(aliased.underlineStyle, ReaderUnderlineStyle.solid);
    expect(aliased.underlineScope, ReaderUnderlineScope.fullLine);

    final document = ReaderPrefsData.fromJson(<String, dynamic>{
      'version': 1,
      'global': legacy,
      'books': {'legacy-hash': legacy},
    });
    expect(document.global, prefs);
    expect(document.books['legacy-hash'], prefs);
  });

  test('AppState clamps 3.0x high-DPR font_size_px to at most 200', () async {
    final sdk = _RecordingStyleSdk();
    final state = AppState(sdk);
    addTearDown(state.dispose);
    state.setScreenMetrics(393, 852, 3.0, safeTop: 24, safeBottom: 24);
    await state.initialize();
    state.setFontSize(ReaderPrefs.maxFontSize);
    await state.openBook(state.books.first);
    final style = sdk.openedStyles.single;
    expect(style['dpi'], 288);
    expect(style['font_size_px'], 144);
    expect(style['font_size_px'] as int, lessThanOrEqualTo(200));

    // The payload clamp is defensive even if state exceeds the UI ceiling.
    final clampedSdk = _RecordingStyleSdk();
    final clamped = AppState(clampedSdk);
    addTearDown(clamped.dispose);
    clamped.setScreenMetrics(393, 852, 3.0, safeTop: 24, safeBottom: 24);
    await clamped.initialize();
    clamped.fontSize = 100;
    await clamped.openBook(clamped.books.first);
    expect(clampedSdk.openedStyles.single['font_size_px'], 200);
  });

  test('AppState maps every paper to its native theme name', () async {
    const expected = <ReaderPaper, String>{
      ReaderPaper.plaster: 'xuan_white',
      ReaderPaper.beige: 'eye_care_beige',
      ReaderPaper.bamboo: 'warm_parchment',
      ReaderPaper.obsidian: 'pine_soot_night',
      ReaderPaper.oled: 'pine_soot_night',
    };
    for (final entry in expected.entries) {
      final sdk = _RecordingStyleSdk();
      final state = AppState(sdk);
      state.setScreenMetrics(393, 852, 3.0, safeTop: 24, safeBottom: 24);
      await state.initialize();
      state.setPaper(entry.key);
      await state.openBook(state.books.first);
      expect(
        sdk.openedStyles.single['theme'],
        entry.value,
        reason: '${entry.key.name} should map to ${entry.value}',
      );
      state.dispose();
    }
  });

  test('AppState forwards every new typography field in reader_open', () async {
    final sdk = _RecordingStyleSdk();
    final state = AppState(sdk);
    addTearDown(state.dispose);
    state.setScreenMetrics(393, 852, 3.0, safeTop: 24, safeBottom: 24);
    await state.initialize();
    state.setFontSize(36);
    state.setLineHeight(2.2);
    state.setMargin(52);
    state.setMarginVertical(44);
    state.setFontWeight(700);
    state.setEmbeddedFonts(false);
    state.setEmbeddedStyles(false);
    state.setFirstLineIndentEm(1.5);
    state.setParagraphSpacingEm(0.8);
    state.setLetterSpacingEm(0.15);
    state.setPunctuationTrim(false);
    state.setScriptConversion(ReaderScriptConversion.traditional);
    state.setUnderlineStyle(ReaderUnderlineStyle.dotted);
    state.setUnderlineScope(ReaderUnderlineScope.fullLine);
    state.setPaper(ReaderPaper.bamboo);

    await state.openBook(state.books.first);
    final style = sdk.openedStyles.single;
    expect(style['font_size_px'], 108);
    expect(style['line_spacing_percent'], 220);
    expect(style['margin_horizontal_px'], 156);
    expect(style['margin_vertical_px'], 132);
    expect(style['dpi'], 288);
    expect(style['theme'], 'warm_parchment');
    expect(style['embedded_styles'], isFalse);
    expect(style['embedded_fonts'], isFalse);
    expect(style['font_weight'], 700);
    expect(style['first_line_indent_em'], 1.5);
    expect(style['paragraph_spacing_em'], 0.8);
    expect(style['letter_spacing_em'], 0.15);
    expect(style['punctuation_trim'], isFalse);
    expect(style['script_conversion'], 'traditional');
    expect(style['underline'], 'dotted');
    expect(style['underline_scope'], 'full_line');
  });

  testWidgets('MobileTypographySheet controls update state without overflow', (
    tester,
  ) async {
    final state = await _startMobile(tester);
    final canvas = tester.getRect(
      find.byKey(const Key('mobile-reader-canvas')),
    );
    await tester.tapAt(canvas.center);
    await tester.pumpAndSettle();
    await _tapKey(tester, 'mobile-action-typography');
    expect(_key('mobile-typography-sheet'), findsOneWidget);
    expect(tester.takeException(), isNull);

    final initialFontSize = state.fontSize;
    await _tapKey(tester, 'mobile-font-increase');
    expect(state.fontSize, initialFontSize + 1);
    await _tapKey(tester, 'mobile-weight-600');
    expect(state.fontWeight, 600);
    await _tapKey(tester, 'mobile-weight-decrease');
    expect(state.fontWeight, 575);
    await _tapKey(tester, 'mobile-embedded-fonts');
    expect(state.embeddedFonts, isFalse);
    await _tapKey(tester, 'mobile-force-bw');
    expect(state.forceBwText, isTrue);
    expect(tester.takeException(), isNull);

    await _tapKey(tester, 'mobile-typeset-tab-1');
    final initialLineHeight = state.lineHeight;
    await _tapSlider(tester, 'mobile-line-height-slider', 0.9);
    expect(state.lineHeight, greaterThan(initialLineHeight));
    expect(
      state.lineHeight,
      inInclusiveRange(ReaderPrefs.minLineHeight, ReaderPrefs.maxLineHeight),
    );
    final initialMargin = state.margin;
    await _tapSlider(tester, 'mobile-margin-slider', 0.2);
    expect(state.margin, isNot(initialMargin));
    expect(
      state.margin,
      inInclusiveRange(ReaderPrefs.minMargin, ReaderPrefs.maxMargin),
    );
    final initialMarginVertical = state.marginVertical;
    await _tapSlider(tester, 'mobile-margin-vertical-slider', 0.8);
    expect(state.marginVertical, isNot(initialMarginVertical));
    expect(
      state.marginVertical,
      inInclusiveRange(
        ReaderPrefs.minMarginVertical,
        ReaderPrefs.maxMarginVertical,
      ),
    );
    final initialIndent = state.firstLineIndentEm;
    await _tapSlider(tester, 'mobile-indent-slider', 0.9);
    expect(state.firstLineIndentEm, isNot(initialIndent));
    expect(
      state.firstLineIndentEm,
      inInclusiveRange(
        ReaderPrefs.minFirstLineIndentEm,
        ReaderPrefs.maxFirstLineIndentEm,
      ),
    );
    final initialParagraphSpacing = state.paragraphSpacingEm;
    await _tapSlider(tester, 'mobile-paragraph-spacing-slider', 0.8);
    expect(state.paragraphSpacingEm, isNot(initialParagraphSpacing));
    expect(
      state.paragraphSpacingEm,
      inInclusiveRange(
        ReaderPrefs.minParagraphSpacingEm,
        ReaderPrefs.maxParagraphSpacingEm,
      ),
    );
    final initialLetterSpacing = state.letterSpacingEm;
    await _tapSlider(tester, 'mobile-letter-spacing-slider', 0.8);
    expect(state.letterSpacingEm, isNot(initialLetterSpacing));
    expect(
      state.letterSpacingEm,
      inInclusiveRange(
        ReaderPrefs.minLetterSpacingEm,
        ReaderPrefs.maxLetterSpacingEm,
      ),
    );
    expect(tester.takeException(), isNull);

    await _tapKey(tester, 'mobile-typeset-tab-2');
    await _tapKey(tester, 'mobile-fine-typesetting');
    expect(state.fineTypesetting, isFalse);
    await _tapKey(tester, 'mobile-embedded-styles');
    expect(state.embeddedStyles, isFalse);
    await _tapKey(tester, 'mobile-punctuation-trim');
    expect(state.punctuationTrim, isFalse);
    await _tapKey(tester, 'mobile-writing-vertical');
    expect(state.vertical, isTrue);
    await _tapKey(tester, 'mobile-script-traditional');
    expect(state.scriptConversion, ReaderScriptConversion.traditional);
    await _tapKey(tester, 'mobile-page-turn-fade');
    expect(state.pageTurnAnimation, PageTurnAnimation.fade);
    expect(tester.takeException(), isNull);

    await _tapKey(tester, 'mobile-typeset-tab-3');
    await _tapKey(tester, 'mobile-underline-dotted');
    expect(state.underlineStyle, ReaderUnderlineStyle.dotted);
    await _tapKey(tester, 'mobile-underline-scope-fullLine');
    expect(state.underlineScope, ReaderUnderlineScope.fullLine);
    expect(tester.takeException(), isNull);

    await _tapKey(tester, 'mobile-paper-beige');
    expect(state.paper, ReaderPaper.beige);
    await _tapKey(tester, 'mobile-theme-v2');
    expect(state.themeStyle, MoyueThemeStyle.editorial);
    expect(tester.takeException(), isNull);

    await _tapKey(tester, 'mobile-typography-close');
    expect(_key('mobile-typography-sheet'), findsNothing);
  });

  for (final width in <double>[375, 430]) {
    testWidgets(
      'MobileTypographySheet stays overflow-free at ${width.toInt()} px',
      (tester) async {
        await _startMobile(tester, width: width);
        final canvas = tester.getRect(
          find.byKey(const Key('mobile-reader-canvas')),
        );
        await tester.tapAt(canvas.center);
        await tester.pumpAndSettle();
        await _tapKey(tester, 'mobile-action-typography');
        expect(_key('mobile-typography-sheet'), findsOneWidget);
        expect(tester.takeException(), isNull);
        for (final tab in const [1, 2, 3, 0]) {
          await _tapKey(tester, 'mobile-typeset-tab-$tab');
          expect(tester.takeException(), isNull);
        }
        await _tapKey(tester, 'mobile-theme-v2');
        expect(tester.takeException(), isNull);
        await _tapKey(tester, 'mobile-typography-close');
        expect(_key('mobile-typography-sheet'), findsNothing);
      },
    );
  }

  testWidgets(
    'desktop reader typeset dialog controls update state without overflow',
    (tester) async {
      final state = await _startDesktop(tester);
      await _tapKey(tester, 'desktop-typography-button');
      expect(_key('desktop-typography-dialog'), findsOneWidget);
      expect(tester.takeException(), isNull);

      await _tapKey(tester, 'desktop-weight-increase');
      expect(state.fontWeight, 425);
      await _tapKey(tester, 'desktop-weight-600');
      expect(state.fontWeight, 600);
      await _tapKey(tester, 'desktop-weight-decrease');
      expect(state.fontWeight, 575);
      await _tapKey(tester, 'desktop-embedded-fonts');
      expect(state.embeddedFonts, isFalse);
      await _tapKey(tester, 'desktop-force-bw');
      expect(state.forceBwText, isTrue);
      final initialFontSize = state.fontSize;
      await _tapSlider(tester, 'desktop-font-slider', 0.85);
      expect(state.fontSize, isNot(initialFontSize));
      expect(
        state.fontSize,
        inInclusiveRange(ReaderPrefs.minFontSize, ReaderPrefs.maxFontSize),
      );
      expect(tester.takeException(), isNull);

      await _tapKey(tester, 'desktop-typeset-tab-1');
      final initialLineHeight = state.lineHeight;
      await _tapSlider(tester, 'desktop-line-height-slider', 0.9);
      expect(state.lineHeight, isNot(initialLineHeight));
      expect(
        state.lineHeight,
        inInclusiveRange(ReaderPrefs.minLineHeight, ReaderPrefs.maxLineHeight),
      );
      final initialMargin = state.margin;
      await _tapSlider(tester, 'desktop-margin-slider', 0.2);
      expect(state.margin, isNot(initialMargin));
      expect(
        state.margin,
        inInclusiveRange(ReaderPrefs.minMargin, ReaderPrefs.maxMargin),
      );
      final initialMarginVertical = state.marginVertical;
      await _tapSlider(tester, 'desktop-margin-vertical-slider', 0.8);
      expect(state.marginVertical, isNot(initialMarginVertical));
      expect(
        state.marginVertical,
        inInclusiveRange(
          ReaderPrefs.minMarginVertical,
          ReaderPrefs.maxMarginVertical,
        ),
      );
      final initialIndent = state.firstLineIndentEm;
      await _tapSlider(tester, 'desktop-indent-slider', 0.9);
      expect(state.firstLineIndentEm, isNot(initialIndent));
      expect(
        state.firstLineIndentEm,
        inInclusiveRange(
          ReaderPrefs.minFirstLineIndentEm,
          ReaderPrefs.maxFirstLineIndentEm,
        ),
      );
      final initialParagraphSpacing = state.paragraphSpacingEm;
      await _tapSlider(tester, 'desktop-paragraph-spacing-slider', 0.8);
      expect(state.paragraphSpacingEm, isNot(initialParagraphSpacing));
      expect(
        state.paragraphSpacingEm,
        inInclusiveRange(
          ReaderPrefs.minParagraphSpacingEm,
          ReaderPrefs.maxParagraphSpacingEm,
        ),
      );
      final initialLetterSpacing = state.letterSpacingEm;
      await _tapSlider(tester, 'desktop-letter-spacing-slider', 0.8);
      expect(state.letterSpacingEm, isNot(initialLetterSpacing));
      expect(
        state.letterSpacingEm,
        inInclusiveRange(
          ReaderPrefs.minLetterSpacingEm,
          ReaderPrefs.maxLetterSpacingEm,
        ),
      );
      expect(tester.takeException(), isNull);

      await _tapKey(tester, 'desktop-typeset-tab-2');
      await _tapKey(tester, 'desktop-fine-typesetting');
      expect(state.fineTypesetting, isFalse);
      await _tapKey(tester, 'desktop-embedded-styles');
      expect(state.embeddedStyles, isFalse);
      await _tapKey(tester, 'desktop-punctuation-trim');
      expect(state.punctuationTrim, isFalse);
      await _tapKey(tester, 'desktop-writing-vertical');
      expect(state.vertical, isTrue);
      await _tapKey(tester, 'desktop-script-simplified');
      expect(state.scriptConversion, ReaderScriptConversion.simplified);
      await _tapKey(tester, 'desktop-page-turn-none');
      expect(state.pageTurnAnimation, PageTurnAnimation.none);
      expect(tester.takeException(), isNull);

      await _tapKey(tester, 'desktop-typeset-tab-3');
      await _tapKey(tester, 'desktop-underline-solid');
      expect(state.underlineStyle, ReaderUnderlineStyle.solid);
      await _tapKey(tester, 'desktop-underline-scope-fullLine');
      expect(state.underlineScope, ReaderUnderlineScope.fullLine);
      expect(tester.takeException(), isNull);

      await _tapKey(tester, 'desktop-paper-bamboo');
      expect(state.paper, ReaderPaper.bamboo);
      await _tapKey(tester, 'desktop-theme-v2');
      expect(state.themeStyle, MoyueThemeStyle.editorial);
      expect(tester.takeException(), isNull);

      await _tapKey(tester, 'desktop-typography-close');
      expect(_key('desktop-typography-dialog'), findsNothing);
    },
  );
}
