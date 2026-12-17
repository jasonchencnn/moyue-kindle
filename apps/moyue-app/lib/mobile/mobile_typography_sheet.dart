import 'dart:math' as math;
import 'dart:ui';

import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';
import '../state/reader_prefs.dart';
import '../theme/moyue_theme.dart';
import '../widgets/reader_font_selector.dart';

/// Opens M04 as a reactive bottom drawer that live-updates across theme,
/// paper, and Kindle-parity typography changes.
Future<void> showMobileTypographySheet(BuildContext context, AppState state) =>
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: Colors.transparent,
      barrierColor: const Color(0x66000000),
      builder: (context) => ListenableBuilder(
        listenable: state,
        builder: (context, _) => MobileTypographySheet(state: state),
      ),
    );

/// M04. Half-screen Kindle-parity typography drawer, paper samples, and live v3 <-> v2 theme switch.
class MobileTypographySheet extends StatefulWidget {
  const MobileTypographySheet({super.key, required this.state});

  final AppState state;

  @override
  State<MobileTypographySheet> createState() => _MobileTypographySheetState();
}

class _MobileTypographySheetState extends State<MobileTypographySheet> {
  static const _tabs = ['字体', '间距', '版式', '辅助'];
  int _tab = 0;

  AppState get state => widget.state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final maxHeight = MediaQuery.sizeOf(context).height * 0.78;
    final fg = t.editorial ? t.ink : t.onConsole;
    final mutedFg = t.editorial ? t.muted : t.onConsole.withValues(alpha: .68);
    final divider = t.editorial ? t.rule : const Color(0xff27272a);
    final radius = BorderRadius.vertical(
      top: Radius.circular(t.editorial ? 28 : 0),
    );

