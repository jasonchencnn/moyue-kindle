import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/widgets/cover_palette.dart';
import 'package:moyue_app/widgets/spine_backdrop.dart';

/// A valid 1x1 transparent PNG, enough for the memory image and the decoder.
final _png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=',
);

class _CoverState extends AppState {
  _CoverState() : super(MemorySdk());

  @override
  Future<Uint8List?> coverFor(LibraryBook book) async => _png;
}

const _book = LibraryBook(
  hash: 'spine-1',
  title: '光的边界',
  author: '林照',
  format: 'EPUB',
);

void main() {
  test('coverThemeColor keeps a saturated hue at a readable lightness', () {
    final pixels = Uint8List.fromList([
      for (var i = 0; i < 64; i++) ...[255, 0, 0, 255],
    ]);
    final color = coverThemeColor(pixels, width: 8, height: 8);
    final hsl = HSLColor.fromColor(color);
    expect(color.a, 1);
    expect(hsl.lightness, closeTo(.30, .001));
    expect(hsl.saturation, greaterThanOrEqualTo(.18));
    expect(hsl.hue, anyOf(lessThan(10.0), greaterThan(350.0)));
  });

  test('coverThemeColor survives transparent and blank covers', () {
    final transparent = Uint8List.fromList(List.filled(16, 0));
    expect(
      coverThemeColor(transparent, width: 2, height: 2),
      const Color(0xff55524a),
    );
  });

  testWidgets('SpineBackdrop crops a cover over its extracted theme colour', (
    tester,
  ) async {
    final state = _CoverState();
    addTearDown(state.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Center(
            child: SizedBox(
              width: 60,
              height: 180,
              child: SpineBackdrop(
                state: state,
                book: _book,
                fallbackColor: const Color(0xff29292b),
                imageKey: const ValueKey('spine-cover-spine-1'),
                child: const Center(
                  child: Text(
                    '光\n的\n边\n界',
                    style: TextStyle(color: Colors.white),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pump();

    final image = _keyed('spine-cover-spine-1');
    expect(image, findsOneWidget);
    final data = tester.widget<Image>(image).image;
    expect(data, isA<MemoryImage>());
    expect(find.text('光\n的\n边\n界'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}

Finder _keyed(String key) => find.byKey(ValueKey(key));
