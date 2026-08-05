import 'package:flutter_test/flutter_test.dart';
import 'package:zephyr/network/http/plugin/unified_comic_dto.dart';

void main() {
  test('uses fileServer when url is present but empty', () {
    final doc = UnifiedPluginChapterDoc.fromMap({
      'name': '1.jpg',
      'path': '1.jpg',
      'url': '',
      'fileServer': 'https://cdn.example.test/comic/1.jpg',
    });

    expect(doc.url, 'https://cdn.example.test/comic/1.jpg');
    expect(doc.path, '1.jpg');
  });

  test('derives a usable path when only an image URL is returned', () {
    final doc = UnifiedPluginChapterDoc.fromMap({
      'url': 'https://cdn.example.test/comic/2.webp?token=abc',
    });

    expect(doc.path, '2.webp');
    expect(doc.url, 'https://cdn.example.test/comic/2.webp?token=abc');
  });
}
