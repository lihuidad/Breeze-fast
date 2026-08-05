const downloadTaskFailedPrefix = '__BREEZE_DOWNLOAD_FAILED__:';
const downloadTaskCancelledPrefix = '__BREEZE_DOWNLOAD_CANCELLED__';

bool isDownloadTaskFailedStatus(String status) =>
    status.startsWith(downloadTaskFailedPrefix);

bool isDownloadTaskCancelledStatus(String status) =>
    status.startsWith(downloadTaskCancelledPrefix);

bool isDownloadTaskTerminalStatus(String status) =>
    isDownloadTaskFailedStatus(status) || isDownloadTaskCancelledStatus(status);

bool isDownloadTaskPendingState({
  required bool isCompleted,
  required bool isDownloading,
  required String status,
}) {
  return !isCompleted &&
      !isDownloading &&
      !isDownloadTaskTerminalStatus(status);
}

String failedDownloadTaskStatus(Object error) {
  final message = error.toString().trim();
  return '$downloadTaskFailedPrefix${message.isEmpty ? 'unknown error' : message}';
}

String downloadTaskFailureMessage(String status) {
  if (!isDownloadTaskFailedStatus(status)) {
    return status;
  }
  return status.substring(downloadTaskFailedPrefix.length).trim();
}
