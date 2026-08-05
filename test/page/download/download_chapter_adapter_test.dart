import 'package:flutter_test/flutter_test.dart';
import 'package:zephyr/page/download/adapters/download_chapter_adapter.dart';
import 'package:zephyr/service/download/models/download_task_json.dart';

void main() {
  const adapter = DownloadChapterAdapter();

  test('legacy stored chapter keeps logical, request, and storage keys', () {
    final chapter = adapter.fromStoredMap({
      'id': 'Gallery',
      'logicalKey': 'chunk-1',
      'taskChapterId': 'request-1',
      'name': 'Chapter 1',
      'order': 1,
      'images': <Map<String, dynamic>>[],
    });

    expect(chapter.id, 'chunk-1');
    expect(chapter.effectiveRequestId, 'request-1');
    expect(chapter.effectiveStorageId, isNotEmpty);
  });

  test('v2 task reference round-trips the stable chapter keys', () {
    final chapter = adapter.fromTaskRef(
      const DownloadChapterTaskRef(
        chapterId: 'chapter-1',
        requestId: 'request-1',
        storageChapterId: 'storage-1',
        logicalKey: 'logical-1',
        title: 'Chapter 1',
        order: 1,
        extern: <String, dynamic>{'source': 'test'},
      ),
    );

    expect(chapter.id, 'logical-1');
    expect(chapter.effectiveRequestId, 'request-1');
    expect(chapter.effectiveStorageId, 'storage-1');
    expect(chapter.extern['source'], 'test');
  });
}
