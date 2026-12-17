import 'dart:ui';

import 'package:material_ui/material_ui.dart';

import '../core/reader_tools.dart';

import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/reader_notebook.dart';
import '../widgets/reader_ai_companion.dart';

/// D03. The panel retains tab and form state when hidden or restyled.
class ReaderAssist extends StatefulWidget {
  const ReaderAssist({super.key, required this.state});

  final AppState state;

  @override
  State<ReaderAssist> createState() => _ReaderAssistState();
}

class _ReaderAssistState extends State<ReaderAssist> {
  late final _note = TextEditingController(text: state.noteDraft);
  late final _translation = TextEditingController(text: state.translationDraft);

  final _word = TextEditingController();
  String? _definition;
  int _lookupGeneration = 0;

  AppState get state => widget.state;

  Future<void> _lookup() async {
    final word = _word.text.trim();
    if (word.isEmpty) return;
    final generation = ++_lookupGeneration;
    setState(() => _definition = null);
    final definition = await lookupReaderWord(word);
    if (mounted && generation == _lookupGeneration) {
      setState(() => _definition = definition);
    }
  }

  @override
  void dispose() {
    _word.dispose();
    _note.dispose();
    _translation.dispose();
    super.dispose();
  }

  Future<void> _addNote() async {
    final input = _note.text;
    if (input.trim().isEmpty) return;
    await state.addNote(input);
    if (mounted && _note.text == input && state.noteDraft.isEmpty) {
      _note.clear();
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final scheme = Theme.of(context).colorScheme.copyWith(
      onSurface: t.onConsole,
      onSurfaceVariant: t.onConsole,
      secondaryContainer: t.accent,
      onSecondaryContainer: t.editorial ? Colors.white : t.ink,
    );
    final radius = BorderRadius.circular(t.editorial ? 24 : 0);
    final panel = Theme(
      data: Theme.of(context).copyWith(colorScheme: scheme),
      child: Material(
        color: t.editorial ? const Color(0xeef0f3fb) : t.console,
        shape: RoundedRectangleBorder(
          side: BorderSide(
            color: t.editorial ? t.rule : const Color(0xff363639),
          ),
          borderRadius: radius,
        ),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 10, 14, 16),
          child: Column(
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      '阅读辅助',
                      style: TextStyle(
                        color: t.onConsole,
                        fontSize: 19,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                  IconButton(
                    key: const Key('reader-assist-pin'),
                    color: t.onConsole,
                    isSelected: state.assistPinned,
                    tooltip: state.assistPinned ? '取消固定阅读辅助' : '固定阅读辅助',
                    onPressed: state.toggleAssistPinned,
                    icon: const Icon(Icons.push_pin_outlined),
                    selectedIcon: const Icon(Icons.push_pin),
                  ),
                  IconButton(
                    color: t.onConsole,
                    tooltip: '关闭阅读辅助',
                    onPressed: () => state.setAssistOpen(false),
                    icon: const Icon(Icons.close),
                  ),
                ],
              ),
              SizedBox(
                width: double.infinity,
                child: SegmentedButton<int>(
                  key: const Key('assist-tabs'),
                  showSelectedIcon: false,
                  style: const ButtonStyle(
                    padding: WidgetStatePropertyAll(
                      EdgeInsets.symmetric(horizontal: 3),
                    ),
                    minimumSize: WidgetStatePropertyAll(Size(0, 40)),
                  ),
                  segments: const [
                    ButtonSegment(value: 0, label: Text('词典')),
                    ButtonSegment(value: 1, label: Text('笔记')),
                    ButtonSegment(value: 2, label: Text('AI 翻译')),
                    ButtonSegment(
                      value: 3,
                      label: Text('AI 伴读', key: Key('desktop-ai-tab')),
                    ),
                  ],
                  selected: {state.assistTab},
                  onSelectionChanged: (tabs) => state.setAssistTab(tabs.single),
                ),
              ),
              const SizedBox(height: 14),
              Expanded(
                child: IndexedStack(
                  index: state.assistTab,
                  children: [
                    for (final (index, tab) in [
                      _dictionary(t),
                      _notes(t),
                      _translate(t),
                      ReaderAiCompanion(
                        state: state,
                        source: state.assistSelection,
                      ),
                    ].indexed)
                      ExcludeFocus(
                        excluding: index != state.assistTab,
                        child: tab,
                      ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
    if (!t.editorial) return panel;
    return ClipRRect(
      borderRadius: radius,
      child: BackdropFilter(
        filter: ImageFilter.blur(sigmaX: 18, sigmaY: 18),
        child: panel,
      ),
    );
  }

  Widget _dictionary(MoyueThemeTokens t) => ListView(
    children: [
      TextField(
        controller: _word,
        maxLength: 120,
        style: TextStyle(color: t.onConsole),
        decoration: const InputDecoration(labelText: '查找词语'),
        onSubmitted: (_) => _lookup(),
      ),
      Align(
        alignment: Alignment.centerLeft,
        child: FilledButton.tonal(
          onPressed: _lookup,
          child: const Text('查询词典'),
        ),
      ),
      if (_definition case final String definition)
        Padding(
          padding: const EdgeInsets.only(top: 16),
          child: SelectableText(
            definition,
            style: TextStyle(color: t.onConsole),
          ),
        ),
    ],
  );

  Widget _notes(MoyueThemeTokens t) => ReaderNotebook(
    state: state,
    foreground: t.onConsole,
    allowFileSave: true,
    allowDelete: true,
    onJump: state.goToAnchor,
    prefix: [
      TextField(
        key: const Key('note-field'),
        controller: _note,
        onChanged: state.setNoteDraft,
        minLines: 2,
        maxLines: 4,
        style: TextStyle(color: t.onConsole),
        decoration: const InputDecoration(labelText: '当前页批注'),
      ),
      const SizedBox(height: 8),
      Align(
        alignment: Alignment.centerLeft,
        child: FilledButton(
          key: const Key('add-note'),
          onPressed: state.busy ? null : _addNote,
          child: const Text('保存批注'),
        ),
      ),
      const SizedBox(height: 12),
    ],
  );

  Widget _translate(MoyueThemeTokens t) => ListView(
    children: [
      TextField(
        key: const Key('translation-field'),
        controller: _translation,
        onChanged: state.setTranslationDraft,
        style: TextStyle(color: t.onConsole),
        minLines: 3,
        maxLines: 5,
        decoration: InputDecoration(
          labelText: '原文',
          hintText: state.isDemo ? 'The boundary of light' : '输入或粘贴要翻译的文字',
        ),
      ),
      const SizedBox(height: 8),
      Align(
        alignment: Alignment.centerLeft,
        child: FilledButton(
          onPressed: state.translate,
          child: const Text('翻译'),
        ),
      ),
      if (state.translationResult.isNotEmpty)
        Padding(
          padding: const EdgeInsets.only(top: 16),
          child: SelectableText(
            state.translationResult,
            style: readingTypeface.copyWith(color: t.onConsole),
          ),
        ),
    ],
  );
}
