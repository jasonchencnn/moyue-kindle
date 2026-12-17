import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' hide Uint8List;
import 'package:flutter/services.dart'
    show MethodChannel, MissingPluginException, PlatformException;

import '../core/ai_companion.dart';
import '../core/memory_sdk.dart';
import '../core/models.dart';
import '../core/reader_tools.dart';
import '../core/sdk.dart';
import '../core/window_stealth.dart';
import '../core/zlibrary.dart';
import '../core/tts_bridge.dart';
import '../core/tts_controller.dart';
import '../theme/moyue_theme.dart';
import 'reader_prefs.dart';

/// Sections exposed to both platform shells.
enum AppSection { library, reader, cloud, account, studio, zlibrary }

const _readerFallbackSpreadWidth = 440;
typedef _ReaderViewport = ({
  double width,
  double height,
  double dpr,
  bool spread,
});

/// Logical size of the device screen and the system bars around it.
typedef _ScreenMetrics = ({
  double width,
  double height,
  double dpr,
  double safeTop,
  double safeBottom,
});

// Fixed vertical chrome of the mobile reader: header row, progress footer and
// the page padding. Only used to estimate the page area before it is measured.
const _mobileReaderChromeHeight = 92.0;

// The estimate only replaces the measured page area when both agree closely,
// so the first layout is kept instead of being reflowed a second time.
const _viewportToleranceWidth = 12.0;
const _viewportToleranceHeight = 56.0;

/// The independent reading state for the book in the right pane.
class ParallelReader {
  ParallelReader(
    this.book,
    this._handle,
    this.frame,
    this.toc,
    this.notes,
    this._style,
  );

  final LibraryBook book;
  final int _handle;
  ReaderFrame frame;
  List<ReaderTocEntry> toc;
  List<ReaderNote> notes;
  Json _style;
  Map<String, (int, int)> _notePageRanges = const {};
  ReaderPosition get position => frame.position;
}

const _fallbackFonts = [
  'Noto Serif SC',
  'Songti SC',
  'SimSun',
  'Microsoft YaHei',
];

/// Shared navigation, reader, account and appearance state.
class AppState extends ChangeNotifier {
  AppState(
    this.sdk, {
    this.dataDirectory,
    DateTime Function()? clock,
    TtsBridge? ttsBridge,
    ZLibraryClient? zlibraryClient,
  }) : _clock = clock ?? DateTime.now,
       _ttsBridge = ttsBridge,
       zlibrary = zlibraryClient ?? ZLibraryClient();

  final TtsBridge? _ttsBridge;
  TtsController? _tts;
  TtsController get tts => _tts ??= TtsController(
    bridge: _ttsBridge ?? MethodChannelTtsBridge(),
    currentPage: _currentTtsPage,
    advancePage: _advanceTtsPage,
  )..addListener(_notify);

  late final aiCompanion = AiCompanion(
    currentBook: () => section == AppSection.reader ? activeBook?.hash : null,
    settingsFile: dataDirectory == null
        ? null
        : File(
            '${dataDirectory!.path}${Platform.pathSeparator}ai-companion.json',
          ),
  );

  final MoyueSdk sdk;
  final Directory? dataDirectory;
  File? get _syncSettingsFile => dataDirectory == null
      ? null
      : File('${dataDirectory!.path}${Platform.pathSeparator}cloud-sync.json');
  late final ReaderPrefsStore? _readerPrefsStore = dataDirectory == null
      ? null
      : ReaderPrefsStore(dataDirectory!);
  ReaderPrefsData _readerPrefs = ReaderPrefsData();
  Future<void>? _readerPrefsLoading;
  final DateTime Function() _clock;
  bool _disposed = false;
  Future<void> _work = Future.value();
  Future<void> _openWork = Future.value();
  int _laneEpoch = 0;
  // Network work runs in its own lane so a slow or unreachable cloud can never
  // delay opening a book or turning a page.
  Future<void> _cloudWork = Future.value();
  Future<void>? _initialization;

  AppSection section = AppSection.library;
  MoyueThemeStyle themeStyle = MoyueThemeStyle.avantGarde;
  ShelfViewMode shelfViewMode = ShelfViewMode.staggeredGallery;
  DesktopReaderMode desktopReaderMode = DesktopReaderMode.asymmetricMarginalia;
  ProgressBarStyle progressBarStyle = ProgressBarStyle.vernierCaliper;
  ReaderPaper paper = ReaderPaper.plaster;
  double fontSize = ReaderPrefs.defaultFontSize;
  String? fontFace;
  List<String> fontFamilies = const [];
  double lineHeight = ReaderPrefs.defaultLineHeight;
  double margin = ReaderPrefs.defaultMargin;
  double marginVertical = ReaderPrefs.defaultMarginVertical;
  int fontWeight = ReaderPrefs.defaultFontWeight;
  bool embeddedFonts = true;
  bool embeddedStyles = true;
  double firstLineIndentEm = ReaderPrefs.defaultFirstLineIndentEm;
  double paragraphSpacingEm = ReaderPrefs.defaultParagraphSpacingEm;
  double letterSpacingEm = ReaderPrefs.defaultLetterSpacingEm;
  bool punctuationTrim = true;
  ReaderScriptConversion scriptConversion = ReaderScriptConversion.original;
  ReaderUnderlineStyle underlineStyle = ReaderUnderlineStyle.off;
  ReaderUnderlineScope underlineScope = ReaderUnderlineScope.textOnly;
  bool vertical = false;
  bool fineTypesetting = true;
  bool forceBwText = false;
  PageTurnAnimation pageTurnAnimation = PageTurnAnimation.curl;
  double readerBrightness = 1;
  bool readerSidebarOpen = true;
  bool readerNavigationOpen = true;
  bool assistPinned = true;
  bool desktopRuler = false;
  bool rulerFollowsPointer = true;
  double desktopRulerPosition = .5;
  int readerSidebarTab = 0;
  bool stealthEnabled = false;
  bool stealthAdjusting = false;
  bool stealthAlwaysOnTop = false;
  StealthInk stealthInk = StealthInk.automatic;
  bool stealthBackdrop = false;
  bool bossHidden = false;
  double stealthOpacity = .85;
  static const windowStealth = WindowStealth();
  static const _libraryChannel = MethodChannel('moyue/library');
  DateTime? _pageEnteredAt;
  double _secondsPerPage = 60;

  List<LibraryBook> books = const [];
  String? managedBooksPath;
  int localBookCount = 0;
  int mappedCloudBookCount = 0;
  Map<String, CloudBookFiles> _cloudFiles = const {};
  final _covers = <(String, String?, String?), Future<Uint8List?>>{};
  bool autoSyncBooks = false;
  bool autoSyncProgress = false;
  String? transferStatus;
  String? readerSyncStatus;
  Timer? _progressTimer;
  final _pendingProgress = <String>{};
  _ReaderViewport? _viewport;
  _ReaderViewport? _measuredViewport;
  bool _viewportFromEstimate = false;
  _ScreenMetrics? _screen;
  _ReaderViewport? _cachedViewport;
  _ScreenMetrics? _cachedScreen;
  _ReaderViewport? _secondaryViewport;
  Timer? _wordsTimer;
  int _wordsEpoch = 0;
  String? _openingHash;
  Future<void>? _openingFuture;
  ParallelReader? secondaryReader;
  bool parallelLinked = false;
  double parallelRatio = .5;
  final _bookNotes = <String, String>{};
  ReaderSearchResult? searchMatch;
  ReaderSearchResult? secondarySearchMatch;
  Timer? _searchHighlightTimer;
  Timer? _secondarySearchHighlightTimer;
  bool _appliedSpread = false;

  bool get canUseCloud => session != null && !isDemo;
  bool hasLocalBook(LibraryBook book) => book.localPath != null;
  String? _cloudFileKey(LibraryBook book) =>
      _cloudFiles[book.hash]?.fileKey ?? book.fileKey;
  bool hasCloudBook(LibraryBook book) => _cloudFileKey(book) != null;

  String bookSource(LibraryBook book) =>
      switch ((hasLocalBook(book), hasCloudBook(book))) {
        (true, true) => '本地+云端已映射',
        (false, true) => '仅云端（点击下载）',
        _ => '仅本地',
      };

  Future<Uint8List?> coverFor(LibraryBook book) {
    final key = _cloudFiles[book.hash]?.coverKey;
    final hasLocal = book.localPath != null && book.localPath!.isNotEmpty;
    final hasCloud = key != null && key.isNotEmpty;
    if (!hasLocal && !hasCloud) return Future.value(null);
    final cacheKey = (book.hash, book.localPath, key);
    return _covers.putIfAbsent(cacheKey, () async {
      try {
        final result = await sdk.call('storage_book_cover', {
          'book_hash': book.hash,
          'cover_key': key,
        });
        if (result is! String || result.isEmpty) return null;
        return base64Decode(result);
      } on MoyueSdkException {
        _covers.remove(cacheKey);
        return null;
      }
    });
  }

  String? _focusedHash;
  LibraryBook? activeBook;
  int? _readerHandle;
  Json? _appliedStyle;
  ReaderPosition? position;
  ReaderFrame? frame;
  ReaderFrame? nextFrame;
  List<ReaderTocEntry> toc = const [];
  List<ReaderNote> notes = const [];
  Map<String, (int, int)> _notePageRanges = const {};
  bool assistOpen = false;
  int assistTab = 0;
  AiContext? assistSelection;
  String noteDraft = '';
  String translationDraft = '';
  String translationResult = '';

  String query = '';
  String? error;

  /// True while the local reader/library lane is working.
  bool busy = false;

  /// True while the network lane (account, sync, storage) is working.
  bool cloudBusy = false;

  /// True while either lane is working.
  bool get anyBusy => busy || cloudBusy;

  /// Title of the book being opened, for immediate tap feedback.
  String? openingTitle;
  bool syncing = false;
  String syncStatus = '仅本地';
  AuthSession? session;
  StorageQuota? quota;
  ({String message, bool isError})? _authFeedback;

  /// Feedback from the last account action.
  String? get authMessage => _authFeedback?.message;

  /// Whether the last account action failed.
  bool get authMessageIsError => _authFeedback?.isError ?? false;

  String? pairMessage;

  /// Whether the last [pairMessage] describes a failure.
  bool pairMessageIsError = false;

  /// Device-side Z-Library client. The cloud only supplies the entry list.
  final ZLibraryClient zlibrary;
  List<ZLibraryEntry> zlibraryEntries = ZLibraryEntries.local().entries;
  ZLibraryEntry? zlibraryEntry;
  ZLibrarySession? zlibrarySession;
  List<ZLibraryBook> zlibraryResults = const [];
  String? zlibraryMessage;
  bool zlibraryMessageIsError = false;
  bool zlibraryBusy = false;
  bool zlibraryEntriesFromCloud = false;
  String zlibraryQuery = '';

  /// Whether the last [confirmPair] call paired a device.
  bool pairSucceeded = false;
  String? demoPairCode;
  DateTime? demoPairExpiresAt;

  bool get isDemo => sdk.isDemo;

  LibraryBook? get focusedBook =>
      books.where((book) => book.hash == _focusedHash).firstOrNull ??
      books.firstOrNull;

  /// Loads local state first so the shelf is usable at once, then continues
  /// the cloud refresh in the network lane without blocking the reader.
  Future<void> initialize() => _initialization ??= _initializeAll();

