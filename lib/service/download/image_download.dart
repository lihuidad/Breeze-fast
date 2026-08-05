import 'package:zephyr/main.dart';
import 'package:zephyr/service/download/download_tuning.dart';
import 'package:zephyr/network/http/picture/picture.dart';
import 'package:zephyr/plugin/plugin_registry_service.dart';
import 'package:zephyr/service/download/download_cancel_signal.dart';
import 'package:zephyr/service/download/download_progress_reporter.dart';
import 'package:zephyr/type/enum.dart';

class DownloadImageJob {
  const DownloadImageJob({
    required this.url,
    required this.path,
    required this.cartoonId,
    required this.chapterId,
    this.storageChapterId = '',
    this.extern = const <String, dynamic>{},
  });

  final String url;
  final String path;
  final String cartoonId;
  final String chapterId;
  final String storageChapterId;
  final Map<String, dynamic> extern;
}

Future<String> downloadCoverAsset({
  required String from,
  required String url,
  required String path,
  required String cartoonId,
  required String qjsName,
  required String qjsTaskGroupKey,
}) {
  return downloadPicture(
    from: from,
    url: url,
    path: path,
    cartoonId: cartoonId,
    pictureType: PictureType.cover,
    retry: true,
    qjsName: qjsName,
    qjsTaskGroupKey: qjsTaskGroupKey,
  );
}

Future<bool> downloadImageJobs({
  required String from,
  required List<DownloadImageJob> jobs,
  int? concurrency,
  required String qjsRuntimeName,
  required String qjsTaskGroupKey,
  required Future<void> Function() ensureTaskRunning,
  required DownloadProgressReporter reporter,
  Future<void> Function(Object error, DownloadImageJob job)? onError,
}) async {
  final metrics = _DownloadMetrics(
    source: from,
    total: jobs.length,
    concurrency: (concurrency ?? 8).clamp(1, 32).toInt(),
  );
  if (jobs.isEmpty) {
    metrics.complete(0);
    reporter.updateMessage('下载图片: 100%');
    return true;
  }

  // A malformed plugin response can contain the same image more than once.
  // De-duplicate before starting workers so the same path is never claimed by
  // two workers during one task.
  final uniqueJobs = <String, DownloadImageJob>{};
  for (final job in jobs) {
    final chapterKey = job.storageChapterId.isNotEmpty
        ? job.storageChapterId
        : job.chapterId;
    // Use the same normalized file name as downloadPicture. Plugin responses
    // can spell the same target as `1.jpg`, `/1.jpg`, or a nested URL path;
    // de-duplicating the raw value would let two workers write one file.
    String normalizedPath;
    try {
      normalizedPath = normalizeStoredAssetPath(job.path);
    } catch (_) {
      // Keep malformed entries isolated to their own worker. The normal
      // download path will report the actual error without aborting the book.
      normalizedPath = job.path.trim();
    }
    final key = '${job.cartoonId}\u0000$chapterKey\u0000$normalizedPath';
    uniqueJobs.putIfAbsent(key, () => job);
  }

  final pendingJobs = uniqueJobs.values.toList(growable: false);
  final workerCount = (concurrency ?? 8).clamp(1, pendingJobs.length).toInt();
  final failedJobs = await _runImagePass(
    from: from,
    jobs: pendingJobs,
    workerCount: workerCount,
    qjsRuntimeName: qjsRuntimeName,
    qjsTaskGroupKey: qjsTaskGroupKey,
    ensureTaskRunning: ensureTaskRunning,
    reporter: reporter,
    onError: onError,
    messageForProgress: (percent) => '下载图片: $percent%',
  );

  if (failedJobs.isEmpty) {
    metrics.complete(pendingJobs.length);
    reporter.updateMessage('下载图片: 100%');
    return true;
  }

  // The first pass already retries transient HTTP failures. A second pass is
  // intentionally separate so the UI exposes "supplement failed images" and
  // a restarted task only needs to process missing files.
  reporter.updateMessage('补充失败图片中...');
  final remainingFailedJobs = await _runImagePass(
    from: from,
    jobs: failedJobs,
    workerCount: workerCount.clamp(1, failedJobs.length).toInt(),
    qjsRuntimeName: qjsRuntimeName,
    qjsTaskGroupKey: qjsTaskGroupKey,
    ensureTaskRunning: ensureTaskRunning,
    reporter: reporter,
    onError: onError,
    messageForProgress: (percent) => '补充失败图片中... $percent%',
  );
  if (remainingFailedJobs.isNotEmpty) {
    logger.w(
      'supplement image pass finished with failures: '
      '${remainingFailedJobs.length}/${failedJobs.length}',
    );
  }
  metrics.complete(pendingJobs.length - remainingFailedJobs.length);
  return remainingFailedJobs.isEmpty;
}

class _DownloadMetrics {
  _DownloadMetrics({
    required this.source,
    required this.total,
    required this.concurrency,
  }) : stopwatch = Stopwatch()..start();

  final String source;
  final int total;
  final int concurrency;
  final Stopwatch stopwatch;

