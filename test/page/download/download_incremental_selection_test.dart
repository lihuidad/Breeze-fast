import 'package:flutter_test/flutter_test.dart';
import 'package:zephyr/page/download/adapters/download_chapter_adapter.dart';
import 'package:zephyr/page/download/adapters/download_chapter_matcher.dart';
import 'package:zephyr/page/download/models/unified_comic_download.dart';

void main() {
  test(
    'three stored chapters in a five-chapter refresh leave two new ones',
    () {
      const adapter = DownloadChapterAdapter();
      const matcher = DownloadChapterMatcher();

      final stored = [
        for (var order = 1; order <= 3; order++)
          adapter.fromStoredMap({
            'id': 'storage-$order',
            'logicalKey': 'chapter-$order',
            'taskChapterId': 'request-$order',
            'storageChapterId': 'storage-$order',
            'order': order,
            'images': <Map<String, dynamic>>[
              {'path': '$order.jpg'},
            ],
          }),
      ];

      final online = [
        for (var order = 1; order <= 5; order++)
          adapter.fromOnlineChapter(
            UnifiedComicDownloadChapter(
              id: 'chapter-$order',
              logicalKey: 'chapter-$order',
              requestId: 'request-$order',
              storageChapterId: 'storage-$order',
              title: 'Chapter $order',
              order: order,
            ),
          ),
      ];

      final alreadyDownloaded = online
          .where(
            (chapter) => stored.any(
              (saved) =>
                  matcher.matches(saved, chapter.id) ||
                  saved.order == chapter.order,
            ),
          )
          .toList();

      expect(alreadyDownloaded, hasLength(3));
      expect(online.length - alreadyDownloaded.length, 2);
      expect(
        online.skip(3).map((chapter) => chapter.id),
        containsAll(<String>['chapter-4', 'chapter-5']),
      );
    },
  );
}
