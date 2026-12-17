import 'package:material_ui/material_ui.dart';

import '../core/window_stealth.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';

const _chrome = Color(0xe6202530);
const _outline = Color(0xbfe5e9ed);

/// Keeps the window adjustment pill accessible on a transparent page.
class StealthReaderControls extends StatelessWidget {
  const StealthReaderControls({
    super.key,
    required this.state,
    required this.child,
  });

  final AppState state;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final adjusting = state.stealthAdjusting;
    return Stack(
      key: const Key('stealth-surface'),
      fit: StackFit.expand,
      children: [
        Padding(
          padding: EdgeInsets.only(top: adjusting ? 48 : 0),
          child: Opacity(
            key: const Key('stealth-reading-opacity'),
            opacity: state.stealthOpacity,
            child: child,
          ),
        ),
        if (adjusting) ...[
          const IgnorePointer(
            child: DecoratedBox(
              key: Key('stealth-adjustment-border'),
              decoration: BoxDecoration(
                border: Border.fromBorderSide(
                  BorderSide(color: _outline, width: 1.5),
                ),
              ),
            ),
          ),
          const Positioned(
            left: WindowStealth.dragLeft,
            top: WindowStealth.dragTop,
            right: WindowStealth.dragRight,
            child: MouseRegion(
              key: Key('stealth-drag-bar'),
              cursor: SystemMouseCursors.move,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: _chrome,
                  borderRadius: BorderRadius.all(Radius.circular(8)),
                ),
                child: SizedBox(
                  height: WindowStealth.dragHeight,
                  child: Row(
                    children: [
                      SizedBox(width: 12),
                      Icon(Icons.drag_indicator, color: Colors.white, size: 18),
                      SizedBox(width: 6),
                      Expanded(
                        child: Text(
                          '拖动窗口',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(color: Colors.white, fontSize: 13),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          Positioned(
            top: 52,
            right: 8,
            left: 8,
            bottom: 12,
            child: Align(
              alignment: Alignment.topRight,
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 306),
                child: _StealthPanel(state: state),
              ),
            ),
          ),
          const Positioned(
            bottom: 2,
            right: 2,
            child: IgnorePointer(
              child: RotatedBox(
                quarterTurns: 1,
                child: Icon(Icons.open_in_full, color: _outline, size: 14),
              ),
            ),
          ),
        ],
        Positioned(
          right: 6,
          top: 6,
          child: Material(
            color: _chrome,
            shape: const StadiumBorder(side: BorderSide(color: _outline)),
            child: IconButton(
              key: const Key('stealth-pill'),
              tooltip: adjusting ? '隐藏窗口调整' : '调整摸鱼窗口',
              isSelected: adjusting,
              onPressed: () => state.setStealthOptions(adjusting: !adjusting),
              color: Colors.white,
              iconSize: 18,
              icon: const Icon(Icons.tune),
              selectedIcon: const Icon(Icons.check),
            ),
          ),
        ),
      ],
    );
  }
}

class _StealthPanel extends StatelessWidget {
  const _StealthPanel({required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) {
    final position = state.position!;
    final lastPage =
        position.page + (state.nextFrame == null ? 1 : 2) >= position.pageCount;
    return Material(
      key: const Key('stealth-adjustment-panel'),
      color: Theme.of(context).colorScheme.surface.withValues(alpha: .98),
      borderRadius: BorderRadius.circular(12),
      clipBehavior: Clip.antiAlias,
      elevation: 4,
      child: SingleChildScrollView(
        primary: false,
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: 4,
              children: [
                for (final size in StealthWindowSize.values)
                  OutlinedButton(
                    key: ValueKey('stealth-size-${size.name}'),
                    onPressed: () => state.resizeStealthWindow(size),
                    child: Text(size.label),
                  ),
              ],
            ),
            const Divider(),
            Wrap(
              spacing: 4,
              children: [
                for (final ink in StealthInk.values)
                  ChoiceChip(
                    key: ValueKey('stealth-ink-${ink.name}'),
                    label: Text(ink.label),
                    selected: state.stealthInk == ink,
                    onSelected: (_) => state.setStealthOptions(ink: ink),
                  ),
              ],
            ),
            SwitchListTile(
              key: const Key('stealth-backdrop'),
              title: const Text('微底衬'),
              value: state.stealthBackdrop,
              dense: true,
              contentPadding: EdgeInsets.zero,
              onChanged: (value) => state.setStealthOptions(backdrop: value),
            ),
            Text('阅读不透明度 ${(state.stealthOpacity * 100).round()}%'),
            Slider(
              key: const Key('stealth-opacity'),
              min: .20,
              max: 1,
              value: state.stealthOpacity,
              label: '${(state.stealthOpacity * 100).round()}%',
              semanticFormatterCallback: (value) =>
                  '阅读不透明度 ${(value * 100).round()}%',
              onChanged: (value) => state.setStealthOptions(opacity: value),
            ),
            Wrap(
              children: [
                IconButton(
                  key: const Key('stealth-topmost'),
                  isSelected: state.stealthAlwaysOnTop,
                  tooltip: '窗口置顶',
                  onPressed: () => state.setStealthOptions(
                    alwaysOnTop: !state.stealthAlwaysOnTop,
                  ),
                  icon: const Icon(Icons.push_pin_outlined),
                  selectedIcon: const Icon(Icons.push_pin),
                ),
                IconButton(
                  tooltip: '上一页',
                  onPressed: position.page == 0
                      ? null
                      : () => state.turnPage(-1),
                  icon: const Icon(Icons.chevron_left),
                ),
                IconButton(
                  tooltip: '下一页',
                  onPressed: lastPage ? null : () => state.turnPage(1),
                  icon: const Icon(Icons.chevron_right),
                ),
                IconButton(
                  key: const Key('stealth-boss'),
                  tooltip: '老板键（Esc）',
                  onPressed: state.toggleBoss,
                  icon: const Icon(Icons.remove),
                ),
                IconButton(
                  key: const Key('stealth-exit'),
                  tooltip: '退出摸鱼模式（M）',
                  onPressed: () => state.setStealthEnabled(false),
                  icon: const Icon(Icons.close),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
