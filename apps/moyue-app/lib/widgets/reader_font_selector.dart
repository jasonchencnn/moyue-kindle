import 'dart:async';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';

const _fontTypes = XTypeGroup(
  label: 'TTF / OTF / TTC',
  extensions: ['ttf', 'otf', 'ttc'],
  uniformTypeIdentifiers: [
    'public.font',
    'public.truetype-ttf-font',
    'public.opentype-font',
  ],
  mimeTypes: [
    'font/ttf',
    'font/otf',
    'font/collection',
    'application/font-sfnt',
    'application/x-font-ttf',
    'application/x-font-otf',
    'application/octet-stream',
  ],
);

/// Chinese-friendly labels for common English font package and family names.
///
/// Keys are lowercase, with underscores, hyphens and whitespace folded to one
/// space. The dropdown keeps the raw family as its value; only the label uses
/// the Chinese name, so switching or persisting a font never depends on it.
const Map<String, String> _chineseFontNames = {
  'source han sans': '思源黑体',
  'source han sans cn': '思源黑体',
  'source han sans sc': '思源黑体',
  'source han sans tw': '思源黑体（繁体）',
  'source han sans hk': '思源黑体（繁体）',
  'source han serif': '思源宋体',
  'source han serif cn': '思源宋体',
  'source han serif sc': '思源宋体',
  'source han serif tw': '思源宋体（繁体）',
  'source han serif hk': '思源宋体（繁体）',
  'source han mono': '思源等宽',
  'noto sans cjk sc': '思源黑体',
  'noto sans cjk tc': '思源黑体（繁体）',
  'noto sans cjk hk': '思源黑体（繁体）',
  'noto serif cjk sc': '思源宋体',
  'noto serif cjk tc': '思源宋体（繁体）',
  'noto serif cjk hk': '思源宋体（繁体）',
  'noto sans sc': '思源黑体',
  'noto sans tc': '思源黑体（繁体）',
  'noto sans hk': '思源黑体（繁体）',
  'noto serif sc': '思源宋体',
  'noto serif tc': '思源宋体（繁体）',
  'noto serif hk': '思源宋体（繁体）',
  'lxgw marker gothic': '霞鹜漫黑',
  'lxgw wenkai': '霞鹜文楷',
  'wenkai': '霞鹜文楷',
  'zhuque fangsong': '朱雀仿宋',
  'kinghwa oldsong': '京华老宋体',
  'sarasa gothic sc': '更纱黑体',
  'sarasa gothic tc': '更纱黑体（繁体）',
  'sarasa gothic': '更纱黑体',
  'smiley sans': '得意黑',
  'wenquanyi zen hei': '文泉驿正黑',
  'wenquanyi micro hei': '文泉驿微米黑',
  'alibaba puhuiti': '阿里巴巴普惠体',
  'alibaba sans': '阿里巴巴普惠体',
  'misans': '小米兰亭',
  'harmonyos sans sc': '鸿蒙黑体',
  'harmonyos sans tc': '鸿蒙黑体（繁体）',
  'harmonyos sans': '鸿蒙黑体',
  'fzshusong': '方正书宋',
  'fzssjw': '方正书宋',
  'fangzhengshusong': '方正书宋',
  'fzfangsong': '方正仿宋',
  'fzfsjw': '方正仿宋',
  'fangzhengfangsong': '方正仿宋',
  'fzkaiti': '方正楷体',
  'fzkai': '方正楷体',
  'fzktjw': '方正楷体',
  'fangzhengkaiti': '方正楷体',
  'fzhei': '方正黑体',
  'fzhtjw': '方正黑体',
  'fangzhengheiti': '方正黑体',
  'fzsong': '方正宋体',
  'fzyasong': '方正雅宋',
  'fzxiaobiaosong': '方正小标宋',
  'fzxbs': '方正小标宋',
  'fzxbsjw': '方正小标宋',
  'fzlanting': '方正兰亭黑',
  'fzlt': '方正兰亭黑',
  'fzsongke': '方正宋刻本秀楷',
  'fzskbxk': '方正宋刻本秀楷',
  'hyqihei': '汉仪旗黑',
  'pingfang sc': '苹方',
  'pingfang tc': '苹方（繁体）',
  'pingfang': '苹方',
  'stsong': '华文宋体',
  'stkaiti': '华文楷体',
  'stfangsong': '华文仿宋',
  'stheiti': '华文黑体',
  'stzhongsong': '华文中宋',
  'stxihei': '华文细黑',
  'stxinwei': '华文新魏',
  'stxingkai': '华文行楷',
  'stliti': '华文隶书',
  'nsimsun': '新宋体',
  'simsun': '宋体',
  'simsunb': '宋体',
  'simhei': '黑体',
  'simkai': '楷体',
  'simfang': '仿宋',
  'kaiti': '楷体',
  'fangsong': '仿宋',
  'songti': '宋体',
  'heiti': '黑体',
  'youyuan': '幼圆',
  'lishu': '隶书',
  'microsoft yahei': '微软雅黑',
  'microsoft yahei ui': '微软雅黑',
  'msyh': '微软雅黑',
  'microsoft jhenghei': '微软正黑体',
  'microsoft jhenghei ui': '微软正黑体',
  'msjh': '微软正黑体',
  'dengxian': '等线',
};

