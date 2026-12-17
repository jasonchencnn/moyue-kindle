import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';

/// Debounced search for the reader sidebar and mobile drawer.
class ReaderSearchPane extends StatefulWidget {
  const ReaderSearchPane({
    super.key,
    required this.state,
    required this.onResult,
    this.focusNode,
    this.secondary = false,
  });

  final AppState state;
  final ValueChanged<ReaderSearchResult> onResult;
  final FocusNode? focusNode;
  final bool secondary;

  @override
  State<ReaderSearchPane> createState() => _ReaderSearchPaneState();
}

class _ReaderSearchPaneState extends State<ReaderSearchPane> {
  Timer? _debounce;
  int _generation = 0;
  bool _searching = false;
  String _query = '';
  String? _searchError;
  List<ReaderSearchResult> _results = const [];

  void _search(String input) {
    _debounce?.cancel();
    final generation = ++_generation;
    setState(() {
      _query = input.trim();
      _searching = _query.isNotEmpty;
      _searchError = null;
      _results = const [];
    });
    if (_query.isEmpty) return;
    _debounce = Timer(const Duration(milliseconds: 180), () async {
      bool isCurrent() => mounted && generation == _generation;
      try {
        final results = await widget.state.searchReader(
          _query,
          isCurrent: isCurrent,
          secondary: widget.secondary,
        );
        if (isCurrent()) setState(() => _results = results);
      } catch (_) {
        if (isCurrent()) setState(() => _searchError = '搜索失败，请重试');
      } finally {
        if (isCurrent()) setState(() => _searching = false);
      }
    });
  }

  @override
  void dispose() {
    _debounce?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Padding(
        padding: const EdgeInsets.all(8),
        child: TextField(
          key: const Key('reader-search-field'),
          focusNode: widget.focusNode,
          decoration: InputDecoration(hintText: '搜索书内正文', isDense: true),
          onChanged: _search,
        ),
      ),
      if (_searching) const LinearProgressIndicator(minHeight: 2),
      Expanded(
        child: ListView(
          children: [
            if (_searchError case final String error)
              ListTile(title: Text(error)),
            if (_query.isNotEmpty &&
                !_searching &&
                _searchError == null &&
                _results.isEmpty)
              const ListTile(title: Text('未找到匹配内容')),
            for (final (index, result) in _results.indexed)
              ListTile(
                key: ValueKey(
                  'reader-search-result-${result.detail}-${result.anchor}-$index',
                ),
                dense: true,
                title: Text(
                  result.label,
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                ),
                subtitle: Text(result.detail),
                onTap: () => widget.onResult(result),
              ),
          ],
        ),
      ),
    ],
  );
}
