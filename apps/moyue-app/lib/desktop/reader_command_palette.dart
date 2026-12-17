import 'package:material_ui/material_ui.dart';

/// A reader command shared by keyboard shortcuts and the searchable menu.
typedef ReaderCommand = ({
  String label,
  String shortcut,
  String keywords,
  VoidCallback action,
});

class ReaderCommandPalette extends StatefulWidget {
  const ReaderCommandPalette({super.key, required this.commands});

  final List<ReaderCommand> commands;

  @override
  State<ReaderCommandPalette> createState() => _ReaderCommandPaletteState();
}

class _ReaderCommandPaletteState extends State<ReaderCommandPalette> {
  String _query = '';

  Iterable<ReaderCommand> _matchingCommands(String query) {
    final terms = query.trim().toLowerCase().split(RegExp(r'\s+'));
    return widget.commands.where((command) {
      final haystack =
          '${command.label} ${command.shortcut} ${command.keywords}'
              .toLowerCase();
      return terms.every(haystack.contains);
    });
  }

  @override
  Widget build(BuildContext context) {
    final matches = _matchingCommands(_query);
    return Dialog(
      child: SizedBox(
        width: 460,
        height: 370,
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.all(12),
              child: TextField(
                key: const Key('reader-command-query'),
                autofocus: true,
                decoration: const InputDecoration(
                  prefixIcon: Icon(Icons.search),
                  hintText: '搜索阅读命令',
                ),
                onChanged: (value) => setState(() => _query = value.trim()),
                onSubmitted: (value) {
                  final command = _matchingCommands(value).firstOrNull;
                  if (command != null) Navigator.pop(context, command);
                },
              ),
            ),
            const Divider(height: 1),
            Expanded(
              child: ListView(
                children: [
                  if (matches.isEmpty) const ListTile(title: Text('没有匹配的命令')),
                  for (final command in matches)
                    ListTile(
                      dense: true,
                      title: Text(command.label),
                      trailing: Text(command.shortcut),
                      onTap: () => Navigator.pop(context, command),
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
