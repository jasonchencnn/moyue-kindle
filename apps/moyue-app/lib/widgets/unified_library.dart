import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';

/// The four shelf filters shared by the desktop and mobile libraries.
/// 墨阅云 is a first-class filter so the cloud shelf stays the primary library.
enum UnifiedLibraryFilter {
  all('全部'),
  cloud('墨阅云'),
  downloaded('已下载'),
  localOnly('仅本地');

  const UnifiedLibraryFilter(this.label);

  final String label;
}

/// Where a book lives relative to the unified 墨阅云 library.
enum UnifiedBookPlacement { synced, cloudOnly, localOnly }

const _cloudBoolKeys = <String>[
  'cloud',
  'in_cloud',
  'inCloud',
  'is_cloud',
  'isCloud',
  'synced',
  'cloud_synced',
  'cloudSynced',
  'remote',
  'has_cloud_copy',
  'hasCloudCopy',
];

const _cloudStatusKeys = <String>[
  'source',
  'origin',
  'storage',
  'sync_status',
  'syncStatus',
  'cloud_status',
  'cloudStatus',
];

const _cloudPresenceValues = <String>{
  'cloud',
  'cloud_only',
  'cloud-only',
  'remote',
  'both',
  'local+cloud',
  'local_cloud',
  'local_and_cloud',
  'synced',
  'moyue_cloud',
  'moyue-cloud',
  '已同步',
  '墨阅云',
  '云端',
  '云端同步',
};

const _localOnlyValues = <String>{
  'local',
  'local_only',
  'local-only',
  'unsynced',
  'not_synced',
  '仅本地',
  '本地',
  '未同步',
};

const _cloudIdOrTimeKeys = <String>[
  'cloud_id',
  'cloudId',
  'remote_id',
  'remoteId',
  'remote_key',
  'remoteKey',
  'object_key',
  'objectKey',
  'r2_key',
  'r2Key',
  'cloud_hash',
  'cloudHash',
  'file_key',
  'fileKey',
  'synced_at',
  'syncedAt',
  'synced_at_ms',
  'syncedAtMs',
  'uploaded_at',
  'uploadedAt',
  'cloud_updated_at',
  'cloudUpdatedAt',
];

const _cloudTags = <String>{
  'cloud',
  'synced',
  'moyue-cloud',
  'moyue_cloud',
  '墨阅云',
  '云端',
  '已同步',
};

/// Whether the book has a readable local file. Offline demo books use hash
/// parity because their demo records carry no `local_path`.
bool unifiedHasLocalCopy(AppState state, LibraryBook book) {
  if (!state.isDemo) return state.hasLocalBook(book);
  final path = book.localPath;
  if (path != null && path.trim().isNotEmpty) return true;
  if (book.hash.startsWith('demo-')) {
    final index = int.tryParse(book.hash.split('-').last) ?? 0;
    return index.isEven;
  }
  return false;
}

/// Whether 墨阅云 lists the book. Demo records may only advertise the cloud
/// copy through `metadata_json` or cloud tags, so those markers are honoured
/// before falling back to "no local file means cloud".
bool unifiedHasCloudCopy(AppState state, LibraryBook book) {
  if (!state.isDemo) return state.hasCloudBook(book);
  final hasLocal = book.localPath != null && book.localPath!.trim().isNotEmpty;
  final metadataSignal = _cloudSignalFromMetadata(book.metadataJson);
  if (metadataSignal != null) return metadataSignal;
  if (_hasCloudTag(book.tags)) return true;
  return !hasLocal;
}

UnifiedBookPlacement unifiedPlacement(AppState state, LibraryBook book) {
  final local = unifiedHasLocalCopy(state, book);
  final cloud = unifiedHasCloudCopy(state, book);
  if (local && cloud) return UnifiedBookPlacement.synced;
  if (cloud) return UnifiedBookPlacement.cloudOnly;
  return UnifiedBookPlacement.localOnly;
}

/// Short, explicit badge text for a book card.
String unifiedPlacementLabel(UnifiedBookPlacement placement) =>
    switch (placement) {
      UnifiedBookPlacement.synced => '已同步',
      UnifiedBookPlacement.cloudOnly => '仅云端',
      UnifiedBookPlacement.localOnly => '仅本地',
    };

