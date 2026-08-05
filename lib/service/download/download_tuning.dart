import 'package:shared_preferences/shared_preferences.dart';

class DownloadTuning {
  const DownloadTuning({
    this.imageConcurrency = 8,
    this.hitomiImageConcurrency = 12,
    this.jmImageConcurrency = 8,
    this.chapterConcurrency = 3,
    this.maxRetries = 3,
    this.requestTimeoutSeconds = 30,
    this.retryBaseDelaySeconds = 1,
    this.resumePartialDownloads = true,
    this.performanceDiagnostics = false,
  });

  final int imageConcurrency;
  final int hitomiImageConcurrency;
  final int jmImageConcurrency;
  final int chapterConcurrency;
  final int maxRetries;
  final int requestTimeoutSeconds;
  final int retryBaseDelaySeconds;
  final bool resumePartialDownloads;
  final bool performanceDiagnostics;

  DownloadTuning copyWith({
    int? imageConcurrency,
    int? hitomiImageConcurrency,
    int? jmImageConcurrency,
    int? chapterConcurrency,
    int? maxRetries,
    int? requestTimeoutSeconds,
    int? retryBaseDelaySeconds,
    bool? resumePartialDownloads,
    bool? performanceDiagnostics,
  }) {
    return DownloadTuning(
      imageConcurrency: _clamp(
        imageConcurrency ?? this.imageConcurrency,
        1,
        32,
      ),
      hitomiImageConcurrency: _clamp(
        hitomiImageConcurrency ?? this.hitomiImageConcurrency,
        1,
        32,
      ),
      jmImageConcurrency: _clamp(
        jmImageConcurrency ?? this.jmImageConcurrency,
        1,
        32,
      ),
      chapterConcurrency: _clamp(
        chapterConcurrency ?? this.chapterConcurrency,
        1,
        8,
      ),
      maxRetries: _clamp(maxRetries ?? this.maxRetries, 0, 10),
      requestTimeoutSeconds: _clamp(
        requestTimeoutSeconds ?? this.requestTimeoutSeconds,
        5,
        180,
      ),
      retryBaseDelaySeconds: _clamp(
        retryBaseDelaySeconds ?? this.retryBaseDelaySeconds,
        1,
        30,
      ),
      resumePartialDownloads:
          resumePartialDownloads ?? this.resumePartialDownloads,
      performanceDiagnostics:
          performanceDiagnostics ?? this.performanceDiagnostics,
    );
  }

  static const _prefix = 'download_tuning_';
  static DownloadTuning _current = const DownloadTuning();
  static bool _loaded = false;

  static DownloadTuning get current => _current;

  static Future<DownloadTuning> load() async {
    if (_loaded) return _current;
    final prefs = await SharedPreferences.getInstance();
    _current = DownloadTuning(
      imageConcurrency: prefs.getInt('${_prefix}image') ?? 8,
      hitomiImageConcurrency: prefs.getInt('${_prefix}hitomi') ?? 12,
      jmImageConcurrency: prefs.getInt('${_prefix}jm') ?? 8,
      chapterConcurrency: prefs.getInt('${_prefix}chapter') ?? 3,
      maxRetries: prefs.getInt('${_prefix}retries') ?? 3,
      requestTimeoutSeconds: prefs.getInt('${_prefix}timeout') ?? 30,
      retryBaseDelaySeconds: prefs.getInt('${_prefix}backoff') ?? 1,
      resumePartialDownloads: prefs.getBool('${_prefix}resume') ?? true,
      performanceDiagnostics: prefs.getBool('${_prefix}diagnostics') ?? false,
    ).copyWith();
    _loaded = true;
    return _current;
  }

  static Future<void> update(
    DownloadTuning Function(DownloadTuning) change,
  ) async {
    await load();
    final prefs = await SharedPreferences.getInstance();
    _current = change(_current).copyWith();
    await Future.wait([
      prefs.setInt('${_prefix}image', _current.imageConcurrency),
      prefs.setInt('${_prefix}hitomi', _current.hitomiImageConcurrency),
      prefs.setInt('${_prefix}jm', _current.jmImageConcurrency),
      prefs.setInt('${_prefix}chapter', _current.chapterConcurrency),
      prefs.setInt('${_prefix}retries', _current.maxRetries),
      prefs.setInt('${_prefix}timeout', _current.requestTimeoutSeconds),
      prefs.setInt('${_prefix}backoff', _current.retryBaseDelaySeconds),
      prefs.setBool('${_prefix}resume', _current.resumePartialDownloads),
      prefs.setBool('${_prefix}diagnostics', _current.performanceDiagnostics),
    ]);
    _loaded = true;
  }

  static int _clamp(int value, int min, int max) =>
      value.clamp(min, max).toInt();
}
