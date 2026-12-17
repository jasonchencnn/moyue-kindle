import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/state/reader_prefs.dart';
import 'package:moyue_app/widgets/native_reader_frame.dart';
import 'package:moyue_app/widgets/page_turn_transition.dart';

ReaderFrame _makeRgbaFrame(int page, int r, int g, int b) {
  const width = 4;
  const height = 4;
  final pixels = Uint8List(width * height * 4);
  for (var i = 0; i < width * height; i++) {
    pixels[i * 4] = r;
    pixels[i * 4 + 1] = g;
    pixels[i * 4 + 2] = b;
    pixels[i * 4 + 3] = 255;
  }
  return ReaderFrame(
    position: ReaderPosition(page, 10, '/body/p[$page]', page / 10),
    pixels: pixels,
    width: width,
    height: height,
    stride: width * 4,
  );
}

void main() {
  group('PageTurnTransition', () {
    for (final mode in PageTurnAnimation.values) {
      testWidgets('renders forward and backward transitions for ${mode.name}', (
        tester,
      ) async {
        var page = 0;
        late StateSetter setHostState;

        await tester.pumpWidget(
          MaterialApp(
            home: StatefulBuilder(
              builder: (context, setState) {
                setHostState = setState;
                return SizedBox(
                  width: 360,
                  height: 640,
                  child: PageTurnTransition(
                    pageKey: 'book:$page',
                    pageIndex: page,
                    mode: mode,
                    child: ColoredBox(
                      key: ValueKey('page-$page'),
                      color: const Color(0xFFFAF8F5),
                      child: Center(child: Text('Page $page')),
                    ),
                  ),
                );
              },
            ),
          ),
        );

        expect(find.text('Page 0'), findsOneWidget);

        // Turn forward: 0 -> 1
        setHostState(() => page = 1);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 100));

        if (mode == PageTurnAnimation.none) {
          expect(find.text('Page 0'), findsNothing);
          expect(find.text('Page 1'), findsOneWidget);
        } else {
          // Both outgoing and incoming pages are present mid-transition.
          expect(find.text('Page 0'), findsOneWidget);
          expect(find.text('Page 1'), findsOneWidget);
        }

        await tester.pumpAndSettle();
        expect(find.text('Page 0'), findsNothing);
        expect(find.text('Page 1'), findsOneWidget);

        // Turn backward: 1 -> 0
        setHostState(() => page = 0);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 100));

        if (mode == PageTurnAnimation.none) {
          expect(find.text('Page 1'), findsNothing);
          expect(find.text('Page 0'), findsOneWidget);
        } else {
          expect(find.text('Page 1'), findsOneWidget);
          expect(find.text('Page 0'), findsOneWidget);
        }

        await tester.pumpAndSettle();
        expect(find.text('Page 1'), findsNothing);
        expect(find.text('Page 0'), findsOneWidget);
      });
    }

    testWidgets('respects MediaQuery disableAnimations', (tester) async {
      var page = 0;
      late StateSetter setHostState;

      await tester.pumpWidget(
        MaterialApp(
          home: MediaQuery(
            data: const MediaQueryData(disableAnimations: true),
            child: StatefulBuilder(
              builder: (context, setState) {
                setHostState = setState;
                return PageTurnTransition(
                  pageKey: 'book:$page',
                  pageIndex: page,
                  mode: PageTurnAnimation.curl,
                  child: Text('Page $page', key: ValueKey('page-$page')),
                );
              },
            ),
          ),
        ),
      );

      setHostState(() => page = 1);
      await tester.pump();
      expect(find.text('Page 0'), findsNothing);
      expect(find.text('Page 1'), findsOneWidget);
    });
  });

  group('ReaderPrefs pageTurnAnimation persistence', () {
    test('defaults to curl and round-trips through JSON and store', () {
      const defaults = ReaderPrefs();
      expect(defaults.pageTurnAnimation, PageTurnAnimation.curl);

      for (final mode in PageTurnAnimation.values) {
        final prefs = defaults.copyWith(pageTurnAnimation: mode);
        final restored = ReaderPrefs.fromJson(prefs.toJson());
        expect(restored.pageTurnAnimation, mode);
        expect(restored, prefs);
      }

      // Unknown enum name falls back to curl.
      final fallback = ReaderPrefs.fromJson({
        'page_turn_animation': 'unknown_mode',
      });
      expect(fallback.pageTurnAnimation, PageTurnAnimation.curl);

      // Persist to disk via ReaderPrefsStore.
      final dir = Directory.systemTemp.createTempSync('moyue_prefs_test_');
      try {
        final store = ReaderPrefsStore(dir);
        final data = ReaderPrefsData(
          global: const ReaderPrefs(pageTurnAnimation: PageTurnAnimation.cover),
          books: {
            'book-1': const ReaderPrefs(
              pageTurnAnimation: PageTurnAnimation.slide,
            ),
          },
        );
        store.save(data);
        final loaded = store.load();
        expect(loaded, isNotNull);
        expect(loaded!.global.pageTurnAnimation, PageTurnAnimation.cover);
        expect(
          loaded.books['book-1']?.pageTurnAnimation,
          PageTurnAnimation.slide,
        );
      } finally {
        dir.deleteSync(recursive: true);
      }
    });
  });

  group('NativeReaderFrame flicker regression', () {
    testWidgets('keeps previous decoded image visible until new frame decodes', (
      tester,
    ) async {
      final frame0 = _makeRgbaFrame(0, 240, 235, 225);
      final frame1 = _makeRgbaFrame(1, 210, 220, 230);
      var currentFrame = frame0;
      late StateSetter setHostState;

      await tester.pumpWidget(
        MaterialApp(
          home: StatefulBuilder(
            builder: (context, setState) {
              setHostState = setState;
              return NativeReaderFrame(frame: currentFrame);
            },
          ),
        ),
      );

      // Wait for initial async ui.decodeImageFromPixels to finish.
      await tester.runAsync(() async {
        await Future<void>.delayed(const Duration(milliseconds: 50));
      });
      await tester.pump();

      final initialRaw = tester.widget<RawImage>(find.byType(RawImage));
      final firstImage = initialRaw.image;
      expect(firstImage, isNotNull);

      // Switch to frame1: before decoding completes, image must NOT become null.
      setHostState(() => currentFrame = frame1);
      await tester.pump();

      final midRaw = tester.widget<RawImage>(find.byType(RawImage));
      expect(midRaw.image, isNotNull);

      // Wait for frame1 to finish decoding and post-frame disposal to run.
      await tester.runAsync(() async {
        await Future<void>.delayed(const Duration(milliseconds: 50));
      });
      await tester.pump();
      await tester.pump();

      final nextRaw = tester.widget<RawImage>(find.byType(RawImage));
      expect(nextRaw.image, isNotNull);
      expect(identical(nextRaw.image, firstImage), isFalse);
    });

    for (final mode in PageTurnAnimation.values) {
      testWidgets(
        'PageTurnTransition (${mode.name}) reparents NativeReaderFrame without double-flash',
        (tester) async {
          final frame0 = _makeRgbaFrame(10, 245, 240, 230);
          final frame1 = _makeRgbaFrame(11, 220, 230, 240);
          var page = 0;
          var activeFrame = frame0;
          late StateSetter setHostState;

          await tester.pumpWidget(
            MaterialApp(
              home: StatefulBuilder(
                builder: (context, setState) {
                  setHostState = setState;
                  return SizedBox(
                    width: 360,
                    height: 640,
                    child: PageTurnTransition(
                      pageKey: 'book:$page',
                      pageIndex: page,
                      mode: mode,
                      child: NativeReaderFrame(frame: activeFrame),
                    ),
                  );
                },
              ),
            ),
          );

          // Let frame0 decode.
          await tester.runAsync(() async {
            await Future<void>.delayed(const Duration(milliseconds: 50));
          });
          await tester.pump();

          final beforeRaw = tester.widget<RawImage>(find.byType(RawImage));
          expect(beforeRaw.image, isNotNull);

          // Turn to page 1.
          setHostState(() {
            page = 1;
            activeFrame = frame1;
          });
          await tester.pump();

          // Outgoing page (or single retained frame for `none`) must stay decoded
          // immediately at animation start (no first flash).
          final startRaws = tester
              .widgetList<RawImage>(find.byType(RawImage))
              .toList();
          expect(startRaws.any((r) => r.image != null), isTrue);

          // Let frame1 finish decoding during animation.
          await tester.runAsync(() async {
            await Future<void>.delayed(const Duration(milliseconds: 50));
          });
          await tester.pump(const Duration(milliseconds: 100));

          final midRaws = tester
              .widgetList<RawImage>(find.byType(RawImage))
              .toList();
          expect(midRaws.every((r) => r.image != null), isTrue);

          // Finish animation: incoming NativeReaderFrame must be reparented
          // in-place without unmounting or reverting RawImage.image to null
          // (no second flash).
          await tester.pumpAndSettle();
          final afterRaw = tester.widget<RawImage>(find.byType(RawImage));
          expect(afterRaw.image, isNotNull);
        },
      );
    }
  });
}