bool unifiedMatchesFilter(
  UnifiedLibraryFilter filter,
  AppState state,
  LibraryBook book,
) => switch (filter) {
  UnifiedLibraryFilter.all => true,
  UnifiedLibraryFilter.cloud => unifiedHasCloudCopy(state, book),
  UnifiedLibraryFilter.downloaded => unifiedHasLocalCopy(state, book),
  UnifiedLibraryFilter.localOnly =>
    unifiedHasLocalCopy(state, book) && !unifiedHasCloudCopy(state, book),
};

/// Counts for the compact status bar. A book can be both local and cloud, so
/// the three buckets are mutually exclusive and sum to the visible shelf.
class UnifiedLibraryCounts {
  const UnifiedLibraryCounts({
    required this.synced,
    required this.cloudOnly,
    required this.localOnly,
  });

  final int synced;
  final int cloudOnly;
  final int localOnly;

  int get total => synced + cloudOnly + localOnly;
}

UnifiedLibraryCounts unifiedLibraryCounts(
  Iterable<LibraryBook> books,
  AppState state,
) {
  var synced = 0;
  var cloudOnly = 0;
  var localOnly = 0;
  for (final book in books) {
    switch (unifiedPlacement(state, book)) {
      case UnifiedBookPlacement.synced:
        synced++;
      case UnifiedBookPlacement.cloudOnly:
        cloudOnly++;
      case UnifiedBookPlacement.localOnly:
        localOnly++;
    }
  }
  return UnifiedLibraryCounts(
    synced: synced,
    cloudOnly: cloudOnly,
    localOnly: localOnly,
  );
}

bool? _cloudSignalFromMetadata(String? raw) {
  if (raw == null || raw.trim().isEmpty) return null;
  try {
    final decoded = jsonDecode(raw);
    if (decoded is! Map) return null;
    bool? explicitFalse;
    for (final key in _cloudBoolKeys) {
      final value = decoded[key];
      if (value is bool) {
        if (value) return true;
        explicitFalse = false;
      }
    }
    for (final key in _cloudStatusKeys) {
      final value = decoded[key];
      if (value is String) {
        final normalized = value.trim().toLowerCase();
        if (_cloudPresenceValues.contains(normalized)) return true;
        if (_localOnlyValues.contains(normalized)) explicitFalse = false;
      }
    }
    final sources = decoded['sources'];
    if (sources is List) {
      final normalizedSources = sources
          .whereType<String>()
          .map((item) => item.trim().toLowerCase())
          .toSet();
      if (normalizedSources.any(_cloudPresenceValues.contains)) return true;
      if (normalizedSources.isNotEmpty) explicitFalse = false;
    }
    for (final key in _cloudIdOrTimeKeys) {
      final value = decoded[key];
      if (value is String && value.trim().isNotEmpty) return true;
      if (value is num && value > 0) return true;
    }
    return explicitFalse;
  } on FormatException {
    return null;
  } on TypeError {
    return null;
  }
}

bool _hasCloudTag(List<String> tags) =>
    tags.any((tag) => _cloudTags.contains(tag.trim().toLowerCase()));

/// Compact strip that keeps the 墨阅云 unified shelf state visible above the
/// books: sync status, the three placement counts, and one-click sync.
class UnifiedLibraryStatusBar extends StatelessWidget {
  const UnifiedLibraryStatusBar({
    super.key,
    required this.state,
    this.compact = false,
    this.prefix = '',
    this.onOpenCloud,
  });

  final AppState state;
  final bool compact;
  final String prefix;
  final VoidCallback? onOpenCloud;