  Future<void> _initializeAll() async {
    await _run(() async {
      await _loadSyncSettings();
      await _ensureReaderPrefsLoaded();
      await _loadViewportCache();
      await _loadZLibrarySettings();
      await aiCompanion.load();
      await _loadLibrary();
      if (!isDemo) {
        try {
          final info = await sdk.call('library_info');
          if (info is Json) {
            managedBooksPath = info['managed_books_dir'] as String?;
          }
        } on MoyueSdkException {
          // Older native builds without library_info still work with library_list.
        }
      }
      final account = await sdk.call('auth_current_session');
      if (account is Json) {
        session = AuthSession.fromJson(account);
        syncStatus = '待同步';
      }
      if (isDemo) await _loadQuota();
      if (isDemo) await _renewPair();
    });
    if (canUseCloud) await _runCloud(_loadCloudOnLogin);
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  // Serializes position and style changes, including key repeats.
  Future<void> _run(
    Future<void> Function() operation, {
    bool clearError = true,
  }) {
    final epoch = _laneEpoch;
    _work = _work.then((_) async {
      // A book open supersedes work queued for the previous book: a delayed
      // restyle or page turn must not touch the new reader.
      if (epoch != _laneEpoch) return;
      await _perform(operation, clearError: clearError);
    });
    return _work;
  }

  Future<void> _perform(
    Future<void> Function() operation, {
    bool clearError = true,
  }) async {
    if (_disposed) return;
    busy = true;
    if (clearError) error = null;
    _notify();
    try {
      await operation();
    } catch (exception) {
      error = _message(exception);
    } finally {
      busy = false;
      if (!cloudBusy) transferStatus = null;
      _notify();
    }
  }

  // Serializes account, sync and storage requests on a separate lane.
  Future<void> _runCloud(
    Future<void> Function() operation, {
    bool clearError = true,
  }) {
    _cloudWork = _cloudWork.then((_) async {
      if (_disposed) return;
      cloudBusy = true;
      if (clearError) error = null;
      _notify();
      try {
        await operation();
      } catch (exception) {
        error = _message(exception);
      } finally {
        cloudBusy = false;
        if (!busy) transferStatus = null;
        _notify();
      }
    });
    return _cloudWork;
  }

  String _message(Object exception) => switch (exception) {
    MoyueSdkException(code: 'not_authenticated') => '请先登录墨阅云',
    MoyueSdkException(code: 'insufficient_storage_quota') => '云空间不足',
    MoyueSdkException(status: 401) => '登录凭据无效或会话已过期',
    MoyueSdkException(message: final message) => message,
    _ => '操作失败，请重试',
  };

  void dismissError() {
    error = null;
    _notify();
  }

  Future<void> _loadLibrary() async {
    final result = await sdk.call('library_list') as List;
    final all = result.cast<Json>().map(LibraryBook.fromJson);
    localBookCount = all.where(hasLocalBook).length;
    mappedCloudBookCount = all.where(hasCloudBook).length;
    books = List.unmodifiable(
      isDemo
          ? all
          : all.where(
              (book) =>
                  hasLocalBook(book) || (canUseCloud && hasCloudBook(book)),
            ),
    );
  }

  Future<void> reconcileLibrary() => _run(() async {
    if (!isDemo) {
      final info = await sdk.call('library_reconcile') as Json;
      managedBooksPath = info['managed_books_dir'] as String?;
    }
    await _loadLibrary();
  });

  /// Opens the managed local books folder in the platform file manager (e.g. Finder on macOS).
  Future<bool> openManagedBooksDirectory() async {
    final path = managedBooksPath;
    if (path == null || path.isEmpty) return false;
    try {
      final opened = await _libraryChannel.invokeMethod<bool>(
        'openLibraryDirectory',
        {'path': path},
      );
      return opened == true;
    } on MissingPluginException {
      return false;
    } on PlatformException {
      return false;
    }
  }

  void navigate(AppSection value) {
    if (value == AppSection.reader && activeBook == null) return;
    if (section == AppSection.reader && value != AppSection.reader) {
      _endReaderFeatures();
    }
    if (value != AppSection.reader && stealthEnabled) {
      unawaited(setStealthEnabled(false));
    }
    section = value;
    _notify();
    if (value == AppSection.cloud && quota == null && session != null) {
      unawaited(refreshQuota());
    }
  }

  void focusBook(LibraryBook book) {
    _focusedHash = book.hash;
    _notify();
  }

  void setQuery(String value) {
    query = value;
    _notify();
  }

  Future<void> importBook(String path) => _run(() async {
    final book = await sdk.call('library_import_file', {'path': path}) as Json;
    _focusedHash = book['book_hash'] as String;
    query = '';
    await _loadLibrary();
    if (canUseCloud && autoSyncBooks) {
      final imported = books
          .where((item) => item.hash == _focusedHash)
          .firstOrNull;
      if (imported != null) await _syncBooks([imported]);
    }
  });

  /// Records the device screen so the first layout of a book already uses the
  /// real page size and pixel density, instead of a placeholder viewport.
  void setScreenMetrics(
    double width,
    double height,
    double dpr, {
    double safeTop = 0,
    double safeBottom = 0,
  }) {
    if (width < 1 ||
        height < 1 ||
        dpr <= 0 ||
        !width.isFinite ||
        !height.isFinite ||
        !dpr.isFinite) {
      return;
    }
    _screen = (
      width: width,
      height: height,
      dpr: dpr,
      safeTop: safeTop,
      safeBottom: safeBottom,
    );
  }

  /// The page area to lay out before the reader widget has measured itself:
  /// the size measured on a previous run of this screen, else an estimate from
  /// the screen and the fixed reader chrome. Null when the screen is unknown.
  _ReaderViewport? get _estimatedViewport {
    final screen = _screen;
    if (screen == null || isDemo) return null;
    if (_cachedViewport case final cached?
        when _cachedScreen?.width == screen.width &&
            _cachedScreen?.height == screen.height &&
            cached.dpr == screen.dpr) {
      return cached;
    }
    final horizontal = (margin * 0.65).clamp(16.0, 48.0);
    return (
      width: screen.width - horizontal,
      height:
          screen.height -
          screen.safeTop -
          screen.safeBottom -
          _mobileReaderChromeHeight,
      dpr: screen.dpr,
      spread: false,
    );
  }

  bool _nearlySame(_ReaderViewport a, _ReaderViewport b) =>
      a.dpr == b.dpr &&
      a.spread == b.spread &&
      (a.width - b.width).abs() <= _viewportToleranceWidth &&
      (a.height - b.height).abs() <= _viewportToleranceHeight;

  File? get _viewportCacheFile => dataDirectory == null
      ? null
      : File(
          '${dataDirectory!.path}${Platform.pathSeparator}reader-viewport.json',
        );

  Future<void> _loadViewportCache() async {
    final file = _viewportCacheFile;
    if (file == null) return;
    try {
      final saved = jsonDecode(await file.readAsString());
      if (saved is! Json) return;
      double read(String key) => (saved[key] as num).toDouble();
      _cachedScreen = (
        width: read('screen_width'),
        height: read('screen_height'),
        dpr: read('dpr'),
        safeTop: 0,
        safeBottom: 0,
      );
      _cachedViewport = (
        width: read('width'),
        height: read('height'),
        dpr: read('dpr'),
        spread: false,
      );
    } on FormatException {
      // A damaged cache only costs one re-measure.
    } on FileSystemException {
      // No measurement has been saved yet.
    } on TypeError {
      // An older or invalid shape is ignored.
    }
  }

  void _saveViewportCache(_ReaderViewport viewport) {
    final file = _viewportCacheFile;
    final screen = _screen;
    if (file == null || screen == null || viewport.spread) return;
    _cachedViewport = viewport;
    _cachedScreen = screen;
    unawaited(() async {
      try {
        final staging = File('${file.path}.tmp');
        await staging.writeAsString(
          jsonEncode({
            'screen_width': screen.width,
            'screen_height': screen.height,
            'dpr': viewport.dpr,
            'width': viewport.width,
            'height': viewport.height,
          }),
          flush: true,
        );
        await staging.rename(file.path);
      } on FileSystemException {
        // The cache is an optimization only.
      }
    }());
  }

  /// Record the layout of the visible page, in logical pixels.
  void setReaderViewport(
    double width,
    double height,
    double dpr, {
    required bool spread,
    bool secondary = false,
  }) {
    if (isDemo ||
        width < 1 ||
        height < 1 ||
        !width.isFinite ||
        !height.isFinite) {
      return;
    }
    final viewport = (width: width, height: height, dpr: dpr, spread: spread);
    if (secondary) {
      if (viewport == _secondaryViewport) return;
      _secondaryViewport = viewport;
    } else {
      if (viewport == _measuredViewport) return;
      _measuredViewport = viewport;
      final basis = _viewport ?? _estimatedViewport;
      if ((_viewport == null || _viewportFromEstimate) &&
          basis != null &&
          _nearlySame(basis, viewport)) {
        // The layout already built from the estimate fits the real page area.
        _viewport = basis;
        _viewportFromEstimate = true;
        _saveViewportCache(viewport);
        return;
      }
      _viewport = viewport;
      _viewportFromEstimate = false;
      _saveViewportCache(viewport);
    }
    _scheduleRestyle();
  }

  bool get _isSpread =>
      secondaryReader == null &&
      (_viewport?.spread ??
          (desktopReaderMode == DesktopReaderMode.dualPageSpread));

  /// Two-page spread as a reader preference.
  bool get twoPage => desktopReaderMode == DesktopReaderMode.dualPageSpread;

  Json get _style => _styleFor(_viewport ?? _estimatedViewport, _isSpread);

  static String _paperThemeName(ReaderPaper paper) => switch (paper) {
    ReaderPaper.plaster => 'xuan_white',
    ReaderPaper.beige => 'eye_care_beige',
    ReaderPaper.bamboo => 'warm_parchment',
    ReaderPaper.obsidian || ReaderPaper.oled => 'pine_soot_night',
  };

  Json _styleFor(_ReaderViewport? viewport, bool spread) {
    final dpr = viewport?.dpr ?? 1.0;
    final width =
        ((viewport?.width ?? (spread ? _readerFallbackSpreadWidth : 620)) * dpr)
            .round()
            .clamp(80, 8192);
    final height = ((viewport?.height ?? 620) * dpr).round().clamp(80, 8192);
    return {
      'width': width,
      'height': height,
      // Physical pixels: the logical size scaled by the device pixel ratio,
      // matching dpi = 96 * dpr so em/pt/in units agree with the font size.
      'font_size_px': (fontSize * dpr).round().clamp(16, 200),
      'line_spacing_percent': (lineHeight * 100).round(),
      'margin_horizontal_px': (margin * dpr).round().clamp(
        0,
        (width ~/ 3).clamp(0, (256 * dpr).round()),
      ),
      'margin_vertical_px': (marginVertical * dpr).round().clamp(
        0,
        (height ~/ 3).clamp(0, (256 * dpr).round()),
      ),
      'dpi': (96 * dpr).round().clamp(72, 600),
      'font_face': fontFace ?? '',
      'fallback_font_faces': _fallbackFonts,
      'theme': _paperThemeName(paper),
      'embedded_styles': embeddedStyles,
      'embedded_fonts': embeddedFonts,
      'font_weight': fontWeight,
      'first_line_indent_em': firstLineIndentEm,
      'paragraph_spacing_em': paragraphSpacingEm,
      'letter_spacing_em': letterSpacingEm,
      'punctuation_trim': punctuationTrim,
      'script_conversion': scriptConversion.name,
      'underline': underlineStyle.name,
      'underline_scope': underlineScope.apiName,
      // The native style deliberately carries the long-form reading switches
      // too: the persistence layer is the source of truth and a newer native
      // library can start honouring them without another app release.
      'vertical': vertical,
      'fine_typesetting': fineTypesetting,
      'force_bw_text': forceBwText,
      'two_page': twoPage,
    };
  }

  /// Opens a book. The tap is acknowledged at once through [openingTitle];
  /// repeated taps on the same book share one open, and the first page is
  /// shown before the table of contents and notes are loaded.
  Future<void> openBook(LibraryBook book) {
    if (_openingHash == book.hash && _openingFuture != null) {
      return _openingFuture!;
    }
    final hash = book.hash;
    if (activeBook?.hash != hash) _endReaderFeatures();
    _openingHash = hash;
    openingTitle = book.title;
    _notify();
    final future = _openNow(book).whenComplete(() {
      if (_openingHash != hash) return;
      _openingHash = null;
      _openingFuture = null;
      openingTitle = null;
      _notify();
    });
    _openingFuture = future;
    return future;
  }

  /// Opens the book after the work that was already queued when the reader
  /// tapped, then holds the lane. Later taps therefore queue behind the book
  /// instead of delaying it, and a long queued turn or sync can never make the
  /// tap look ignored.
  Future<void> _openNow(LibraryBook book) {
    // Drop work queued for the previous book and let the open take the local
    // lane at once, so a slow restyle or library refresh cannot stall a tap.
    _laneEpoch++;
    final result = _openWork.then((_) => _perform(() => _openBook(book)));
    _openWork = result;
    _work = result;
    return result;
  }

  Future<void> _openBook(LibraryBook book) async {
    if (activeBook?.hash == book.hash && _readerHandle != null) {
      navigate(AppSection.reader);
      return;
    }
    if (!isDemo) {
      final current = books.where((item) => item.hash == book.hash).firstOrNull;
      book = current ?? book;
      final path = book.localPath;
      if (path == null) {
        book = await _downloadBook(book);
      }
    }
    await _ensureReaderPrefsLoaded();
    _applyReaderPrefsForBook(book.hash);
    final style = _style;
    final spread = _isSpread;
    final opened =
        await sdk.call('reader_open', {'book_hash': book.hash, 'style': style})
            as Json;
    final handle = opened['handle'] as int;
    try {
      final pages = await _pages(handle, book, style, spread: spread);
      _endReaderFeatures();
      await _closeSecondary();
      if (_readerHandle case final int previous) {
        await sdk.call('reader_close', {'handle': previous});
      }
      _invalidateWords();
      searchMatch = null;
      _readerHandle = handle;
      _appliedStyle = style;
      _appliedSpread = spread;
      if (!mapEquals(style, _style) || spread != _isSpread) {
        _scheduleRestyle();
      }
      readerSyncStatus = null;
      activeBook = book;
      _focusedHash = book.hash;
      _setFrames(pages, handle: handle);
      toc = const [];
      notes = const [];
      _notePageRanges = const {};
      _secondsPerPage = 60;
      readerSidebarTab = 0;
      noteDraft = '';
      translationDraft = '';
      translationResult = '';
      section = AppSection.reader;
      if (opened['resume_failed'] == true) {
        error = '原阅读位置无法恢复，已打开第一页';
      }
      // Show the page now; chapters and notes follow without delaying it.
      _notify();
    } catch (_) {
      await sdk.call('reader_close', {'handle': handle});
      rethrow;
    }
    try {
      final chapters = await _toc(handle);
      final annotations = await _notes(handle);
      final ranges = await _resolveNoteRanges(handle, annotations);
      if (_readerHandle != handle) return;
      toc = chapters;
      notes = annotations;
      _notePageRanges = ranges;
    } catch (exception) {
      error = '目录与批注加载失败：${_message(exception)}';
    }
  }

  /// Downloads a cloud-only book to the managed shelf without opening it.
  Future<void> downloadBook(LibraryBook book) => _runCloud(() async {
    if (isDemo || hasLocalBook(book) || !hasCloudBook(book)) return;
    await _downloadBook(book);
  });

  Future<LibraryBook> _downloadBook(LibraryBook book) async {
    if (!canUseCloud) {
      throw const MoyueSdkException('no_local_file', '本地书籍文件已丢失，请重新导入或登录墨阅云下载');
    }
    transferStatus = '正在下载《${book.title}》…';
    _notify();
    try {
      await sdk.call('storage_download_book', {
        'book_hash': book.hash,
        'file_key': _cloudFileKey(book),
      });
      transferStatus = '下载完成，正在打开《${book.title}》…';
      _notify();
      await _loadLibrary();
      return books.firstWhere((item) => item.hash == book.hash);
    } catch (exception) {
      final detail = exception is MoyueSdkException && exception.status == 404
          ? '云端没有书籍文件，请在原设备同步书籍本体'
          : _message(exception);
      throw MoyueSdkException('download_failed', '《${book.title}》下载失败：$detail');
    }
  }

  Future<void> openSecondary(LibraryBook book) => _run(() async {
    if (activeBook == null ||
        activeBook!.hash == book.hash ||
        secondaryReader?.book.hash == book.hash) {
      return;
    }
    if (!isDemo && book.localPath == null) book = await _downloadBook(book);
    final style = _styleFor(_secondaryViewport ?? _viewport, false);
    final opened =
        await sdk.call('reader_open', {'book_hash': book.hash, 'style': style})
            as Json;
    final handle = opened['handle'] as int;
    try {
      final frame = await _renderFrame(handle);
      final toc = await _toc(handle);
      final notes = await _notes(handle);
      final ranges = await _resolveNoteRanges(handle, notes);
      await _closeSecondary();
      secondaryReader = ParallelReader(book, handle, frame, toc, notes, style)
        .._notePageRanges = ranges;
      _scheduleWords();
      await _restyleCurrent();
    } catch (_) {
      if (secondaryReader?._handle != handle) {
        await sdk.call('reader_close', {'handle': handle});
      }
      rethrow;
    }
  });

  Future<void> _closeSecondary() async {
    final reader = secondaryReader;
    if (reader == null) return;
    _invalidateWords();
    await sdk.call('reader_close', {'handle': reader._handle});
    secondaryReader = null;
    secondarySearchMatch = null;
    _secondarySearchHighlightTimer?.cancel();
    _secondaryViewport = null;
    parallelLinked = false;
  }

  Future<void> closeSecondary() => _run(() async {
    if (secondaryReader == null) return;
    await _closeSecondary();
    _viewport = null;
    await _restyleCurrent();
    await _loadLibrary();
  });

  void setParallelRatio(double ratio) {
    parallelRatio = ratio.clamp(.25, .75);
    _notify();
  }

  void toggleParallelLink() {
    parallelLinked = !parallelLinked;
    _notify();
  }

  Future<void> _moveSecondary(int target) async {
    final reader = secondaryReader;
    if (reader == null) return;
    final page = target.clamp(0, reader.position.pageCount - 1);
    if (page == reader.position.page) return;
    reader.frame = await _renderFrame(reader._handle, page);
    _scheduleWords();
    secondarySearchMatch = null;
    _queueProgress(reader.book);
  }

  Future<void> turnSecondary(int delta) => _run(() async {
    await _restyleSecondary();
    final page = secondaryReader?.position.page;
    if (page != null) await _moveSecondary(page + delta);
  });

  Future<void> _restyleSecondary() async {
    final reader = secondaryReader;
    final viewport = _secondaryViewport;
    if (reader == null || viewport == null) return;
    final style = _styleFor(viewport, false);
    if (mapEquals(reader._style, style)) return;
    _invalidateWords();
    await sdk.call('reader_restyle', {
      'handle': reader._handle,
      'style': style,
    });
    reader.frame = await _renderFrame(reader._handle);
    _scheduleWords();
    reader.toc = await _toc(reader._handle);
    reader._style = style;
    reader._notePageRanges = await _resolveNoteRanges(
      reader._handle,
      reader.notes,
    );
  }

  Future<ReaderFrame> _renderFrame(int handle, [int? page]) async {
    final result =
        await sdk.call('reader_render_page', {'handle': handle, 'page': page})
            as Json;
    return _frameForDisplay(handle, ReaderFrame.fromJson(result));
  }

  // Native frames show their bitmap first; the per-word geometry used for
  // selection and highlights follows in the background (see _scheduleWords).
  // The in-memory demo is cheap, so it keeps its words inline.
  Future<ReaderFrame> _frameForDisplay(int handle, ReaderFrame frame) =>
      isDemo ? _frameWithWords(handle, frame) : Future.value(frame);

  Future<ReaderFrame> _frameWithWords(int handle, ReaderFrame frame) async {
    if (frame.pixels == null && !isDemo) return frame;
    try {
      final result =
          await sdk.call('reader_page_words', {
                'handle': handle,
                'page': frame.position.page,
              })
              as List;
      return frame.withWords(
        result.cast<Json>().map(ReaderWord.fromJson).toList(),
      );
    } on MoyueSdkException catch (failure) {
      if (failure.code == 'unavailable' ||
          failure.message == 'unknown SDK method') {
        return frame;
      }
      rethrow;
    }
  }

  Future<(ReaderFrame, ReaderFrame?)> _pages(
    int handle,
    LibraryBook book,
    Json style, {
    required bool spread,
    int? target,
    bool preview = false,
  }) async {
    final first = preview
        ? await _previewFrame(handle, book, style, target!)
        : await _renderFrame(handle, target);
    if (!spread || first.position.page + 1 >= first.position.pageCount) {
      return (first, null);
    }
    try {
      return (
        first,
        await _previewFrame(handle, book, style, first.position.page + 1),
      );
    } catch (_) {
      error = '对页暂时无法加载';
      return (first, null);
    }
  }

  Future<ReaderFrame> _previewFrame(
    int handle,
    LibraryBook book,
    Json style,
    int page,
  ) async {
    final result = await sdk.previewPage(
      isDemo ? book.hash : book.localPath!,
      style,
      page,
    );
    return _frameForDisplay(handle, ReaderFrame.fromJson(result));
  }

  void _setFrames((ReaderFrame, ReaderFrame?) pages, {int? handle}) {
    if (handle != null && handle != _readerHandle) return;
    if (position?.page != pages.$1.position.page) assistSelection = null;
    frame = pages.$1;
    nextFrame = pages.$2;
    position = pages.$1.position;
    _pageEnteredAt = _clock();
    _tts?.pageChanged();
    _scheduleWords();
  }

  /// Drops any pending word request; call before the layout changes so a
  /// request can never pair words with another pagination.
  void _invalidateWords() {
    _wordsTimer?.cancel();
    _wordsEpoch++;
  }

  void _scheduleWords({Duration delay = const Duration(milliseconds: 140)}) {
    if (isDemo || _disposed) return;
    _wordsTimer?.cancel();
    final epoch = ++_wordsEpoch;
    _wordsTimer = Timer(delay, () => unawaited(_hydrateWords(epoch)));
  }

  /// Loads the selectable words of the visible pages now, if they are missing.
  /// Reading aloud and AI context need them immediately.
  Future<void> ensureWords() {
    if (isDemo || _disposed) return Future.value();
    _wordsTimer?.cancel();
    return _hydrateWords(++_wordsEpoch);
  }

  Future<void> _hydrateWords(int epoch) async {
    if (_disposed || epoch != _wordsEpoch) return;
    final handle = _readerHandle;
    final primary = frame;
    final following = nextFrame;
    final reader = secondaryReader;
    final secondary = reader?.frame;
    try {
      ReaderFrame? first, second, other;
      if (handle != null && primary != null && primary.words.isEmpty) {
        first = await _frameWithWords(handle, primary);
        if (epoch != _wordsEpoch) return;
      }
      if (handle != null && following != null && following.words.isEmpty) {
        second = await _frameWithWords(handle, following);
        if (epoch != _wordsEpoch) return;
      }
      if (reader != null && secondary != null && secondary.words.isEmpty) {
        other = await _frameWithWords(reader._handle, secondary);
        if (epoch != _wordsEpoch) return;
      }
      var changed = false;
      if (first != null && identical(frame, primary)) {
        frame = first;
        changed = true;
      }
      if (second != null && identical(nextFrame, following)) {
        nextFrame = second;
        changed = true;
      }
      if (other != null && identical(reader?.frame, secondary)) {
        reader!.frame = other;
        changed = true;
      }
      if (changed) _notify();
    } on Object {
      // Selection geometry is optional; the page itself stays readable.
    }
  }

  Future<List<ReaderTocEntry>> _toc(int handle) async {
    final result = (await sdk.call('reader_toc', {'handle': handle})) as List;
    return List.unmodifiable(result.cast<Json>().map(ReaderTocEntry.fromJson));
  }

  Future<List<ReaderNote>> _notes(int handle) async {
    final result =
        (await sdk.call('reader_list_notes', {'handle': handle})) as List;
    return List.unmodifiable(result.cast<Json>().map(ReaderNote.fromJson));
  }

  Future<Map<String, (int, int)>> _resolveNoteRanges(
    int handle,
    List<ReaderNote> notes,
  ) async {
    final ranges = notes
        .where(
          (note) =>
              note.style == 'highlight' &&
              note.xpointer0 != null &&
              note.xpointer1 != null &&
              note.xpointer0 != note.xpointer1,
        )
        .toList();
    if (ranges.isEmpty) return const {};
    final pages =
        (await sdk.call('reader_resolve_pages', {
                  'handle': handle,
                  'xpointers': [
                    for (final note in ranges) ...[
                      note.xpointer0!,
                      note.xpointer1!,
                    ],
                  ],
                })
                as List)
            .cast<int?>();
    return {
      for (final (index, note) in ranges.indexed)
        if ((pages[index * 2], pages[index * 2 + 1]) case (
          final int start,
          final int end,
        ))
          note.id: (start, end),
    };
  }

  /// A saved range can cover several pages after increasing the font size.
  bool highlightCoversPage(String id, int page, {required bool secondary}) {
    final range = secondary
        ? secondaryReader?._notePageRanges[id]
        : _notePageRanges[id];
    return range != null && range.$1 < page && page < range.$2;
  }

  Future<void> _move(int target, {bool Function()? shouldCommit}) async {
    final handle = _readerHandle;
    final book = activeBook;
    if (handle == null || book == null) return;
    final current = position;
    if (current == null) return;
    final page = target.clamp(0, current.pageCount - 1);
    if (page != current.page) {
      final pages = await _pages(
        handle,
        book,
        _appliedStyle ?? _style,
        spread: _appliedSpread,
        target: page,
        preview: shouldCommit != null,
      );
      if (_readerHandle != handle) return;
      if (shouldCommit != null && !shouldCommit()) return;

      // Previewing keeps the primary SDK reader and its saved progress intact.
      if (shouldCommit != null) {
        await sdk.call('reader_goto_xpointer', {
          'handle': handle,
          'xpointer': pages.$1.position.xpointer,
        });
        if (!shouldCommit()) {
          // Restore native handle position if stopped/paused while committing.
          await sdk.call('reader_goto_xpointer', {
            'handle': handle,
            'xpointer': current.xpointer,
          });
          return;
        }
      }
      searchMatch = null;
      _setFrames(pages, handle: handle);
      _queueProgress(book);
      final secondary = secondaryReader;
      if (parallelLinked && secondary != null) {
        await _restyleSecondary();
        final leftLength = position!.pageCount - 1;
        final rightLength = secondary.position.pageCount - 1;
        final delta = leftLength == 0
            ? 0
            : (page * rightLength / leftLength).round() -
                  (current.page * rightLength / leftLength).round();
        if (delta != 0) await _moveSecondary(secondary.position.page + delta);
      }
    }
  }

  Future<void> goToPage(int zeroBased) => _run(() async {
    await _restyleCurrent();
    await _move(zeroBased);
  });

  Future<void> turnPage(int delta) => _run(() async {
    await _restyleCurrent();
    final current = position;
    if (current == null) return;
    final spread = _appliedSpread;
    final step = spread && (delta < 0 || nextFrame != null) ? 2 : 1;
    final target = current.page + delta * step;
    if (delta > 0 && target >= current.pageCount) return;
    final enteredAt = _pageEnteredAt;
    if (delta > 0 && enteredAt != null) {
      final elapsed = _clock().difference(enteredAt).inSeconds;
      if (elapsed >= 3 && elapsed <= 300) {
        final sample = elapsed / step;
        _secondsPerPage = _secondsPerPage * .65 + sample * .35;
      }
    }
    await _move(target);
  });

  Future<void> goToChapter(ReaderTocEntry entry) => goToAnchor(entry.xpointer);

  /// Resolves a reader location with the active pane's current layout.
  Future<void> goToAnchor(String anchor, {bool secondary = false}) =>
      _run(() => _goToAnchor(anchor, secondary: secondary));

  Future<void> _goToAnchor(String anchor, {required bool secondary}) async {
    if (secondary) {
      final reader = secondaryReader;
      if (reader == null) return;
      await _restyleSecondary();
      await sdk.call('reader_goto_xpointer', {
        'handle': reader._handle,
        'xpointer': anchor,
      });
      reader.frame = await _renderFrame(reader._handle);
      _scheduleWords();
      secondarySearchMatch = null;
      _queueProgress(reader.book);
      return;
    }
    final handle = _readerHandle;
    final book = activeBook;
    if (handle == null || book == null) return;
    await _restyleCurrent();
    await sdk.call('reader_goto_xpointer', {
      'handle': handle,
      'xpointer': anchor,
    });
    _setFrames(
      await _pages(
        handle,
        book,
        _appliedStyle ?? _style,
        spread: _appliedSpread,
      ),
      handle: handle,
    );
    searchMatch = null;
    _queueProgress(book);
  }

  Future<void> openSearchResult(
    ReaderSearchResult result, {
    bool secondary = false,
  }) {
    final expected = secondary ? secondaryReader?._handle : _readerHandle;
    return _run(() async {
      if (expected == null ||
          expected != (secondary ? secondaryReader?._handle : _readerHandle)) {
        return;
      }
      await _goToAnchor(result.anchor, secondary: secondary);
      if (result.end == null) return;
      final frame = secondary ? secondaryReader?.frame : this.frame;
      final highlight = ReaderSearchResult(
        result.label,
        result.anchor,
        result.detail,
        page: frame?.position.page,
        end: result.end,
        rects: result.rects,
      );
      if (secondary) {
        secondarySearchMatch = highlight;
        _secondarySearchHighlightTimer?.cancel();
        _secondarySearchHighlightTimer = Timer(const Duration(seconds: 5), () {
          secondarySearchMatch = null;
          _notify();
        });
      } else {
        searchMatch = highlight;
        _searchHighlightTimer?.cancel();
        _searchHighlightTimer = Timer(const Duration(seconds: 5), () {
          searchMatch = null;
          _notify();
        });
      }
    });
  }

  Future<void> closeBook() {
    _endReaderFeatures();
    return _run(() async {
      _endReaderFeatures();
      if (stealthEnabled) await setStealthEnabled(false);
      _invalidateWords();
      await _closeSecondary();
      searchMatch = null;
      if (_readerHandle case final int handle) {
        await sdk.call('reader_close', {'handle': handle});
      }
      _readerHandle = null;
      _appliedStyle = null;
      activeBook = null;
      frame = nextFrame = null;
      position = null;
      section = AppSection.library;
      await _loadLibrary();
    });
  }

  void _endReaderFeatures() {
    _tts?.dismiss();
    aiCompanion.cancelPending();
    assistSelection = null;
  }

  /// Starts or stops the system reading session.
  Future<void> toggleReadAloud() async {
    if (tts.active) return tts.stop();
    await ensureWords();
    await tts.play();
  }

  TtsPage? _currentTtsPage() {
    final book = activeBook;
    final frame = this.frame;
    if (section != AppSection.reader || book == null || frame == null) {
      return null;
    }
    return (
      book: book.hash,
      frame: frame,
      chapterEnd: _ttsChapterEnd(frame.position),
    );
  }

  int? _ttsChapterEnd(ReaderPosition position) {
    var current = -1;
    for (final (index, entry) in toc.indexed) {
      if (entry.page > position.page) break;
      if (entry.page == position.page && entry.xpointer == position.xpointer) {
        current = index;
        break;
      }
      // Use the first heading on a shared page unless the reader opened a
      // specific chapter anchor. Keep later headings as possible boundaries.
      if (entry.page < position.page ||
          current == -1 ||
          toc[current].page < position.page) {
        current = index;
      }
    }
    if (current == -1) return toc.firstOrNull?.page;
    final level = toc[current].level;
    return toc
        .skip(current + 1)
        .where((entry) => entry.level <= level)
        .firstOrNull
        ?.page;
  }

  Future<TtsPage?> _advanceTtsPage(
    TtsPage source,
    bool Function() isCurrent,
  ) async {
    TtsPage? following;
    await _run(() async {
      final current = _currentTtsPage();
      if (!isCurrent() ||
          current?.book != source.book ||
          current?.frame.position.page != source.frame.position.page ||
          current?.frame.position.xpointer != source.frame.position.xpointer) {
        return;
      }
      await _move(
        source.frame.position.page + 1,
        shouldCommit: () =>
            isCurrent() &&
            section == AppSection.reader &&
            activeBook?.hash == source.book,
      );
      if (isCurrent()) {
        await ensureWords();
        following = _currentTtsPage();
      }
    });
    return following;
  }

  /// Opens the desktop companion with a selected original-text passage.
  void openCompanionSelection(ReaderFrame page, String excerpt, String anchor) {
    assistSelection = companionContext(
      selectedFrame: page,
      selection: AiCitation(page.position.page, anchor, excerpt),
    );
    assistTab = 3;
    setAssistOpen(true);
  }

  /// Captures a page and optional selection before a companion request begins.
  AiContext? companionContext({
    ReaderFrame? selectedFrame,
    AiCitation? selection,
  }) {
    final book = activeBook;
    final page = selectedFrame ?? frame;
    if (section != AppSection.reader || book == null || page == null) {
      return null;
    }
    final position = page.position;
    return (
      book: book.hash,
      chapter:
          toc.where((entry) => entry.page <= position.page).lastOrNull?.title ??
          '正文',
      page: AiCitation(position.page, position.xpointer, readerPageText(page)),
      selection: selection,
    );
  }

  /// Opens an original-text anchor in the book that supplied the citation.
  Future<void> jumpToCompanionCitation(String book, AiCitation citation) =>
      _run(() async {
        if (section != AppSection.reader || activeBook?.hash != book) return;
        await _goToAnchor(citation.anchor, secondary: false);
      });

  /// Saves an answer at its source anchor even after the reader has moved.
  Future<bool> saveCompanionAnswer(String book, AiAnswer answer) async {
    var saved = false;
    await _run(() async {
      final handle = _readerHandle;
      if (handle == null ||
          section != AppSection.reader ||
          activeBook?.hash != book) {
        return;
      }
      await _saveReaderNote(handle, {
        'kind': 'annotation',
        'xpointer0': answer.source.anchor,
        'xpointer1': answer.source.anchor,
        'text': answer.source.excerpt,
        'note': answer.text,
      });
      saved = true;
    });
    return saved;
  }

  void setAssistOpen(bool value) {
    assistOpen = value;
    _notify();
  }

  void setAssistTab(int value) {
    assistTab = value;
    _notify();
  }

  /// Changes reader chrome preferences without altering the active book.
  void toggleReaderSidebar() {
    readerSidebarOpen = !readerSidebarOpen;
    _notify();
  }

  void setReaderSidebarTab(int value) {
    readerSidebarTab = value;
    readerSidebarOpen = true;
    _notify();
  }

  void toggleReaderNavigation() {
    readerNavigationOpen = !readerNavigationOpen;
    _notify();
  }

  void toggleAssistPinned() {
    assistPinned = !assistPinned;
    _notify();
  }

  void toggleDesktopRuler() {
    desktopRuler = !desktopRuler;
    _notify();
  }

  void flipRulerTracking() {
    rulerFollowsPointer = !rulerFollowsPointer;
    _notify();
  }

  void moveDesktopRuler(double fraction, {bool manual = false}) {
    final next = fraction.clamp(0.0, 1.0);
    if (next == desktopRulerPosition && (!manual || !rulerFollowsPointer)) {
      return;
    }
    desktopRulerPosition = next;
    if (manual) rulerFollowsPointer = false;
    _notify();
  }

  void setReaderBrightness(double value) {
    readerBrightness = value.clamp(.25, 1.0);
    _notify();
  }

  String get readingTime =>
      position == null ? '' : remainingReadingTime(position!, _secondsPerPage);

  Future<void> setStealthEnabled(bool enabled) async {
    if (stealthEnabled == enabled) return;
    stealthEnabled = enabled;
    stealthAdjusting = false;
    final restore = !enabled && bossHidden;
    if (restore) bossHidden = false;
    _notify();
    await _applyStealth();
    if (restore) await _windowAction(windowStealth.bossRestore);
  }

  Future<void> setStealthOptions({
    double? opacity,
    bool? adjusting,
    bool? alwaysOnTop,
    StealthInk? ink,
    bool? backdrop,
  }) async {
    if (opacity != null) stealthOpacity = opacity.clamp(.20, 1.0);
    if (adjusting != null) stealthAdjusting = adjusting && stealthEnabled;
    if (alwaysOnTop != null) stealthAlwaysOnTop = alwaysOnTop;
    if (ink != null) stealthInk = ink;
    if (backdrop != null) stealthBackdrop = backdrop;
    _notify();
    if (adjusting != null || alwaysOnTop != null) {
      await _applyStealth();
    }
  }

  Future<void> resizeStealthWindow(StealthWindowSize size) =>
      _windowAction(() => windowStealth.resize(size));

  Future<void> _applyStealth() => _windowAction(
    () => windowStealth.setStealthMode(
      enabled: stealthEnabled,
      adjusting: stealthAdjusting,
      alwaysOnTop: stealthAlwaysOnTop,
    ),
  );

  Future<void> toggleBoss() async {
    if (!stealthEnabled) return;
    bossHidden = !bossHidden;
    _notify();
    await _windowAction(
      bossHidden ? windowStealth.bossHide : windowStealth.bossRestore,
    );
  }

  void onNativeBossRestore() {
    if (!bossHidden) return;
    bossHidden = false;
    _notify();
  }

  Future<void> _windowAction(Future<bool> Function() action) async {
    try {
      await action();
    } on PlatformException {
      error = '原生窗口操作失败';
      _notify();
    }
  }

  /// Searches document text through the same API for native and offline books.
  Future<List<ReaderSearchResult>> searchReader(
    String query, {
    required bool Function() isCurrent,
    bool secondary = false,
  }) async {
    final handle = secondary ? secondaryReader?._handle : _readerHandle;
    final needle = query.trim().toLowerCase();
    if (handle == null || needle.isEmpty || !isCurrent()) return const [];
    final result =
        await sdk.call('reader_search_text', {
              'handle': handle,
              'query': query,
              'max_results': 100,
            })
            as List;
    if (!isCurrent() ||
        handle != (secondary ? secondaryReader?._handle : _readerHandle)) {
      return const [];
    }
    final chapters = secondary ? secondaryReader!.toc : toc;
    final annotations = secondary ? secondaryReader!.notes : notes;
    return [
      ...result.cast<Json>().map(ReaderSearchResult.fromJson),
      for (final chapter in chapters)
        if (chapter.title.toLowerCase().contains(needle))
          ReaderSearchResult(chapter.title, chapter.xpointer, '目录'),
      for (final note in annotations)
        if (note.xpointer0 != null &&
            ('${note.text ?? ''} ${note.note}').toLowerCase().contains(needle))
          ReaderSearchResult(
            note.text?.isNotEmpty == true ? note.text! : note.note,
            note.xpointer0!,
            '批注',
          ),
    ].take(100).toList();
  }

  /// Save a range using the first and last word's engine anchors.
  Future<void> saveWordSelection(
    ReaderFrame frame,
    ReaderWord first,
    ReaderWord last,
    String quote, {
    ReaderHighlight? color,
    String? comment,
    bool secondary = false,
  }) => _run(() async {
    final reader = secondaryReader;
    final handle = secondary ? reader?._handle : _readerHandle;
    if (handle == null ||
        !(secondary
            ? identical(frame, reader?.frame)
            : identical(frame, this.frame) || identical(frame, nextFrame))) {
      return;
    }
    final annotations = secondary ? reader!.notes : notes;
    final existing = annotations
        .where(
          (note) =>
              note.kind == 'annotation' &&
              note.xpointer0 == first.start &&
              note.xpointer1 == last.end,
        )
        .lastOrNull;
    final savedColor =
        color?.code ?? existing?.color ?? ReaderHighlight.yellow.code;
    await _saveReaderNote(handle, {
      'id': ?existing?.id,
      'kind': 'annotation',
      'xpointer0': first.start,
      'xpointer1': last.end,
      'text': quote,
      'note': comment?.trim() ?? existing?.note ?? '',
      'color': savedColor,
      'style': 'highlight',
    });
  });

  String get bookNote => _bookNotes[activeBook?.hash] ?? '';

  void saveBookNote(String text) {
    if (activeBook case final LibraryBook book) {
      _bookNotes[book.hash] = text;
      _notify();
    }
  }

  Future<({LibraryBook book, String bookNote, List<LocatedReaderNote> notes})?>
  notebookSnapshot() async {
    // Wait for already queued note writes, then capture a single book and layout.
    await _work;
    final handle = _readerHandle;
    final book = activeBook;
    if (handle == null || book == null) return null;
    final annotations = notes;
    final chapters = toc;
    final bookNote = this.bookNote;
    final anchors = annotations.map((note) => note.xpointer0 ?? '').toList();
    final pages = anchors.isEmpty
        ? const <int?>[]
        : (await sdk.call('reader_resolve_pages', {
                    'handle': handle,
                    'xpointers': anchors,
                  })
                  as List)
              .cast<int?>();
    final located =
        <LocatedReaderNote>[
          for (final (index, note) in annotations.indexed)
            (
              note: note,
              page: pages[index],
              chapter: pages[index] == null
                  ? null
                  : chapters
                        .where((entry) => entry.page <= pages[index]!)
                        .lastOrNull
                        ?.title,
            ),
        ]..sort((a, b) {
          final byPage = (a.page ?? 0x7fffffff).compareTo(b.page ?? 0x7fffffff);
          return byPage != 0 ? byPage : a.note.id.compareTo(b.note.id);
        });
    return (book: book, bookNote: bookNote, notes: located);
  }

  /// Returns saved highlights at a frame's anchor.
  Iterable<ReaderNote> highlightsAt(String anchor) => notes.where(
    (note) => note.style == 'highlight' && note.xpointer0 == anchor,
  );

  ReaderNote? get currentBookmark => _bookmarkAt(position?.xpointer);

  ReaderNote? _bookmarkAt(String? anchor) => notes
      .where((note) => note.kind == 'bookmark' && note.xpointer0 == anchor)
      .firstOrNull;

  /// Creates or removes the current-page bookmark through the existing SDK.
  Future<void> toggleBookmark() {
    final book = activeBook?.hash;
    final anchor = position?.xpointer;
    return _run(() async {
      final handle = _readerHandle;
      if (handle == null || anchor == null || activeBook?.hash != book) return;
      final existing = _bookmarkAt(anchor);
      if (existing == null) {
        await _saveReaderNote(handle, {
          'kind': 'bookmark',
          'xpointer0': anchor,
          'note': '',
        });
      } else {
        await _deleteReaderNote(handle, existing.id);
      }
    });
  }

  /// Stores the color and selected passage on the frame's native anchor.
  Future<void> setHighlight(
    ReaderFrame frame,
    String? selectedText,
    ReaderHighlight? color,
  ) {
    final book = activeBook?.hash;
    final anchor = frame.position.xpointer;
    final text = frame.text == null ? null : selectedText?.trim();
    if (text == '') return Future.value();
    return _run(() async {
      final handle = _readerHandle;
      if (handle == null || activeBook?.hash != book) return;
      final existing = notes
          .where(
            (note) =>
                note.kind == 'annotation' &&
                note.xpointer0 == anchor &&
                note.text == text &&
                (note.style == 'highlight' ||
                    (color != null && note.style == null)),
          )
          .lastOrNull;
      if (color == null) {
        if (existing == null) return;
        if (existing.note.isEmpty) {
          await _deleteReaderNote(handle, existing.id);
          return;
        }
      }
      await _saveReaderNote(handle, {
        'id': ?existing?.id,
        'kind': 'annotation',
        'xpointer0': anchor,
        'xpointer1': anchor,
        'note': existing?.note ?? '',
        'text': ?text,
        'style': color == null ? null : 'highlight',
        'color': color?.code,
      });
    });
  }

  void setNoteDraft(String value) => noteDraft = value;

  Future<void> addNote(String value, {ReaderNote? highlight}) {
    final book = activeBook?.hash;
    final anchor = position?.xpointer;
    return _run(() async {
      final handle = _readerHandle;
      final text = value.trim();
      if (handle == null ||
          anchor == null ||
          text.isEmpty ||
          activeBook?.hash != book) {
        return;
      }
      final attached = highlightsAt(
        anchor,
      ).where((note) => note.id == highlight?.id).firstOrNull;
      await _saveReaderNote(handle, {
        'id': ?attached?.id,
        'kind': 'annotation',
        'xpointer0': anchor,
        'xpointer1': attached?.xpointer1 ?? anchor,
        'text': ?attached?.text,
        'style': ?attached?.style,
        'color': ?attached?.color,
        'note': text,
      });
      if (noteDraft.trim() == text) noteDraft = '';
    });
  }

  Future<void> deleteNote(ReaderNote note) => _run(() async {
    final handle = _readerHandle;
    if (handle == null) return;
    await _deleteReaderNote(handle, note.id);
  });

  Future<void> _saveReaderNote(int handle, Json edit) async {
    await sdk.call('reader_save_note', {'handle': handle, 'edit': edit});
    final updated = await _notes(handle);
    final ranges = await _resolveNoteRanges(handle, updated);
    if (secondaryReader case final ParallelReader reader
        when reader._handle == handle) {
      reader.notes = updated;
      reader._notePageRanges = ranges;
    } else {
      notes = updated;
      _notePageRanges = ranges;
    }
  }

  Future<void> _deleteReaderNote(int handle, String id) async {
    await sdk.call('reader_delete_note', {'handle': handle, 'note_id': id});
    notes = await _notes(handle);
    if (_notePageRanges.containsKey(id)) _notePageRanges.remove(id);
  }

  void setTranslationDraft(String value) => translationDraft = value;

  void translate() {
    final text = translationDraft.trim();
    final normalized = text.toLowerCase().replaceAll(RegExp(r'\s+'), ' ');
    translationResult = switch ((isDemo, normalized)) {
      (_, '') => '请输入要翻译的文字',
      (false, _) => '当前未配置 AI 翻译服务',
      (true, 'the boundary of light') => '光的边界',
      (true, 'a quiet room') => '一间安静的房间',
      _ => '离线示例支持 “The boundary of light” 与 “A quiet room”。',
    };
    _notify();
  }

  void setThemeStyle(MoyueThemeStyle value) {
    if (value == themeStyle) return;
    themeStyle = value;
    _persistReaderPrefs();
    _notify();
  }

  void setShelfViewMode(ShelfViewMode value) {
    shelfViewMode = value;
    _notify();
  }

  void setDesktopReaderMode(DesktopReaderMode value) {
    if (value == desktopReaderMode) return;
    desktopReaderMode = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Two-page spread toggle, expressed separately from the desktop enum so the
  /// cross-platform typography contract has a stable name.
  void setTwoPage(bool value) => setDesktopReaderMode(
    value
        ? DesktopReaderMode.dualPageSpread
        : DesktopReaderMode.asymmetricMarginalia,
  );

  void setProgressBarStyle(ProgressBarStyle value) {
    progressBarStyle = value;
    _notify();
  }

  void setPaper(ReaderPaper value) {
    if (value == paper) return;
    paper = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Vertical writing mode (竖排).
  void setVertical(bool value) {
    if (value == vertical) return;
    vertical = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Multi-format fine typesetting (多看精排).
  void setFineTypesetting(bool value) {
    if (value == fineTypesetting) return;
    fineTypesetting = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Force pure black text for e-ink screens (黑白强化).
  void setForceBwText(bool value) {
    if (value == forceBwText) return;
    forceBwText = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets the page turn animation for mobile and desktop readers (翻页动画).
  void setPageTurnAnimation(PageTurnAnimation value) {
    if (value == pageTurnAnimation) return;
    pageTurnAnimation = value;
    _persistReaderPrefs();
    _notify();
  }

  void setFontSize(double value) {
    final next = value
        .clamp(ReaderPrefs.minFontSize, ReaderPrefs.maxFontSize)
        .toDouble();
    if (next == fontSize) return;
    fontSize = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets body font weight (100..900).
  void setFontWeight(int value) {
    final next = value.clamp(
      ReaderPrefs.minFontWeight,
      ReaderPrefs.maxFontWeight,
    );
    if (next == fontWeight) return;
    fontWeight = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Toggles using book embedded fonts (书内字体).
  void setEmbeddedFonts(bool value) {
    if (value == embeddedFonts) return;
    embeddedFonts = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Toggles using book embedded CSS styles (书内样式).
  void setEmbeddedStyles(bool value) {
    if (value == embeddedStyles) return;
    embeddedStyles = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets vertical page margin in logical pixels (8..96).
  void setMarginVertical(double value) {
    final next = value
        .clamp(ReaderPrefs.minMarginVertical, ReaderPrefs.maxMarginVertical)
        .toDouble();
    if (next == marginVertical) return;
    marginVertical = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets first-line paragraph indent in em (0.0..4.0).
  void setFirstLineIndentEm(double value) {
    final next = value
        .clamp(
          ReaderPrefs.minFirstLineIndentEm,
          ReaderPrefs.maxFirstLineIndentEm,
        )
        .toDouble();
    if (next == firstLineIndentEm) return;
    firstLineIndentEm = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets paragraph spacing in em (0.0..2.0).
  void setParagraphSpacingEm(double value) {
    final next = value
        .clamp(
          ReaderPrefs.minParagraphSpacingEm,
          ReaderPrefs.maxParagraphSpacingEm,
        )
        .toDouble();
    if (next == paragraphSpacingEm) return;
    paragraphSpacingEm = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets letter spacing / tracking in em (-0.1..0.5).
  void setLetterSpacingEm(double value) {
    final next = value
        .clamp(ReaderPrefs.minLetterSpacingEm, ReaderPrefs.maxLetterSpacingEm)
        .toDouble();
    if (next == letterSpacingEm) return;
    letterSpacingEm = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Toggles Chinese punctuation trim / compression (标点挤压).
  void setPunctuationTrim(bool value) {
    if (value == punctuationTrim) return;
    punctuationTrim = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets CJK simplified/traditional script conversion (简繁转换).
  void setScriptConversion(ReaderScriptConversion value) {
    if (value == scriptConversion) return;
    scriptConversion = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets body text underline guide style (文字下划线).
  void setUnderlineStyle(ReaderUnderlineStyle value) {
    if (value == underlineStyle) return;
    underlineStyle = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  /// Sets body text underline span (划线范围).
  void setUnderlineScope(ReaderUnderlineScope value) {
    if (value == underlineScope) return;
    underlineScope = value;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  Future<void> _ensureReaderPrefsLoaded() =>
      _readerPrefsLoading ??= _loadReaderPrefs();

  Future<void> _loadReaderPrefs() async {
    try {
      _setFontFamilies(await sdk.call('reader_list_fonts'));
    } on MoyueSdkException {
      // Older native libraries can still render with their default fonts.
    }
    final store = _readerPrefsStore;
    if (store == null) return;
    final saved = store.load();
    if (saved != null) {
      _readerPrefs = saved;
      _applyReaderPrefs(saved.global);
      return;
    }
    // Migrate the typeface written by the previous typography.json format.
    final legacyFace = store.readLegacyFontFace();
    if (legacyFace != null) {
      _readerPrefs = ReaderPrefsData(
        global: _readerPrefs.global.copyWith(fontFace: legacyFace),
      );
      _applyReaderPrefs(_readerPrefs.global);
    }
  }

  void _applyReaderPrefs(ReaderPrefs prefs) {
    fontSize = prefs.fontSize
        .clamp(ReaderPrefs.minFontSize, ReaderPrefs.maxFontSize)
        .toDouble();
    lineHeight = prefs.lineHeight
        .clamp(ReaderPrefs.minLineHeight, ReaderPrefs.maxLineHeight)
        .toDouble();
    margin = prefs.margin
        .clamp(ReaderPrefs.minMargin, ReaderPrefs.maxMargin)
        .toDouble();
    marginVertical = prefs.marginVertical
        .clamp(ReaderPrefs.minMarginVertical, ReaderPrefs.maxMarginVertical)
        .toDouble();
    final face = prefs.fontFace;
    fontFace =
        face == null || fontFamilies.isEmpty || fontFamilies.contains(face)
        ? face
        : null;
    fontWeight = prefs.fontWeight.clamp(
      ReaderPrefs.minFontWeight,
      ReaderPrefs.maxFontWeight,
    );
    embeddedFonts = prefs.embeddedFonts;
    embeddedStyles = prefs.embeddedStyles;
    firstLineIndentEm = prefs.firstLineIndentEm
        .clamp(
          ReaderPrefs.minFirstLineIndentEm,
          ReaderPrefs.maxFirstLineIndentEm,
        )
        .toDouble();
    paragraphSpacingEm = prefs.paragraphSpacingEm
        .clamp(
          ReaderPrefs.minParagraphSpacingEm,
          ReaderPrefs.maxParagraphSpacingEm,
        )
        .toDouble();
    letterSpacingEm = prefs.letterSpacingEm
        .clamp(ReaderPrefs.minLetterSpacingEm, ReaderPrefs.maxLetterSpacingEm)
        .toDouble();
    punctuationTrim = prefs.punctuationTrim;
    scriptConversion = prefs.scriptConversion;
    underlineStyle = prefs.underlineStyle;
    underlineScope = prefs.underlineScope;
    paper = prefs.paper;
    themeStyle = prefs.themeStyle;
    desktopReaderMode = prefs.desktopReaderMode;
    vertical = prefs.vertical;
    fineTypesetting = prefs.fineTypesetting;
    forceBwText = prefs.forceBwText;
    pageTurnAnimation = prefs.pageTurnAnimation;
  }

  void _applyReaderPrefsForBook(String hash) {
    if (_readerPrefsStore == null) return;
    _applyReaderPrefs(_readerPrefs.books[hash] ?? _readerPrefs.global);
  }

  ReaderPrefs _currentReaderPrefs() => ReaderPrefs(
    fontSize: fontSize,
    lineHeight: lineHeight,
    margin: margin,
    marginVertical: marginVertical,
    fontFace: fontFace,
    fontWeight: fontWeight,
    embeddedFonts: embeddedFonts,
    embeddedStyles: embeddedStyles,
    firstLineIndentEm: firstLineIndentEm,
    paragraphSpacingEm: paragraphSpacingEm,
    letterSpacingEm: letterSpacingEm,
    punctuationTrim: punctuationTrim,
    scriptConversion: scriptConversion,
    underlineStyle: underlineStyle,
    underlineScope: underlineScope,
    paper: paper,
    themeStyle: themeStyle,
    desktopReaderMode: desktopReaderMode,
    vertical: vertical,
    fineTypesetting: fineTypesetting,
    forceBwText: forceBwText,
    pageTurnAnimation: pageTurnAnimation,
  );

  void _persistReaderPrefs() {
    final current = _currentReaderPrefs();
    final book = activeBook;
    final savedBook = book == null ? null : _readerPrefs.books[book.hash];
    if (_readerPrefs.global == current &&
        (book == null || savedBook == current)) {
      return;
    }
    _readerPrefs.global = current;
    if (book != null) _readerPrefs.books[book.hash] = current;
    _readerPrefsStore?.save(_readerPrefs);
  }

  void _setFontFamilies(Object? result) {
    if (result is! List) return;
    fontFamilies = List.unmodifiable(
      result.whereType<String>().where((face) => face.isNotEmpty).toSet(),
    );
  }

  /// Saves the body typeface and updates both open readers. Null uses the system default.
  Future<void> setFontFace(String? face) {
    if (face == fontFace ||
        (face != null &&
            fontFamilies.isNotEmpty &&
            !fontFamilies.contains(face))) {
      return Future.value();
    }
    // Apply and persist before restyling so the choice is durable even if a
    // queued open/close supersedes the restyle work.
    fontFace = face;
    _persistReaderPrefs();
    return _run(() async {
      await _restyleCurrent();
      await _restyleSecondary();
    });
  }

  /// Imports a font into the native managed directory and refreshes the catalog.
  Future<String?> importFont(String path) async {
    String? message;
    await _run(() async {
      try {
        _setFontFamilies(await sdk.call('reader_import_font', {'path': path}));
      } catch (exception) {
        message = _message(exception);
      }
    }, clearError: false);
    return message;
  }

  void setLineHeight(double value) {
    final next = value
        .clamp(ReaderPrefs.minLineHeight, ReaderPrefs.maxLineHeight)
        .toDouble();
    if (next == lineHeight) return;
    lineHeight = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  void setMargin(double value) {
    final next = value
        .clamp(ReaderPrefs.minMargin, ReaderPrefs.maxMargin)
        .toDouble();
    if (next == margin) return;
    margin = next;
    _persistReaderPrefs();
    _notify();
    _scheduleRestyle();
  }

  Timer? _restyleTimer;
  void _scheduleRestyle() {
    if (_readerHandle == null) return;
    _restyleTimer?.cancel();
    if (isDemo) {
      unawaited(_restyle());
      return;
    }
    _restyleTimer = Timer(const Duration(milliseconds: 120), _restyle);
  }

  Future<void> _restyle() => _run(() async {
    await _restyleCurrent();
    await _restyleSecondary();
  }, clearError: false);

  Future<void> _restyleCurrent() async {
    final handle = _readerHandle;
    final book = activeBook;
    if (handle == null || book == null) return;
    final style = _style;
    final spread = _isSpread;
    if (mapEquals(_appliedStyle, style) && _appliedSpread == spread) return;
    _invalidateWords();
    await sdk.call('reader_restyle', {'handle': handle, 'style': style});
    if (_readerHandle != handle) return;
    _setFrames(
      await _pages(handle, book, style, spread: spread),
      handle: handle,
    );
    _appliedStyle = style;
    _appliedSpread = spread;
    toc = await _toc(handle);
    _notePageRanges = await _resolveNoteRanges(handle, notes);
  }

  Future<void> _loadQuota() async {
    final result = await sdk.call('storage_quota') as Json;
    quota = StorageQuota.fromJson(result);
  }

  Future<void> refreshQuota() => _runCloud(_loadQuota);

  Future<void> _loadCloudShelf() async {
    try {
      if (canUseCloud) {
        final index = await sdk.call('storage_list_books') as Json;
        final next = index.map(
          (hash, files) =>
              MapEntry(hash, CloudBookFiles.fromJson(files as Json)),
        );
        _covers.removeWhere((key, _) => key.$3 != next[key.$1]?.coverKey);
        _cloudFiles = next;
      }
    } finally {
      await _loadLibrary();
    }
  }

  Future<void> _refreshCloud({bool reportOnly = false}) async {
    try {
      await Future.wait([_loadCloudShelf(), _loadQuota()]);
    } catch (failure) {
      if (!reportOnly) rethrow;
      syncStatus = '$syncStatus · 云书库或容量刷新失败';
    }
  }

  Future<void> _loadCloudOnLogin() async {
    try {
      await sdk.call('sync_pull');
    } finally {
      await _refreshCloud();
    }
    if (autoSyncBooks) {
      await _syncBooks(books.where(hasLocalBook).toList());
    } else if (autoSyncProgress) {
      for (final book in books.where(
        (book) => hasLocalBook(book) && book.currentPage != null,
      )) {
        _queueProgress(book);
      }
    }
  }

  Future<void> syncNow() {
    if (syncing) return _cloudWork;
    syncing = true;
    syncStatus = '同步中';
    _notify();
    return _runCloud(() async {
      try {
        final result = await sdk.call('sync_now') as Json;
        syncStatus = '${isDemo ? '模拟同步完成' : '同步完成'} · ${result['books']} 本';
      } catch (_) {
        syncStatus = '同步失败';
        rethrow;
      } finally {
        syncing = false;
        await _refreshCloud(reportOnly: true);
      }
    });
  }

  Future<void> syncAllLocalBooks() =>
      _runCloud(() => _syncBooks(books.where(hasLocalBook).toList()));

  Future<void> syncBook(LibraryBook book) =>
      _runCloud(() => _syncBooks([book]));

  Future<void> _syncBooks(List<LibraryBook> items) async {
    if (!canUseCloud) throw const MoyueSdkException('not_authenticated', '');
    if (items.isEmpty) return;
    var completed = 0;
    final failures = <String>[];
    var coverFailures = 0;
    var coverQuotaExceeded = false;
    try {
      for (final book in items) {
        transferStatus = '正在同步 $completed/${items.length} · 《${book.title}》';
        _notify();
        try {
          if (!hasLocalBook(book)) {
            throw const MoyueSdkException('no_local_file', '请先下载书籍');
          }
          if (!hasCloudBook(book)) {
            await sdk.call('storage_upload_book', {'book_hash': book.hash});
          }
          await sdk.call('sync_push_book', {'book_hash': book.hash});
          completed++;
          if (_cloudFiles[book.hash]?.coverKey == null &&
              const {
                'EPUB',
                'FB2',
                'FBZ',
              }.contains(book.format.toUpperCase())) {
            try {
              await sdk.call('storage_upload_cover', {'book_hash': book.hash});
            } on MoyueSdkException catch (exception) {
              coverFailures++;
              coverQuotaExceeded |=
                  exception.code == 'insufficient_storage_quota';
            }
          }
        } catch (exception) {
          final reason =
              exception is MoyueSdkException && exception.status == 403
              ? (exception.code == 'insufficient_storage_quota'
                    ? _message(exception)
                    : '上传受限')
              : _message(exception);
          failures.add('《${book.title}》$reason');
        }
      }
      syncStatus = '已同步 $completed/${items.length} 本';
      if (coverFailures > 0) syncStatus = '$syncStatus · $coverFailures 本封面未上传';
      if (coverQuotaExceeded) syncStatus = '$syncStatus · 云空间不足';
    } finally {
      await _refreshCloud(reportOnly: true);
    }
    if (failures.isNotEmpty) {
      throw MoyueSdkException(
        'sync_failed',
        '$syncStatus，${failures.join('；')}',
      );
    }
  }

  Future<void> deleteCloudBook(LibraryBook book) => _runCloud(() async {
    final primary = _cloudFileKey(book);
    final files = _cloudFiles[book.hash];
    if (primary == null || !canUseCloud) return;
    try {
      // Keep the primary entry visible if a sidecar deletion needs a retry.
      for (final key
          in files?.keys.where((key) => key != primary) ?? const <String>[]) {
        await sdk.call('storage_delete_file', {'file_key': key});
      }
      await sdk.call('storage_delete_file', {'file_key': primary});
      _cloudFiles = {..._cloudFiles}..remove(book.hash);
      if (!hasLocalBook(book)) {
        await sdk.call('library_delete_book', {'book_hash': book.hash});
        await sdk.call('sync_push_book', {'book_hash': book.hash});
      }
      syncStatus = '已移除《${book.title}》的云端文件';
    } finally {
      await _refreshCloud(reportOnly: true);
    }
  });

  Future<void> pushReaderToCloud() => _runCloud(() async {
    final handle = _readerHandle;
    final book = activeBook;
    if (handle == null || book == null) return;
    readerSyncStatus = null;
    await sdk.call('reader_save_progress', {'handle': handle});
    await _syncBooks([book]);
    readerSyncStatus = '已推送至墨阅云';
  });

  Future<void> pullReaderProgress() => _run(() async {
    final handle = _readerHandle;
    final book = activeBook;
    if (handle == null || book == null) return;
    readerSyncStatus = null;
    await sdk.call('reader_pull_progress', {'handle': handle});
    _pendingProgress.remove(book.hash);
    _setFrames(
      await _pages(
        handle,
        book,
        _appliedStyle ?? _style,
        spread: _appliedSpread,
      ),
      handle: handle,
    );
    readerSyncStatus = '已从墨阅云拉取进度';
  });

  Future<void> _loadSyncSettings() async {
    final file = _syncSettingsFile;
    if (file == null) return;
    try {
      if (!await file.exists()) return;
      final settings = jsonDecode(await file.readAsString());
      if (settings is! Json) return;
      autoSyncProgress = settings['progress'] == true;
      autoSyncBooks = autoSyncProgress && settings['books'] == true;
    } on FormatException {
      // Older or interrupted settings files use the default switches.
    } on FileSystemException {
      // An inaccessible settings file must not prevent the library from opening.
    }
  }

  Future<void> setAutoSyncBooks(bool enabled) => _setAutoSync(
    () => (books: enabled, progress: enabled || autoSyncProgress),
  );

  Future<void> setAutoSyncProgress(bool enabled) =>
      _setAutoSync(() => (books: enabled && autoSyncBooks, progress: enabled));

  Future<void> _setAutoSync(({bool books, bool progress}) Function() change) =>
      _runCloud(() async {
        final (:books, :progress) = change();
        final file = _syncSettingsFile;
        if (file != null) {
          final staging = File('${file.path}.tmp');
          await staging.writeAsString(
            jsonEncode({'books': books, 'progress': progress}),
            flush: true,
          );
          await staging.rename(file.path);
        }
        final startBooks = books && !autoSyncBooks;
        final startProgress = progress && !autoSyncProgress;
        autoSyncBooks = books;
        autoSyncProgress = progress;
        _notify();
        if (!progress) {
          _progressTimer?.cancel();
          _pendingProgress.clear();
        }
        if (canUseCloud && startBooks) {
          await _syncBooks(this.books.where(hasLocalBook).toList());
        } else if (canUseCloud && startProgress) {
          for (final book in this.books.where(
            (book) => hasLocalBook(book) && book.currentPage != null,
          )) {
            _queueProgress(book);
          }
          if (activeBook case final book?) _queueProgress(book);
        }
      });

  void _queueProgress(LibraryBook book) {
    if (!canUseCloud || !autoSyncProgress || _disposed) return;
    _pendingProgress.add(book.hash);
    _scheduleProgress();
  }

  void _scheduleProgress({Duration delay = const Duration(seconds: 2)}) {
    _progressTimer?.cancel();
    _progressTimer = Timer(
      delay,
      () => unawaited(
        _runCloud(clearError: false, () async {
          if (!canUseCloud || !autoSyncProgress) return;
          var failed = false;
          for (final hash in _pendingProgress.toList()) {
            try {
              await sdk.call('sync_push_book', {
                'book_hash': hash,
                'progress_only': true,
              });
              _pendingProgress.remove(hash);
            } catch (_) {
              failed = true;
            }
          }
          if (failed) {
            syncStatus = '进度同步暂未完成，将自动重试';
            _scheduleProgress(delay: const Duration(seconds: 45));
          }
        }),
      ),
    );
  }

  Future<void> login(String email, String password) =>
      _authenticate('auth_login', email, password);

  Future<void> register(String email, String password) =>
      _authenticate('auth_register', email, password);

  /// Clears the previous result when switching between login and registration.
  void clearAuthMessage() {
    _authFeedback = null;
    _notify();
  }

  Future<void> _authenticate(String method, String email, String password) =>
      _runCloud(() async {
        _authFeedback = null;
        final trimmedEmail = email.trim();
        if (trimmedEmail.isEmpty || password.trim().isEmpty) {
          _authFeedback = (message: '请输入邮箱和密码', isError: true);
          return;
        }
        final registering = method == 'auth_register';
        try {
          final result =
              await sdk.call(method, {
                    'email': trimmedEmail,
                    'password': password,
                  })
                  as Json;
          if (result['status'] == 'confirmation_required') {
            _authFeedback = (message: '请查收注册确认邮件', isError: false);
            return;
          }
          session = AuthSession.fromJson(result);
          syncStatus = isDemo ? '本地演示' : '待同步';
          _authFeedback = (
            message: isDemo
                ? '已登录演示账号'
                : registering
                ? '注册成功，已登录'
                : '已登录',
            isError: false,
          );
        } catch (exception) {
          final message = switch (exception) {
            MoyueSdkException(status: 409) when registering => '该邮箱已注册，请直接登录',
            MoyueSdkException(status: 400) when registering =>
              '注册信息无效，请检查邮箱和密码（密码至少 6 字节）',
            MoyueSdkException(status: 400) => '登录失败，请检查邮箱和密码',
            MoyueSdkException(status: 429) => '请求过于频繁，请稍后再试',
            MoyueSdkException(code: 'network') => '无法连接墨阅云，请检查网络后重试',
            _ => _message(exception),
          };
          _authFeedback = (message: message, isError: true);
          return;
        }
        if (canUseCloud) await _loadCloudOnLogin();
      });

  Future<void> logout() => _runCloud(() async {
    _authFeedback = null;
    try {
      await sdk.call('auth_logout');
      session = null;
      if (!isDemo) {
        quota = null;
        _cloudFiles = const {};
        _covers.clear();
        _progressTimer?.cancel();
        _pendingProgress.clear();
        await _loadLibrary();
      }
      _authFeedback = (message: '已退出登录', isError: false);
      syncStatus = '仅本地';
    } catch (exception) {
      _authFeedback = (message: _message(exception), isError: true);
    }
  });

  Future<void> _renewPair() async {
    final challenge =
        await sdk.call('pair_start', {
              'device_name': 'Kindle 演示设备',
              'device_model': 'Kindle',
            })
            as Json;
    demoPairCode = challenge['pair_code'] as String;
    demoPairExpiresAt = _clock().add(
      Duration(seconds: challenge['expires_in'] as int),
    );
    pairMessage = null;
    pairMessageIsError = false;
  }

  Future<void> renewDemoPair() => _runCloud(() async {
    if (isDemo) await _renewPair();
  });

  /// Reports a pairing failure produced outside [confirmPair], such as a
  /// cancelled or unavailable QR scanner.
  void reportPairError(String message) {
    pairSucceeded = false;
    pairMessageIsError = true;
    pairMessage = message;
    _notify();
  }

  /// Confirms a pairing payload: either the eight-character code shown on a
  /// Kindle or a `moyue://pair?code=...` / `/pair?code=...` link.
  /// The outcome is reported through [pairMessage] and [pairSucceeded].
  Future<void> confirmPair(String input) => _runCloud(() async {
    pairSucceeded = false;
    pairMessageIsError = false;
    final code = extractPairCode(input);
    if (code == null) {
      pairMessage = '请输入 8 位 Crockford Base32 配对码';
      pairMessageIsError = true;
      return;
    }
    if (!isDemo && session == null) {
      pairMessage = '请先登录墨阅云，再为 Kindle 输入配对码';
      pairMessageIsError = true;
      return;
    }
    try {
      // The offline demo adapter uses compact challenge codes.
      final pairCode = isDemo
          ? code
          : '${code.substring(0, 4)}-${code.substring(4)}';
      await sdk.call('pair_confirm', {'pair_code': pairCode});
      pairMessage = isDemo ? '模拟配对成功' : 'Kindle 配对成功，设备将自动完成登录';
      pairMessageIsError = false;
      pairSucceeded = true;
      demoPairCode = null;
      demoPairExpiresAt = null;
    } catch (exception) {
      pairMessageIsError = true;
      pairMessage = switch (exception) {
        MoyueSdkException(code: 'network') => '无法连接墨阅云，请检查网络后重试',
        MoyueSdkException(status: 410) => '配对码无效、已过期或已被使用，请在 Kindle 上刷新后重试',
        MoyueSdkException(status: 429) => '尝试过于频繁，请稍后再试',
        _ => _message(exception),
      };
    }
  });

  /// Confirms a scanned or pasted pairing payload. Scanned links and typed
  /// codes share one path so mobile and desktop behave identically.
  Future<void> confirmDevicePairing(String payload) => confirmPair(payload);

  File? get _zlibrarySettingsFile => dataDirectory == null
      ? null
      : File('${dataDirectory!.path}${Platform.pathSeparator}zlibrary.json');

  Future<void> _loadZLibrarySettings() async {
    final file = _zlibrarySettingsFile;
    if (file == null) return;
    try {
      final saved = jsonDecode(await file.readAsString());
      if (saved is! Json) return;
      final entry = zlibrary.customEntry('${saved['entry'] ?? ''}');
      if (entry == null) return;
      zlibraryEntry = entry;
      zlibraryEntries = [
        entry,
        ...zlibraryEntries.where((item) => item.url != entry.url),
      ];
    } on FormatException {
      // A damaged preference only costs the custom entry.
    } on FileSystemException {
      // No saved entry yet.
    } on TypeError {
      // An older shape is ignored.
    }
  }

  Future<void> _saveZLibrarySettings() async {
    final file = _zlibrarySettingsFile;
    final entry = zlibraryEntry;
    if (file == null || entry == null || !entry.custom) return;
    try {
      final staging = File('${file.path}.tmp');
      await staging.writeAsString(
        jsonEncode({'entry': entry.url}),
        flush: true,
      );
      await staging.rename(file.path);
    } on FileSystemException {
      // The entry still works for this session.
    }
  }

  /// Loads the monitor list from 墨阅云, keeping local defaults on failure.
  Future<void> loadZLibraryEntries() async {
    if (zlibraryBusy) return;
    zlibraryBusy = true;
    zlibraryMessage = null;
    zlibraryMessageIsError = false;
    _notify();
    try {
      final listing = await zlibrary.fetchEntries();
      final previous = zlibraryEntry;
      zlibraryEntries = listing.entries;
      zlibraryEntriesFromCloud = listing.fromCloud;
      zlibraryEntry =
          listing.entries
              .where((entry) => entry.url == previous?.url)
              .firstOrNull ??
          previous ??
          listing.entries.firstOrNull;
      if (!listing.fromCloud) {
        zlibraryMessage = listing.source;
        zlibraryMessageIsError = false;
      }
    } finally {
      zlibraryBusy = false;
      _notify();
    }
  }

  /// Chooses an entry for the device to connect to directly.
  void selectZLibraryEntry(ZLibraryEntry entry) {
    zlibraryEntry = entry;
    if (zlibrarySession?.entry.url != entry.url) zlibrarySession = null;
    zlibraryResults = const [];
    zlibraryMessage = null;
    zlibraryMessageIsError = false;
    _notify();
  }

  /// Accepts a user supplied mirror URL, e.g. a personal domain.
  bool useCustomZLibraryEntry(String input) {
    final entry = zlibrary.customEntry(input);
    if (entry == null) {
      zlibraryMessage = '请输入有效的 HTTPS 入口地址';
      zlibraryMessageIsError = true;
      _notify();
      return false;
    }
    zlibraryEntries = [
      entry,
      ...zlibraryEntries.where((item) => item.url != entry.url),
    ];
    zlibraryEntry = entry;
    zlibrarySession = null;
    zlibraryResults = const [];
    zlibraryMessage = '已切换自定义入口 ${entry.name}';
    zlibraryMessageIsError = false;
    _notify();
    unawaited(_saveZLibrarySettings());
    return true;
  }

  /// Drops the device-side Z-Library session and its results.
  void logoutZLibrary() {
    zlibrarySession = null;
    zlibraryResults = const [];
    zlibraryMessage = '已退出端侧账号';
    zlibraryMessageIsError = false;
    _notify();
  }

  /// Signs in from this device. Cookies never reach the cloud.
  Future<bool> zlibraryLogin(String email, String password) async {
    final entry = zlibraryEntry;
    if (entry == null) {
      zlibraryMessage = '请先选择一个可用入口';
      zlibraryMessageIsError = true;
      _notify();
      return false;
    }
    if (email.trim().isEmpty || password.isEmpty) {
      zlibraryMessage = '请输入 Z-Library 账号与密码';
      zlibraryMessageIsError = true;
      _notify();
      return false;
    }
    if (zlibraryBusy) return false;
    zlibraryBusy = true;
    zlibraryMessage = '正在登录 ${entry.name}…';
    zlibraryMessageIsError = false;
    _notify();
    try {
      zlibrarySession = await zlibrary.signIn(entry, email.trim(), password);
      zlibraryMessage = '已通过 ${entry.name} 登录端侧账号';
      zlibraryMessageIsError = false;
      return true;
    } on ZLibraryException catch (failure) {
      zlibrarySession = null;
      zlibraryMessage = failure.message;
      zlibraryMessageIsError = true;
      return false;
    } catch (_) {
      zlibrarySession = null;
      zlibraryMessage = '无法连接该入口，请换一个镜像或检查网络';
      zlibraryMessageIsError = true;
      return false;
    } finally {
      zlibraryBusy = false;
      _notify();
    }
  }

  /// Searches the signed-in account's library from this device.
  Future<void> zlibrarySearch(String query) async {
    final session = zlibrarySession;
    if (session == null) {
      zlibraryMessage = '请先登录 Z-Library';
      zlibraryMessageIsError = true;
      _notify();
      return;
    }
    zlibraryQuery = query;
    if (query.trim().isEmpty || zlibraryBusy) return;
    zlibraryBusy = true;
    zlibraryMessage = '正在搜索「${query.trim()}」…';
    zlibraryMessageIsError = false;
    _notify();
    try {
      zlibraryResults = await zlibrary.search(session, query);
      zlibraryMessage = zlibraryResults.isEmpty
          ? '没有找到匹配的书名'
          : '找到 ${zlibraryResults.length} 本，可直接下载入库';
      zlibraryMessageIsError = false;
    } on ZLibraryException catch (failure) {
      zlibraryMessage = failure.message;
      zlibraryMessageIsError = true;
    } catch (_) {
      zlibraryMessage = '搜索失败，请检查入口或网络';
      zlibraryMessageIsError = true;
    } finally {
      zlibraryBusy = false;
      _notify();
    }
  }

  /// Downloads a result to this device, then imports it into the managed shelf.
  Future<LibraryBook?> downloadZLibraryBook(ZLibraryBook book) async {
    final session = zlibrarySession;
    if (session == null || zlibraryBusy) return null;
    final directory = dataDirectory;
    if (directory == null) {
      zlibraryMessage = '没有可写的数据目录，无法保存书籍';
      zlibraryMessageIsError = true;
      _notify();
      return null;
    }
    final extension = book.extension.trim().toLowerCase();
    final suffix = extension.isEmpty ? 'epub' : extension;
    zlibraryBusy = true;
    zlibraryMessage = '正在下载《${book.title}》…';
    zlibraryMessageIsError = false;
    _notify();
    // The SDK derives the shelf title from the imported file name, so keep the
    // searched title instead of an opaque download id.
    final safeTitle = book.title
        .replaceAll(RegExp(r'[\\/:*?"<>|]'), '_')
        .trim();
    final base = safeTitle.isEmpty ? 'zlibrary-${book.id}' : safeTitle;
    final downloadDirectory = Directory(
      '${directory.path}${Platform.pathSeparator}zlibrary',
    );
    var target = File(
      '${downloadDirectory.path}${Platform.pathSeparator}$base.$suffix',
    );
    if (await target.exists()) {
      target = File(
        '${downloadDirectory.path}${Platform.pathSeparator}'
        '$base-${book.id.isEmpty ? DateTime.now().microsecondsSinceEpoch : book.id}.$suffix',
      );
    }
    var imported = false;
    try {
      await downloadDirectory.create(recursive: true);
      var lastPercent = -1;
      await zlibrary.download(
        session,
        book,
        target,
        onProgress: (received, total) {
          if (total == null || total <= 0) return;
          final percent = (received * 100 / total).round().clamp(0, 100);
          if (percent == lastPercent || percent % 5 != 0) return;
          lastPercent = percent;
          zlibraryMessage = '正在下载《${book.title}》 $percent%';
          _notify();
        },
      );
      zlibraryMessage = '下载完成，正在加入受管书库…';
      _notify();
      await importBook(target.path);
      final saved = books.where((item) => item.title == book.title).firstOrNull;
      if (saved == null) {
        zlibraryMessage = '《${book.title}》已下载，但加入书库失败：${error ?? '未知错误'}';
        zlibraryMessageIsError = true;
        return null;
      }
      imported = true;
      zlibraryMessage = '《${saved.title}》已保存至受管本地书库';
      zlibraryMessageIsError = false;
      return saved;
    } on ZLibraryException catch (failure) {
      zlibraryMessage = failure.message;
      zlibraryMessageIsError = true;
      return null;
    } catch (exception) {
      zlibraryMessage = '下载失败：${_message(exception)}';
      zlibraryMessageIsError = true;
      return null;
    } finally {
      zlibraryBusy = false;
      _notify();
      try {
        if (imported && await target.exists()) await target.delete();
      } on FileSystemException {
        // The imported copy is what matters.
      }
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _tts?.dispose();
    aiCompanion.dispose();
    _restyleTimer?.cancel();
    _progressTimer?.cancel();
    _searchHighlightTimer?.cancel();
    _secondarySearchHighlightTimer?.cancel();
    _wordsTimer?.cancel();
    unawaited(Future.wait([_work, _cloudWork]).whenComplete(sdk.dispose));
    zlibrary.close();
    super.dispose();
  }
}
