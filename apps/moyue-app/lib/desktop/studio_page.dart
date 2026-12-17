import 'package:material_ui/material_ui.dart';

import '../core/demo_books.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/reader_font_selector.dart';

/// D06. Independent app chrome, reader views and live typography controls.
class StudioPage extends StatelessWidget {
  const StudioPage({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final scheme = Theme.of(context).colorScheme;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(
        MoyueSpace.xl,
        MoyueSpace.lg,
        MoyueSpace.xl,
        MoyueSpace.xxl,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('外观工作室', style: t.pageTitle),
          const SizedBox(height: MoyueSpace.xs),
          Text('独立调节界面主题、书架版式与阅读排版参数', style: t.caption),
          if (!state.isDemo) ...[
            const SizedBox(height: MoyueSpace.md),
            CloudSyncSettings(state: state),
          ],
          const SizedBox(height: MoyueSpace.lg),
          LayoutBuilder(
            builder: (context, constraints) {
              final controlsPanel = Theme(
                data: Theme.of(context).copyWith(
                  colorScheme: scheme.copyWith(
                    onSurface: t.onConsole,
                    onSurfaceVariant: t.onConsole,
                    outline: t.onConsole.withValues(alpha: .45),
                    secondaryContainer: t.accent,
                    onSecondaryContainer: t.editorial ? Colors.white : t.ink,
                  ),
                ),
                child: _controls(t),
              );
              if (constraints.maxWidth < 820) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    _preview(t),
                    const SizedBox(height: MoyueSpace.lg),
                    controlsPanel,
                  ],
                );
              }
              return Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(flex: 11, child: _preview(t)),
                  const SizedBox(width: MoyueSpace.lg),
                  Expanded(flex: 10, child: controlsPanel),
                ],
              );
            },
          ),
        ],
      ),
    );
  }

  Widget _preview(MoyueThemeTokens t) => Container(
    key: const Key('live-preview'),
    constraints: const BoxConstraints(minHeight: 480),
    padding: EdgeInsets.symmetric(
      horizontal: state.margin.clamp(16, 88),
      vertical: MoyueSpace.xl,
    ),
    decoration: BoxDecoration(
      color: state.paper.surface,
      border: Border.all(color: t.rule),
      borderRadius: BorderRadius.circular(t.editorial ? 20 : 0),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          '正文预览 · ${state.paper.label} · ${state.fontSize.round()} PX',
          style: t.mono.copyWith(
            color: state.paper.ink.withValues(alpha: .65),
            letterSpacing: 0,
          ),
        ),
        const SizedBox(height: MoyueSpace.xl),
        Text(
          '光的边界',
          style: readingTypeface.copyWith(
            fontFamily: state.fontFace,
            color: state.paper.ink,
            fontSize: state.fontSize + 10,
            fontWeight: FontWeight.w700,
          ),
        ),
        const SizedBox(height: MoyueSpace.lg),
        Text(
          demoPassages.first,
          style: readingTypeface.copyWith(
            fontFamily: state.fontFace,
            color: state.paper.ink,
            fontSize: state.fontSize,
            height: state.lineHeight,
          ),
        ),
      ],
    ),
  );

  Widget _controls(MoyueThemeTokens t) => Container(
    padding: const EdgeInsets.all(MoyueSpace.lg),
    decoration: BoxDecoration(
      color: t.console,
      borderRadius: BorderRadius.circular(t.editorial ? 20 : 0),
    ),
    child: DefaultTextStyle.merge(
      style: TextStyle(color: t.onConsole),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const Text(
            '主题',
            style: TextStyle(fontSize: 17, fontWeight: FontWeight.w700),
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Expanded(
                child: _themeChoice(
                  t,
                  MoyueThemeStyle.avantGarde,
                  'v3 前卫曜石',
                  'theme-avant-garde',
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: _themeChoice(
                  t,
                  MoyueThemeStyle.editorial,
                  'v2 流光时尚',
                  'theme-editorial',
                ),
              ),
            ],
          ),
          const SizedBox(height: 18),
          _ViewSetting(
            title: '书架',
            id: 'shelf-mode',
            current: state.shelfViewMode,
            options: const {
              ShelfViewMode.spineRack: '竖排书脊',
              ShelfViewMode.staggeredGallery: '错落画廊',
            },
            onChanged: state.setShelfViewMode,
          ),
          _ViewSetting(
            title: '阅读版式',
            id: 'reader-mode',
            current: state.desktopReaderMode,
            options: const {
              DesktopReaderMode.asymmetricMarginalia: '边注正文',
              DesktopReaderMode.dualPageSpread: '无框双页',
            },
            onChanged: state.setDesktopReaderMode,
          ),
          _ViewSetting(
            title: '进度条',
            id: 'progress-mode',
            current: state.progressBarStyle,
            options: const {
              ProgressBarStyle.vernierCaliper: '游标卡尺',
              ProgressBarStyle.minimalPill: '页码胶囊',
            },
            onChanged: state.setProgressBarStyle,
          ),
          const SizedBox(height: 10),
          ReaderFontSelector(
            state: state,
            foreground: t.onConsole,
            surface: t.console,
          ),
          Row(
            children: [
              const Expanded(child: Text('字号')),
              IconButton(
                tooltip: '减小字号',
                color: t.onConsole,
                onPressed: state.fontSize <= 16
                    ? null
                    : () => state.setFontSize(state.fontSize - 1),
                icon: const Icon(Icons.remove),
              ),
              Text(
                '${state.fontSize.round()} px',
                style: t.mono.copyWith(color: t.onConsole),
              ),
              IconButton(
                key: const Key('font-increase'),
                tooltip: '增大字号',
                color: t.onConsole,
                onPressed: state.fontSize >= 40
                    ? null
                    : () => state.setFontSize(state.fontSize + 1),
                icon: const Icon(Icons.add),
              ),
            ],
          ),
          _Slider(
            title: '行距',
            value: state.lineHeight,
            display: state.lineHeight.toStringAsFixed(2),
            min: 1.2,
            max: 2.4,
            divisions: 24,
            onChanged: state.setLineHeight,
          ),
          _Slider(
            title: '页边距',
            value: state.margin,
            display: '${state.margin.round()} px',
            min: 16,
            max: 88,
            divisions: 18,
            onChanged: state.setMargin,
          ),
          const SizedBox(height: 12),
          const Text('阅读纸样', style: TextStyle(fontWeight: FontWeight.w700)),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              for (final paper in ReaderPaper.values)
                Semantics(
                  button: true,
                  selected: state.paper == paper,
                  child: Tooltip(
                    message: paper.label,
                    child: InkWell(
                      key: ValueKey('paper-${paper.name}'),
                      onTap: () => state.setPaper(paper),
                      borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
                      child: Container(
                        alignment: Alignment.center,
                        width: 54,
                        height: 44,
                        decoration: BoxDecoration(
                          color: paper.surface,
                          borderRadius: BorderRadius.circular(
                            t.editorial ? 12 : 0,
                          ),
                          border: Border.all(
                            color: state.paper == paper ? t.accent : t.rule,
                            width: state.paper == paper ? 2 : 1,
                          ),
                        ),
                        child: Text(
                          paper.label,
                          style: TextStyle(color: paper.ink, fontSize: 11),
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ],
      ),
    ),
  );

  Widget _themeChoice(
    MoyueThemeTokens t,
    MoyueThemeStyle style,
    String label,
    String key,
  ) {
    final active = state.themeStyle == style;
    return Semantics(
      selected: active,
      child: OutlinedButton(
        key: ValueKey(key),
        style: OutlinedButton.styleFrom(
          foregroundColor: t.onConsole,
          side: BorderSide(
            color: active ? t.accent : t.onConsole.withValues(alpha: .45),
          ),
          padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 10),
        ),
        onPressed: () => state.setThemeStyle(style),
        child: Text(label, textAlign: TextAlign.center),
      ),
    );
  }
}

class _ViewSetting<T> extends StatelessWidget {
  const _ViewSetting({
    required this.title,
    required this.id,
    required this.current,
    required this.options,
    required this.onChanged,
  });

  final String title;
  final String id;
  final T current;
  final Map<T, String> options;
  final ValueChanged<T> onChanged;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: MoyueSpace.sm),
    child: Row(
      children: [
        SizedBox(width: 72, child: Text(title)),
        Expanded(
          child: SegmentedButton<T>(
            key: ValueKey(id),
            showSelectedIcon: false,
            segments: [
              for (final entry in options.entries)
                ButtonSegment(
                  value: entry.key,
                  label: Text(entry.value, textAlign: TextAlign.center),
                ),
            ],
            selected: {current},
            onSelectionChanged: (values) => onChanged(values.single),
          ),
        ),
      ],
    ),
  );
}

class _Slider extends StatelessWidget {
  const _Slider({
    required this.title,
    required this.value,
    required this.display,
    required this.min,
    required this.max,
    required this.divisions,
    required this.onChanged,
  });

  final String title;
  final double value;
  final String display;
  final double min;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Row(
      children: [
        SizedBox(width: 60, child: Text(title)),
        Expanded(
          child: Semantics(
            label: title,
            child: Slider(
              min: min,
              max: max,
              divisions: divisions,
              value: value,
              label: display,
              onChanged: onChanged,
            ),
          ),
        ),
        SizedBox(
          width: 52,
          child: Text(
            display,
            textAlign: TextAlign.right,
            style: t.mono.copyWith(color: t.onConsole, letterSpacing: 0),
          ),
        ),
      ],
    );
  }
}