    final content = ConstrainedBox(
      constraints: BoxConstraints(maxHeight: maxHeight),
      child: Material(
        key: const Key('mobile-typography-sheet'),
        color: t.editorial ? const Color(0xf0f6f8fd) : t.console,
        shape: RoundedRectangleBorder(
          borderRadius: radius,
          side: BorderSide(color: divider),
        ),
        child: SafeArea(
          top: false,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(20, 12, 20, 0),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Center(
                      child: Container(
                        width: t.editorial ? 40 : 48,
                        height: t.editorial ? 4 : 2,
                        decoration: BoxDecoration(
                          color: divider,
                          borderRadius: BorderRadius.circular(
                            t.editorial ? 999 : 0,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: [
                        Text(
                          '排版与外观',
                          style: TextStyle(
                            color: fg,
                            fontSize: 18,
                            fontWeight: FontWeight.w800,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Text(
                          t.editorial ? 'v2 EDITORIAL' : 'v3 CONSOLE',
                          style: t.mono.copyWith(color: t.accent, fontSize: 10),
                        ),
                        const Spacer(),
                        IconButton(
                          key: const Key('mobile-typography-close'),
                          tooltip: '关闭排版抽屉',
                          color: fg,
                          onPressed: () => Navigator.of(context).pop(),
                          icon: const Icon(Icons.close, size: 20),
                        ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    _tabBar(t, fg, mutedFg, divider),
                    Divider(color: divider, height: 1),
                  ],
                ),
              ),
              Flexible(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.fromLTRB(20, 14, 20, 20),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      switch (_tab) {
                        0 => _buildFontTab(t, fg, mutedFg, divider),
                        1 => _buildSpacingTab(context, t, fg, mutedFg),
                        2 => _buildLayoutTab(t, fg, mutedFg, divider),
                        _ => _buildAssistTab(t, fg, mutedFg, divider),
                      },
                      const SizedBox(height: MoyueSpace.md),
                      Divider(color: divider, height: 1),
                      const SizedBox(height: MoyueSpace.md),
                      Text(
                        '阅读纸色',
                        style: t.mono.copyWith(color: mutedFg, fontSize: 10),
                      ),
                      const SizedBox(height: 10),
                      Row(
                        children: [
                          for (final (index, paper)
                              in ReaderPaper.values
                                  .where((paper) => paper != ReaderPaper.oled)
                                  .indexed) ...[
                            if (index > 0) const SizedBox(width: 8),
                            Expanded(child: _paperSwatch(t, paper, divider)),
                          ],
                        ],
                      ),
                      const SizedBox(height: MoyueSpace.md),
                      Text(
                        '视觉主题',
                        style: t.mono.copyWith(color: mutedFg, fontSize: 10),
                      ),
                      const SizedBox(height: 8),
                      Row(
                        children: [
                          Expanded(
                            child: _themeOption(
                              t: t,
                              style: MoyueThemeStyle.avantGarde,
                              label: 'v3 前卫曜石',
                              subtitle: '石膏 · 曜石 · 信号橙',
                              keyName: 'mobile-theme-v3',
                              fg: fg,
                              mutedFg: mutedFg,
                              divider: divider,
                            ),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            child: _themeOption(
                              t: t,
                              style: MoyueThemeStyle.editorial,
                              label: 'v2 流光时尚',
                              subtitle: '悬浮玻璃 · 电光钴蓝',
                              keyName: 'mobile-theme-v2',
                              fg: fg,
                              mutedFg: mutedFg,
                              divider: divider,
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );

    if (!t.editorial) return content;
    return ClipRRect(
      borderRadius: radius,
      child: BackdropFilter(
        filter: ImageFilter.blur(sigmaX: 20, sigmaY: 20),
        child: content,
      ),
    );
  }

  Widget _tabBar(MoyueThemeTokens t, Color fg, Color mutedFg, Color divider) =>
      Row(
        children: [
          for (var i = 0; i < _tabs.length; i++)
            Expanded(
              child: Semantics(
                button: true,
                selected: _tab == i,
                child: InkWell(
                  key: ValueKey('mobile-typeset-tab-$i'),
                  onTap: () => setState(() => _tab = i),
                  child: Container(
                    padding: const EdgeInsets.symmetric(vertical: 10),
                    decoration: BoxDecoration(
                      border: Border(
                        bottom: BorderSide(
                          color: _tab == i ? t.accent : Colors.transparent,
                          width: 2.5,
                        ),
                      ),
                    ),
                    child: Text(
                      _tabs[i],
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        color: _tab == i ? fg : mutedFg,
                        fontSize: 14,
                        fontWeight: _tab == i
                            ? FontWeight.w700
                            : FontWeight.w500,
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ],
      );

  Widget _buildFontTab(
    MoyueThemeTokens t,
    Color fg,
    Color mutedFg,
    Color divider,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      ReaderFontSelector(
        state: state,
        foreground: fg,
        surface: t.editorial ? const Color(0xfff6f8fd) : t.console,
      ),
      const SizedBox(height: 12),
      _fontSizeStepper(t, fg, divider),
      const SizedBox(height: 12),
      _fontWeightControls(t, fg, mutedFg, divider),
      const SizedBox(height: 8),
      _switchRow(
        switchKey: const Key('mobile-embedded-fonts'),
        t: t,
        label: '书内字体',
        subtitle: state.fineTypesetting && state.embeddedFonts
            ? '已使用书内字体，关闭可自定义'
            : '优先使用电子书内嵌字体',
        value: state.embeddedFonts,
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setEmbeddedFonts,
      ),
      _switchRow(
        switchKey: const Key('mobile-force-bw'),
        t: t,
        label: '黑白强化',
        subtitle: '纯黑文字描边抗锯齿，适合墨水屏与高对比阅读',
        value: state.forceBwText,
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setForceBwText,
      ),
    ],
  );

  Widget _buildSpacingTab(
    BuildContext context,
    MoyueThemeTokens t,
    Color fg,
    Color mutedFg,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _vernierSlider(
        context: context,
        t: t,
        sliderKey: const Key('mobile-line-height-slider'),
        label: '行距',
        value: state.lineHeight,
        min: ReaderPrefs.minLineHeight,
        max: ReaderPrefs.maxLineHeight,
        divisions: 32,
        display: state.lineHeight.toStringAsFixed(2),
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setLineHeight,
      ),
      const SizedBox(height: MoyueSpace.sm),
      _vernierSlider(
        context: context,
        t: t,
        sliderKey: const Key('mobile-margin-slider'),
        label: '左右边距',
        value: state.margin,
        min: ReaderPrefs.minMargin,
        max: ReaderPrefs.maxMargin,
        divisions: 44,
        display: '${state.margin.round()} PX',
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setMargin,
      ),
      const SizedBox(height: MoyueSpace.sm),
      _vernierSlider(
        context: context,
        t: t,
        sliderKey: const Key('mobile-margin-vertical-slider'),
        label: '上下边距',
        value: state.marginVertical,
        min: ReaderPrefs.minMarginVertical,
        max: ReaderPrefs.maxMarginVertical,
        divisions: 44,
        display: '${state.marginVertical.round()} PX',
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setMarginVertical,
      ),
      const SizedBox(height: MoyueSpace.sm),
      _vernierSlider(
        context: context,
        t: t,
        sliderKey: const Key('mobile-indent-slider'),
        label: '首行缩进',
        value: state.firstLineIndentEm,
        min: ReaderPrefs.minFirstLineIndentEm,
        max: ReaderPrefs.maxFirstLineIndentEm,
        divisions: 8,
        display: '${state.firstLineIndentEm.toStringAsFixed(1)} em',
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setFirstLineIndentEm,
      ),
      const SizedBox(height: MoyueSpace.sm),
      _vernierSlider(
        context: context,
        t: t,
        sliderKey: const Key('mobile-paragraph-spacing-slider'),
        label: '段间距',
        value: state.paragraphSpacingEm,
        min: ReaderPrefs.minParagraphSpacingEm,
        max: ReaderPrefs.maxParagraphSpacingEm,
        divisions: 20,
        display: '${state.paragraphSpacingEm.toStringAsFixed(1)} em',
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setParagraphSpacingEm,
      ),
      const SizedBox(height: MoyueSpace.sm),
      _vernierSlider(
        context: context,
        t: t,
        sliderKey: const Key('mobile-letter-spacing-slider'),
        label: '字距',
        value: state.letterSpacingEm,
        min: ReaderPrefs.minLetterSpacingEm,
        max: ReaderPrefs.maxLetterSpacingEm,
        divisions: 12,
        display: _formatLetterSpacing(state.letterSpacingEm),
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setLetterSpacingEm,
      ),
    ],
  );

  Widget _buildLayoutTab(
    MoyueThemeTokens t,
    Color fg,
    Color mutedFg,
    Color divider,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _switchRow(
        switchKey: const Key('mobile-fine-typesetting'),
        t: t,
        label: '多看精排',
        subtitle: '开启多格式精细排版与标点对齐',
        value: state.fineTypesetting,
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setFineTypesetting,
      ),
      _switchRow(
        switchKey: const Key('mobile-embedded-styles'),
        t: t,
        label: '书内样式',
        subtitle: '保留书籍自带 CSS 段落与标题样式',
        value: state.embeddedStyles,
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setEmbeddedStyles,
      ),
      _switchRow(
        switchKey: const Key('mobile-punctuation-trim'),
        t: t,
        label: '标点挤压',
        subtitle: '自动压缩连续中文标点间距并优化行尾避头尾',
        value: state.punctuationTrim,
        fg: fg,
        mutedFg: mutedFg,
        onChanged: state.setPunctuationTrim,
      ),
      const SizedBox(height: 10),
      _segmentedRow<bool>(
        t: t,
        label: '排版方向',
        fg: fg,
        divider: divider,
        options: [
          (value: false, label: '横排', key: 'mobile-writing-horizontal'),
          (value: true, label: '竖排', key: 'mobile-writing-vertical'),
        ],
        selected: state.vertical,
        onSelected: state.setVertical,
      ),
      const SizedBox(height: 10),
      _segmentedRow<ReaderScriptConversion>(
        t: t,
        label: '简繁转换',
        fg: fg,
        divider: divider,
        options: [
          for (final mode in ReaderScriptConversion.values)
            (value: mode, label: mode.label, key: 'mobile-script-${mode.name}'),
        ],
        selected: state.scriptConversion,
        onSelected: state.setScriptConversion,
      ),
      const SizedBox(height: 12),
      Text(
        '翻页动画',
        style: TextStyle(color: fg, fontSize: 13, fontWeight: FontWeight.w600),
      ),
      const SizedBox(height: 8),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final mode in PageTurnAnimation.values)
            _pillButton(
              t: t,
              buttonKey: ValueKey('mobile-page-turn-${mode.name}'),
              label: mode.label,
              active: state.pageTurnAnimation == mode,
              fg: fg,
              divider: divider,
              onTap: () => state.setPageTurnAnimation(mode),
            ),
        ],
      ),
    ],
  );

  Widget _buildAssistTab(
    MoyueThemeTokens t,
    Color fg,
    Color mutedFg,
    Color divider,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _segmentedRow<ReaderUnderlineStyle>(
        t: t,
        label: '文字下划线',
        fg: fg,
        divider: divider,
        options: [
          for (final style in ReaderUnderlineStyle.values)
            (
              value: style,
              label: style.label,
              key: 'mobile-underline-${style.name}',
            ),
        ],
        selected: state.underlineStyle,
        onSelected: state.setUnderlineStyle,
      ),
      const SizedBox(height: 10),
      _segmentedRow<ReaderUnderlineScope>(
        t: t,
        label: '划线范围',
        fg: fg,
        divider: divider,
        options: [
          for (final scope in ReaderUnderlineScope.values)
            (
              value: scope,
              label: scope.label,
              key: 'mobile-underline-scope-${scope.name}',
            ),
        ],
        selected: state.underlineScope,
        onSelected: state.setUnderlineScope,
      ),
      const SizedBox(height: 10),
      Text(
        '开启行底划线后可为正文每行绘制基线导读，便于长篇阅读与专注跟读。',
        style: TextStyle(color: mutedFg, fontSize: 12, height: 1.5),
      ),
    ],
  );

  Widget _fontSizeStepper(MoyueThemeTokens t, Color fg, Color divider) => Row(
    children: [
      Text(
        '字号',
        style: TextStyle(color: fg, fontWeight: FontWeight.w600),
      ),
      const Spacer(),
      Container(
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
          border: Border.all(color: divider),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            IconButton(
              key: const Key('mobile-font-decrease'),
              tooltip: '减小字号',
              color: fg,
              constraints: const BoxConstraints(minWidth: 44, minHeight: 40),
              onPressed: state.fontSize <= ReaderPrefs.minFontSize
                  ? null
                  : () => state.setFontSize(state.fontSize - 1),
              icon: const Icon(Icons.remove, size: 18),
            ),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 14),
              decoration: BoxDecoration(
                border: Border.symmetric(vertical: BorderSide(color: divider)),
              ),
              child: Text(
                '${state.fontSize.round()} PX',
                key: const Key('mobile-font-readout'),
                style: t.mono.copyWith(color: t.accent, fontSize: 12),
              ),
            ),
            IconButton(
              key: const Key('mobile-font-increase'),
              tooltip: '增大字号',
              color: fg,
              constraints: const BoxConstraints(minWidth: 44, minHeight: 40),
              onPressed: state.fontSize >= ReaderPrefs.maxFontSize
                  ? null
                  : () => state.setFontSize(state.fontSize + 1),
              icon: const Icon(Icons.add, size: 18),
            ),
          ],
        ),
      ),
    ],
  );

  Widget _fontWeightControls(
    MoyueThemeTokens t,
    Color fg,
    Color mutedFg,
    Color divider,
  ) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Row(
        children: [
          Text(
            '字重',
            style: TextStyle(color: fg, fontWeight: FontWeight.w600),
          ),
          const SizedBox(width: 8),
          Text(
            '${state.fontWeight}',
            key: const Key('mobile-weight-readout'),
            style: t.mono.copyWith(color: t.accent, fontSize: 12),
          ),
          const Spacer(),
          for (final preset in const [
            (weight: 300, label: '细'),
            (weight: 400, label: '常规'),
            (weight: 600, label: '粗'),
          ]) ...[
            _pillButton(
              t: t,
              buttonKey: ValueKey('mobile-weight-${preset.weight}'),
              label: preset.label,
              active: state.fontWeight == preset.weight,
              fg: fg,
              divider: divider,
              onTap: () => state.setFontWeight(preset.weight),
            ),
            const SizedBox(width: 6),
          ],
        ],
      ),
      const SizedBox(height: 8),
      Row(
        children: [
          Text('微调（±25）', style: TextStyle(color: mutedFg, fontSize: 12)),
          const Spacer(),
          _pillButton(
            t: t,
            buttonKey: const Key('mobile-weight-decrease'),
            label: '-25',
            active: false,
            fg: state.fontWeight <= ReaderPrefs.minFontWeight ? mutedFg : fg,
            divider: divider,
            onTap: state.fontWeight <= ReaderPrefs.minFontWeight
                ? null
                : () => state.setFontWeight(state.fontWeight - 25),
          ),
          const SizedBox(width: 8),
          _pillButton(
            t: t,
            buttonKey: const Key('mobile-weight-increase'),
            label: '+25',
            active: false,
            fg: state.fontWeight >= ReaderPrefs.maxFontWeight ? mutedFg : fg,
            divider: divider,
            onTap: state.fontWeight >= ReaderPrefs.maxFontWeight
                ? null
                : () => state.setFontWeight(state.fontWeight + 25),
          ),
        ],
      ),
    ],
  );

  Widget _switchRow({
    required Key switchKey,
    required MoyueThemeTokens t,
    required String label,
    required String subtitle,
    required bool value,
    required Color fg,
    required Color mutedFg,
    required ValueChanged<bool> onChanged,
  }) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                label,
                style: TextStyle(
                  color: fg,
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                ),
              ),
              Text(
                subtitle,
                style: TextStyle(color: mutedFg, fontSize: 11, height: 1.35),
              ),
            ],
          ),
        ),
        const SizedBox(width: 8),
        Switch.adaptive(
          key: switchKey,
          value: value,
          activeTrackColor: t.accent,
          onChanged: onChanged,
        ),
      ],
    ),
  );

  Widget _segmentedRow<T>({
    required MoyueThemeTokens t,
    required String label,
    required Color fg,
    required Color divider,
    required List<({T value, String label, String key})> options,
    required T selected,
    required ValueChanged<T> onSelected,
  }) => Row(
    children: [
      SizedBox(
        width: 76,
        child: Text(
          label,
          style: TextStyle(
            color: fg,
            fontSize: 13,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
      Expanded(
        child: Row(
          children: [
            for (var i = 0; i < options.length; i++) ...[
              if (i > 0) const SizedBox(width: 6),
              Expanded(
                child: _pillButton(
                  t: t,
                  buttonKey: ValueKey(options[i].key),
                  label: options[i].label,
                  active: selected == options[i].value,
                  fg: fg,
                  divider: divider,
                  onTap: () => onSelected(options[i].value),
                ),
              ),
            ],
          ],
        ),
      ),
    ],
  );

  Widget _pillButton({
    required MoyueThemeTokens t,
    required Key buttonKey,
    required String label,
    required bool active,
    required Color fg,
    required Color divider,
    required VoidCallback? onTap,
  }) => Semantics(
    button: true,
    selected: active,
    child: InkWell(
      key: buttonKey,
      onTap: onTap,
      borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: active
              ? t.accent.withValues(alpha: t.editorial ? 0.14 : 0.18)
              : Colors.transparent,
          borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
          border: Border.all(
            color: active ? t.accent : divider,
            width: active ? 1.5 : 1,
          ),
        ),
        child: Text(
          label,
          textAlign: TextAlign.center,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            color: active ? (t.editorial ? t.accent : fg) : fg,
            fontSize: 12,
            fontWeight: active ? FontWeight.w700 : FontWeight.w500,
          ),
        ),
      ),
    ),
  );

  Widget _themeOption({
    required MoyueThemeTokens t,
    required MoyueThemeStyle style,
    required String label,
    required String subtitle,
    required String keyName,
    required Color fg,
    required Color mutedFg,
    required Color divider,
  }) {
    final active = state.themeStyle == style;
    return Semantics(
      button: true,
      selected: active,
      child: InkWell(
        key: ValueKey(keyName),
        onTap: () => state.setThemeStyle(style),
        borderRadius: BorderRadius.circular(t.editorial ? 14 : 0),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          decoration: BoxDecoration(
            color: active
                ? t.accent.withValues(alpha: t.editorial ? 0.12 : 0.16)
                : Colors.transparent,
            borderRadius: BorderRadius.circular(t.editorial ? 14 : 0),
            border: Border.all(
              color: active ? t.accent : divider,
              width: active ? 1.5 : 1,
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: active ? (t.editorial ? t.accent : fg) : fg,
                        fontSize: 13,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                  if (active) Icon(Icons.check, size: 15, color: t.accent),
                ],
              ),
              const SizedBox(height: 3),
              Text(
                subtitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: mutedFg, fontSize: 10),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _vernierSlider({
    required BuildContext context,
    required MoyueThemeTokens t,
    required Key sliderKey,
    required String label,
    required double value,
    required double min,
    required double max,
    required int divisions,
    required String display,
    required Color fg,
    required Color mutedFg,
    required ValueChanged<double> onChanged,
  }) => Row(
    children: [
      SizedBox(
        width: 68,
        child: Text(
          label,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            color: fg,
            fontSize: 13,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
      Expanded(
        child: SizedBox(
          height: 36,
          child: Stack(
            alignment: Alignment.center,
            children: [
              if (!t.editorial)
                Positioned.fill(
                  left: 14,
                  right: 14,
                  child: CustomPaint(
                    painter: _VernierScalePainter(
                      tickColor: mutedFg.withValues(alpha: .42),
                    ),
                  ),
                ),
              SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  activeTrackColor: t.accent,
                  inactiveTrackColor: t.editorial
                      ? t.rule
                      : mutedFg.withValues(alpha: .28),
                  thumbColor: t.accent,
                  trackHeight: t.editorial ? 4 : 2,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 7,
                  ),
                ),
                child: Semantics(
                  label: label,
                  child: Slider(
                    key: sliderKey,
                    min: min,
                    max: max,
                    divisions: divisions,
                    value: value.clamp(min, max),
                    onChanged: onChanged,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
      SizedBox(
        width: 62,
        child: Text(
          display,
          maxLines: 1,
          textAlign: TextAlign.right,
          style: t.mono.copyWith(color: fg, fontSize: 11, letterSpacing: 0),
        ),
      ),
    ],
  );

  Widget _paperSwatch(MoyueThemeTokens t, ReaderPaper paper, Color divider) {
    final active = state.paper == paper;
    return Semantics(
      button: true,
      selected: active,
      label: paper.label,
      child: InkWell(
        key: ValueKey('mobile-paper-${paper.name}'),
        onTap: () => state.setPaper(paper),
        borderRadius: BorderRadius.circular(t.editorial ? 14 : 0),
        child: Container(
          padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 6),
          decoration: BoxDecoration(
            color: paper.surface,
            borderRadius: BorderRadius.circular(t.editorial ? 14 : 0),
            border: Border.all(
              color: active ? t.accent : divider,
              width: active ? 2 : 1,
            ),
          ),
          child: Column(
            children: [
              Text(
                '墨',
                style: readingTypeface.copyWith(
                  color: paper.ink,
                  fontSize: 16,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 4),
              Text(
                paper.label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: paper.ink,
                  fontSize: 11,
                  fontWeight: active ? FontWeight.w700 : FontWeight.w500,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

String _formatLetterSpacing(double value) {
  final rounded = (value * 100).round() / 100;
  final prefix = rounded > 0.001 ? '+' : '';
  return '$prefix${rounded.toStringAsFixed(2)}em';
}

class _VernierScalePainter extends CustomPainter {
  const _VernierScalePainter({required this.tickColor});

  final Color tickColor;

  @override
  void paint(Canvas canvas, Size size) {
    final count = math.max(10, (size.width / 10).floor());
    final paint = Paint()..color = tickColor;
    for (var i = 0; i <= count; i++) {
      final x = size.width * i / count;
      final h = i % 5 == 0 ? 9.0 : 4.5;
      canvas.drawLine(
        Offset(x, size.height - 2 - h),
        Offset(x, size.height - 2),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _VernierScalePainter old) =>
      old.tickColor != tickColor;
}