String _normalizeFontFamily(String family) =>
    family.toLowerCase().replaceAll(RegExp(r'[_\-\s]+'), ' ').trim();

/// The label shown in the font dropdown for [family].
///
/// A known English package name becomes its standard Chinese name; an unknown
/// name falls back to a tidied form (separators become spaces), so the list
/// never shows an unreadable `Some_Font-Lite` while the value keeps the raw
/// family name the native engine expects.
String friendlyFontFamilyName(String family) {
  final normalized = _normalizeFontFamily(family);
  if (normalized.isNotEmpty) {
    String? best;
    var bestLength = 0;
    for (final entry in _chineseFontNames.entries) {
      final key = entry.key;
      final matches = normalized == key || normalized.startsWith('$key ');
      if (matches && key.length > bestLength) {
        best = entry.value;
        bestLength = key.length;
      }
    }
    if (best != null) return best;
  }
  final pretty = family
      .replaceAll(RegExp(r'[_\-]+'), ' ')
      .replaceAll(RegExp(r'\s+'), ' ')
      .trim();
  return pretty.isEmpty ? family : pretty;
}

/// Selects a body font or imports a custom face through the native SDK.
class ReaderFontSelector extends StatefulWidget {
  const ReaderFontSelector({
    super.key,
    required this.state,
    required this.foreground,
    required this.surface,
  });

  final AppState state;
  final Color foreground;
  final Color surface;

  @override
  State<ReaderFontSelector> createState() => _ReaderFontSelectorState();
}

class _ReaderFontSelectorState extends State<ReaderFontSelector> {
  bool _picking = false;
  String? _feedback;

  Future<void> _pickFont() async {
    setState(() {
      _picking = true;
      _feedback = null;
    });
    try {
      final file = await openFile(acceptedTypeGroups: [_fontTypes]);
      if (file == null || !mounted) return;
      _feedback = await widget.state.importFont(file.path) ?? '字体已导入，可在列表中选择';
    } catch (_) {
      _feedback = '无法打开字体文件';
    } finally {
      if (mounted) setState(() => _picking = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final state = widget.state;
    final color = widget.foreground;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          '字体',
          style: TextStyle(color: color, fontWeight: FontWeight.w600),
        ),
        Row(
          children: [
            Expanded(
              child: Semantics(
                label: '选择正文字体',
                child: DropdownButton<String>(
                  key: const Key('reader-font-selector'),
                  isExpanded: true,
                  value: state.fontFace ?? '',
                  dropdownColor: widget.surface,
                  iconEnabledColor: color,
                  style: TextStyle(color: color, fontSize: 14),
                  items: [
                    const DropdownMenuItem(value: '', child: Text('系统默认')),
                    for (final family in state.fontFamilies)
                      DropdownMenuItem(
                        value: family,
                        child: Text(
                          friendlyFontFamilyName(family),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                  ],
                  onChanged: (value) {
                    if (value != null) {
                      unawaited(
                        state.setFontFace(value.isEmpty ? null : value),
                      );
                    }
                  },
                ),
              ),
            ),
            const SizedBox(width: 8),
            IconButton(
              key: const Key('reader-font-import'),
              color: color,
              tooltip: state.isDemo ? '导入字体需要原生引擎' : '导入字体（TTF / OTF / TTC）',
              onPressed: _picking || state.isDemo ? null : _pickFont,
              icon: const Icon(Icons.upload_file_outlined),
            ),
          ],
        ),
        if (_feedback case final message?)
          Semantics(
            liveRegion: true,
            child: Text(message, style: TextStyle(color: color)),
          ),
      ],
    );
  }
}
