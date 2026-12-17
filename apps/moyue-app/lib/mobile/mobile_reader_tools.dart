import 'package:material_ui/material_ui.dart';

import '../core/reader_tools.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';

/// Reading paper and software dimming controls for the mobile canvas.
Future<void> showReaderLightSheet(BuildContext context, AppState state) =>
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (context) => ListenableBuilder(
        listenable: state,
        builder: (context, _) => ReaderToolSheet(
          title: '主题与亮度',
          children: [
            Wrap(
              spacing: 8,
              children: [
                for (final paper in ReaderPaper.values)
                  ChoiceChip(
                    key: ValueKey('reader-light-${paper.name}'),
                    label: Text(paper.label),
                    selected: state.paper == paper,
                    avatar: CircleAvatar(backgroundColor: paper.surface),
                    onSelected: (_) => state.setPaper(paper),
                  ),
              ],
            ),
            const SizedBox(height: 12),
            Text('阅读亮度 ${(state.readerBrightness * 100).round()}%'),
            Slider(
              key: const Key('reader-brightness'),
              min: .25,
              max: 1,
              divisions: 15,
              value: state.readerBrightness,
              onChanged: state.setReaderBrightness,
              semanticFormatterCallback: (value) =>
                  '阅读亮度 ${(value * 100).round()}%',
            ),
          ],
        ),
      ),
    );

/// Progress details and an explicit jump to a chosen page.
Future<void> showReaderProgressSheet(BuildContext context, AppState state) {
  double? dragPage;
  return showModalBottomSheet<void>(
    context: context,
    builder: (context) => StatefulBuilder(
      builder: (context, setSheetState) => ListenableBuilder(
        listenable: state,
        builder: (context, _) {
          final position = state.position!;
          final max = (position.pageCount - 1)
              .clamp(1, position.pageCount)
              .toDouble();
          return ReaderToolSheet(
            title: '阅读进度',
            children: [
              Text(
                '当前章节 ${(chapterProgress(position, state.toc) * 100).round()}%',
              ),
              Text(
                '全书 ${(position.fraction.clamp(0, 1) * 100).round()}% · ${state.readingTime}',
              ),
              Text(
                '第 ${(dragPage?.round() ?? position.page) + 1} 页 / ${position.pageCount} 页',
              ),
              Slider(
                key: const Key('mobile-progress-jump'),
                value: (dragPage ?? position.page).clamp(0.0, max).toDouble(),
                max: max,
                onChanged: position.pageCount <= 1
                    ? null
                    : (value) => setSheetState(() => dragPage = value),
                onChangeEnd: (value) async {
                  await state.goToPage(value.round());
                  if (context.mounted) setSheetState(() => dragPage = null);
                },
              ),
            ],
          );
        },
      ),
    ),
  );
}

/// Safe-area sheet with short controls and room for text scaling.
class ReaderToolSheet extends StatelessWidget {
  const ReaderToolSheet({
    super.key,
    required this.title,
    required this.children,
  });

  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => SafeArea(
    top: false,
    child: SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  title,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
              ),
              IconButton(
                tooltip: '关闭面板',
                onPressed: () => Navigator.pop(context),
                icon: const Icon(Icons.close),
              ),
            ],
          ),
          ...children,
        ],
      ),
    ),
  );
}
