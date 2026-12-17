import 'models.dart';

const demoPassages = [
  '清晨的风沿着石阶向上，穿过没有开灯的展厅。天井里一方微明，把阴影推向墙角。墙面上的细小起伏，到了这个时辰，像潮水退去后留下的边缘。',
  '我在楼梯转角停下来。远处有人翻了一页书，纸响很轻，和衣袖擦过扶手的声音几乎一样。此刻整座建筑有了呼吸，房间之间的留白也终于有了尺度。',
  '人们常把寂静当成声音的缺席。那天我才注意到，寂静也有层次：窗梁上的鸟，开始工作的磨坊，还有一些始终留在远方的事物。',
  '下雨以后，街灯的影子变得很长。行人从玻璃外走过，手里的书封依次亮起来，又暗下去。暮色把他们的步幅写成一行一行。',
  '窗外的一树白花将要落尽。我读到这里，想起一段没有寄出的信，折痕还在，写下它时的天气却早已忘记。',
  '走廊的尽头还有一扇门。光从门缝里落到地上，狭窄得只能盛下一枚钥匙。我把书合上，记下这个位置。',
];

const _titles = [
  ('光的边界', '林照'),
  ('夜航手记', '许归舟'),
  ('从山中来', '叶岚'),
  ('城市的留白', '苏涧'),
  ('风过原野', '江北'),
  ('一封慢信', '陆栖'),
  ('海上建筑', '沈岸'),
];

/// Original samples bundled with the offline reader.
Map<String, Json> demoLibrary() => {
  for (final (index, (title, author)) in _titles.indexed)
    'demo-$index': {
      'book_hash': 'demo-$index',
      'title': title,
      'author': author,
      'format': 'EPUB',
      'current_page': index == 0 ? 4 : null,
      'total_pages': 18,
    },
};
