import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/tts_controller.dart';

/// Compact controls shared by the desktop float and the mobile sheet.
class ReaderTtsControls extends StatelessWidget {
  const ReaderTtsControls({
    super.key,
    required this.controller,
    required this.onClose,
    this.compact = false,
  });

  final TtsController controller;
  final VoidCallback onClose;
  final bool compact;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final preview =
          controller.sentence?.text ?? controller.error ?? '从本页开始朗读';
      final color = Theme.of(context).colorScheme;
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                controller.isSilent
                    ? Icons.volume_off_outlined
                    : Icons.graphic_eq,
                size: 17,
                color: color.primary,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  preview,
                  key: const Key('tts-sentence'),
                  maxLines: compact ? 1 : 3,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              IconButton(
                key: const Key('tts-close'),
                tooltip: '关闭朗读',
                visualDensity: VisualDensity.compact,
                onPressed: onClose,
                icon: const Icon(Icons.close, size: 18),
              ),
            ],
          ),
          if (controller.isSilent)
            Text(
              '静默预览 · 此平台未接入系统语音',
              style: Theme.of(context).textTheme.bodySmall,
            ),
          if (controller.position case final position? when !compact)
            Text('第 ${position.page + 1} 页 · 第 ${controller.index + 1} 句'),
          Wrap(
            spacing: compact ? 0 : 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              IconButton(
                key: const Key('tts-previous'),
                tooltip: '上一句',
                visualDensity: VisualDensity.compact,
                onPressed: controller.canPrevious ? controller.previous : null,
                icon: const Icon(Icons.skip_previous_outlined, size: 20),
              ),
              IconButton(
                key: const Key('tts-play'),
                tooltip: controller.playing ? '暂停朗读' : '播放朗读',
                visualDensity: VisualDensity.compact,
                onPressed: controller.toggle,
                icon: Icon(
                  controller.playing ? Icons.pause : Icons.play_arrow,
                  size: 22,
                ),
              ),
              IconButton(
                key: const Key('tts-next'),
                tooltip: '下一句',
                visualDensity: VisualDensity.compact,
                onPressed: controller.canNext ? controller.next : null,
                icon: const Icon(Icons.skip_next_outlined, size: 20),
              ),
              PopupMenuButton<double>(
                key: const Key('tts-rate'),
                tooltip: '朗读倍速',
                initialValue: controller.rate,
                onSelected: controller.setRate,
                itemBuilder: (_) => [
                  for (final rate in TtsController.rates)
                    PopupMenuItem(value: rate, child: Text('${rate}x')),
                ],
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7,
                    vertical: 10,
                  ),
                  child: Text('${controller.rate}x'),
                ),
              ),
              PopupMenuButton<String>(
                key: const Key('tts-voice'),
                tooltip: '系统声线',
                enabled: controller.voices.isNotEmpty,
                initialValue: controller.voiceId ?? '',
                onSelected: (id) =>
                    unawaited(controller.setVoice(id.isEmpty ? null : id)),
                itemBuilder: (_) => [
                  const PopupMenuItem(value: '', child: Text('系统默认')),
                  for (final voice in controller.voices)
                    PopupMenuItem(
                      value: voice.id,
                      child: Text('${voice.name} · ${voice.locale}'),
                    ),
                ],
                icon: const Icon(Icons.record_voice_over_outlined, size: 19),
              ),
              PopupMenuButton<TtsSleep>(
                key: const Key('tts-sleep'),
                tooltip: '睡眠定时 · ${controller.sleep.label}',
                initialValue: controller.sleep,
                onSelected: controller.setSleep,
                itemBuilder: (_) => [
                  for (final option in TtsSleep.values)
                    PopupMenuItem(value: option, child: Text(option.label)),
                ],
                icon: Icon(
                  Icons.bedtime_outlined,
                  color: controller.sleep == TtsSleep.off
                      ? null
                      : color.primary,
                  size: 19,
                ),
              ),
            ],
          ),
        ],
      );
    },
  );
}
