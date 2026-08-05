import 'package:flutter_test/flutter_test.dart';
import 'package:zephyr/service/download/download_task_status.dart';

void main() {
  test('failed state is terminal and not pending', () {
    final status = failedDownloadTaskStatus(StateError('HTTP 500'));

    expect(isDownloadTaskFailedStatus(status), isTrue);
    expect(
      isDownloadTaskPendingState(
        isCompleted: true,
        isDownloading: false,
        status: status,
      ),
      isFalse,
    );
    expect(downloadTaskFailureMessage(status), contains('HTTP 500'));
  });

  test('only an ordinary incomplete idle task is pending', () {
    expect(
      isDownloadTaskPendingState(
        isCompleted: false,
        isDownloading: false,
        status: 'Waiting',
      ),
      isTrue,
    );
    expect(
      isDownloadTaskPendingState(
        isCompleted: false,
        isDownloading: true,
        status: 'Downloading',
      ),
      isFalse,
    );
    expect(
      isDownloadTaskPendingState(
        isCompleted: true,
        isDownloading: false,
        status: downloadTaskCancelledPrefix,
      ),
      isFalse,
    );
  });
}