  void complete(int successful) {
    stopwatch.stop();
    final elapsedMs = stopwatch.elapsedMilliseconds;
    logger.i(
      'download summary source=$source total=$total success=$successful '
      'failed=${total - successful} concurrency=$concurrency '
      'elapsedMs=$elapsedMs avgImageMs=${total == 0 ? 0 : elapsedMs ~/ total} '
      'imagesPerSecond=${elapsedMs == 0 ? 0 : (successful * 1000 / elapsedMs).toStringAsFixed(2)}',
    );
  }
}

Future<List<DownloadImageJob>> _runImagePass({
  required String from,
  required List<DownloadImageJob> jobs,
  required int workerCount,
  required String qjsRuntimeName,
  required String qjsTaskGroupKey,
  required Future<void> Function() ensureTaskRunning,
  required DownloadProgressReporter reporter,
  required String Function(int percent) messageForProgress,
  Future<void> Function(Object error, DownloadImageJob job)? onError,
}) async {
  var nextIndex = 0;
  var completed = 0;
  var lastReportedPercent = -1;
  final failedJobs = <DownloadImageJob>[];

  void report() {
    final percent = (completed / jobs.length * 100).floor();
    if (percent != lastReportedPercent) {
      lastReportedPercent = percent;
      reporter.updateMessage(messageForProgress(percent));
    }
  }

  Future<void> worker() async {
    while (true) {
      await ensureTaskRunning();
      final index = nextIndex;
      if (index >= jobs.length) {
        return;
      }
      // Synchronous claim: no worker can receive the same index.
      nextIndex += 1;
      final job = jobs[index];
      final success = await _downloadSingleJob(
        from: from,
        job: job,
        qjsRuntimeName: qjsRuntimeName,
        qjsTaskGroupKey: qjsTaskGroupKey,
        onError: onError,
        pictureType: PictureType.page,
      );
      if (!success) {
        failedJobs.add(job);
      }
      completed += 1;
      report();
      await ensureTaskRunning();
    }
  }

  await Future.wait(
    List.generate(workerCount, (_) => worker()),
    eagerError: true,
  );
  return failedJobs;
}

Future<bool> _downloadSingleJob({
  required String from,
  required DownloadImageJob job,
  required String qjsRuntimeName,
  required String qjsTaskGroupKey,
  Future<void> Function(Object error, DownloadImageJob job)? onError,
  PictureType pictureType = PictureType.comic,
}) async {
  final stopwatch = Stopwatch()..start();
  var success = false;
  try {
    final result = await downloadPicture(
      from: from,
      url: job.url,
      path: job.path,
      cartoonId: job.cartoonId,
      chapterId: job.storageChapterId.trim().isNotEmpty
          ? job.storageChapterId
          : job.chapterId,
      pictureType: pictureType,
      retry: true,
      qjsName: qjsRuntimeName,
      qjsTaskGroupKey: qjsTaskGroupKey,
      extern: job.extern,
    );
    if (result == '404') {
      logger.w(
        'image download failed after retries: '
        'source=$from chapter=${job.chapterId} path=${job.path} url=${job.url}',
      );
      return false;
    }
    success = true;
    return true;
  } catch (error) {
    if (error is DownloadTaskCancelledException) {
      rethrow;
    }
    logger.w(
      'image download error: source=$from chapter=${job.chapterId} '
      'path=${job.path} url=${job.url}',
      error: error,
    );
    if (onError != null) {
      try {
        await onError(error, job);
      } catch (callbackError) {
        logger.w('image failure callback failed', error: callbackError);
      }
      return false;
    }
    return false;
  } finally {
    if (DownloadTuning.current.performanceDiagnostics) {
      logger.d(
        'download image timing source=$from chapter=${job.chapterId} '
        'path=${job.path} success=$success elapsedMs=${stopwatch.elapsedMilliseconds}',
      );
    }
  }
}

const _kJmPluginUuid = 'bf99008d-010b-4f17-ac7c-61a9b57dc3d9';

int imageConcurrencyForPlugin(String pluginId, {DownloadTuning? tuning}) {
  final activeTuning = tuning ?? DownloadTuning.current;
  final normalized = pluginId.trim().toLowerCase();
  if (normalized == _kJmPluginUuid) {
    return activeTuning.jmImageConcurrency.clamp(1, 32).toInt();
  }
  final pluginInfo = PluginRegistryService.I.getCachedPluginInfo(pluginId);
  final searchable = [
    normalized,
    pluginInfo?['name']?.toString().toLowerCase() ?? '',
    pluginInfo?['npmName']?.toString().toLowerCase() ?? '',
    pluginInfo?['repo']?.toString().toLowerCase() ?? '',
    PluginRegistryService.I.getByUuid(pluginId)?.originScript.toLowerCase() ??
        '',
  ].join(' ');
  if (searchable.contains('hitomi')) {
    return activeTuning.hitomiImageConcurrency.clamp(1, 32).toInt();
  }
  return activeTuning.imageConcurrency.clamp(1, 32).toInt();
}