  bool get _canSync =>
      state.canUseCloud &&
      !state.busy &&
      !state.syncing &&
      state.books.any(state.hasLocalBook);

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final counts = unifiedLibraryCounts(state.books, state);
    return Container(
      key: Key('${prefix}unified-library-status'),
      padding: EdgeInsets.symmetric(
        horizontal: MoyueSpace.md,
        vertical: compact ? 10 : 12,
      ),
      decoration: BoxDecoration(
        color: t.editorial ? t.elevated.withValues(alpha: .88) : t.panel,
        border: Border.all(color: t.rule),
        borderRadius: BorderRadius.circular(t.controlRadius),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.cloud_done_outlined, size: 17, color: t.accent),
              const SizedBox(width: MoyueSpace.sm),
              Text(
                '墨阅云统一书库',
                style: TextStyle(
                  color: t.ink,
                  fontSize: compact ? 13 : 14,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  state.syncStatus,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
                ),
              ),
              if (onOpenCloud != null)
                TextButton(
                  key: Key('${prefix}unified-open-cloud'),
                  onPressed: onOpenCloud,
                  child: const Text('墨阅云'),
                ),
            ],
          ),
          const SizedBox(height: MoyueSpace.sm),
          Row(
            children: [
              Expanded(
                child: Wrap(
                  spacing: MoyueSpace.sm,
                  runSpacing: 6,
                  children: [
                    _CountChip(
                      key: Key('${prefix}unified-count-synced'),
                      label: '已同步',
                      count: counts.synced,
                      color: t.accent,
                    ),
                    _CountChip(
                      key: Key('${prefix}unified-count-cloud'),
                      label: '仅云端',
                      count: counts.cloudOnly,
                      color: t.ink,
                    ),
                    _CountChip(
                      key: Key('${prefix}unified-count-local'),
                      label: '仅本地',
                      count: counts.localOnly,
                      color: t.muted,
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              TextButton.icon(
                key: Key('${prefix}unified-sync-all'),
                onPressed: _canSync ? state.syncAllLocalBooks : null,
                icon: state.syncing
                    ? const SizedBox(
                        width: 13,
                        height: 13,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.cloud_upload_outlined, size: 16),
                label: Text(state.syncing ? '同步中' : '一键同步'),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _CountChip extends StatelessWidget {
  const _CountChip({
    super.key,
    required this.label,
    required this.count,
    required this.color,
  });

  final String label;
  final int count;
  final Color color;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
      decoration: BoxDecoration(
        color: color.withValues(alpha: .08),
        borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
        border: Border.all(color: color.withValues(alpha: .24)),
      ),
      child: Text(
        '$label $count',
        style: t.mono.copyWith(
          color: color,
          fontSize: 10,
          letterSpacing: 0,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

/// Filter pills. [prefix] keeps per-page keys stable for tests and a11y.
class UnifiedLibraryFilterBar extends StatelessWidget {
  const UnifiedLibraryFilterBar({
    super.key,
    required this.selected,
    required this.onSelected,
    this.prefix = 'library-filter-',
  });

  final UnifiedLibraryFilter selected;
  final ValueChanged<UnifiedLibraryFilter> onSelected;
  final String prefix;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Wrap(
      key: const Key('unified-library-filters'),
      spacing: MoyueSpace.sm,
      runSpacing: MoyueSpace.sm,
      children: [
        for (final filter in UnifiedLibraryFilter.values)
          _FilterPill(
            key: Key('$prefix${filter.name}'),
            label: filter.label,
            active: selected == filter,
            onTap: () => onSelected(filter),
            tokens: t,
          ),
      ],
    );
  }
}

class _FilterPill extends StatelessWidget {
  const _FilterPill({
    super.key,
    required this.label,
    required this.active,
    required this.onTap,
    required this.tokens,
  });

  final String label;
  final bool active;
  final VoidCallback onTap;
  final MoyueThemeTokens tokens;

  @override
  Widget build(BuildContext context) {
    final t = tokens;
    final background = active ? (t.editorial ? t.accent : t.console) : t.panel;
    return Semantics(
      button: true,
      selected: active,
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          decoration: BoxDecoration(
            color: background,
            borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
            border: Border.all(color: active ? background : t.rule),
          ),
          child: Text(
            label,
            style: TextStyle(
              color: active
                  ? (t.editorial ? Colors.white : t.onConsole)
                  : t.muted,
              fontSize: 12,
              fontWeight: active ? FontWeight.w700 : FontWeight.w500,
            ),
          ),
        ),
      ),
    );
  }
}
