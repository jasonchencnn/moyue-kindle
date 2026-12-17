// SPDX-License-Identifier: AGPL-3.0-or-later

import { LOCKED_QUICK_ACTIONS } from './validate.mjs';

const lockedActions = new Set(LOCKED_QUICK_ACTIONS);

const quickLabels = {
  frontlight: '前光',
  auto_brightness: '自动亮度',
  brightness_set: '亮度设置',
  brightness_down: '调暗',
  brightness_up: '调亮',
  wifi: 'Wi-Fi',
  airplane: '飞行模式',
  bluetooth: '蓝牙',
  sleep: '休眠',
  reboot: '重启',
  reboot_confirm: '确认重启',
  reboot_cancel: '取消重启',
  poweroff: '关机',
  poweroff_confirm: '确认关机',
  poweroff_cancel: '取消关机',
  rotate: '旋转',
  close: '关闭',
  dismiss: '收起',
};

const light = ['frontlight', 'auto_brightness', 'brightness_set'];
const radio = ['wifi', 'airplane', 'bluetooth'];
const device = ['sleep', 'reboot', 'poweroff'];
const confirmReboot = ['reboot_confirm', 'reboot_cancel'];
const confirmPoweroff = ['poweroff_confirm', 'poweroff_cancel'];

const registration = 'M 8 31 H 28 M 34 31 H 56 M 31 8 V 28 M 31 34 V 56 M 39 39 H 50 V 50';
const prompt = 'M 8 17 H 14 V 22 H 20 V 27 H 26 V 34 H 20 V 39 H 14 V 44 H 8 M 35 45 H 56';
const cup = 'M 11 27 H 45 L 43 41 Q 41 49 28 49 Q 17 49 14 41 Z M 45 29 H 51 Q 57 29 55 35 Q 53 41 43 42 M 8 54 Q 31 58 53 54 M 22 20 Q 16 16 22 10 M 34 19 Q 29 15 35 8';
const film = 'M 5 15 H 59 V 49 H 5 Z M 5 23 H 59 M 5 41 H 59 M 15 15 V 23 M 26 15 V 23 M 38 15 V 23 M 49 15 V 23 M 15 41 V 49 M 26 41 V 49 M 38 41 V 49 M 49 41 V 49 M 22 32 H 42';
const fishTail = 'M 7 18 L 32 28 L 57 18 L 45 32 L 57 46 L 32 36 L 7 46 L 19 32 Z';
const seal = 'M 7 7 H 57 V 57 H 7 Z M 12 12 H 52 V 52 H 12 Z M 20 21 H 29 V 41 H 19 M 20 31 H 29 M 37 43 V 22 H 46 V 30 H 37 M 37 34 H 45 V 41 H 37';
const arch = 'M 5 36 A 26 26 0 0 1 57 36 H 5 M 18 36 A 13 13 0 0 1 44 36 M 31 10 V 36 M 5 45 H 57 M 31 54 H 57';
const cut = 'M 8 8 H 38 L 56 26 V 56 H 8 Z M 38 8 V 26 H 56 M 8 56 L 38 26';
const slowReading = 'M 6 24 L 5 36 M 11 18 L 11 47 M 14 25 L 17 29 M 20 18 H 30 V 29 H 20 Z M 22 23 H 29 M 19 32 H 32 V 37 H 19 Z M 23 32 V 37 M 28 32 V 37 M 19 40 H 31 Q 29 45 19 48 M 22 40 Q 23 45 33 48 M 39 19 L 44 22 M 37 28 H 44 L 43 43 L 48 39 M 48 21 H 59 M 53 17 V 28 M 49 27 H 58 M 47 31 H 60 L 58 35 M 50 34 L 53 37 M 49 38 H 60 M 55 35 Q 55 44 48 48 M 55 40 L 61 47';

function element(id, kind, [x, y, w, h], attributes) {
  return { id, kind, x, y, w, h, ...attributes };
}

function label(id, box, text, font_size, ink = 0) {
  return element(id, 'text', box, { text, font_size, ink });
}

function rule(id, box, ink = 0, line_width = 2, line_style = 'solid') {
  return element(id, 'line', box, { ink, line_width, line_style });
}

function artwork(id, box, d, ink = 0, line_width = 2) {
  return element(id, 'svg', box, { d, ink, line_width });
}

function frame(id, box, line_width, ink = 0, line_style = 'solid') {
  return element(id, 'rect', box, { ink, line_width, line_style, corner_style: 'square' });
}

function button(page, action, box, text, style) {
  const actionId = action === 'settings' && page === 'home' ? 'system.settings' : `${page}.${action}`;
  return element(`${page}-${action}`, 'slot', box, {
    action: actionId,
    text,
    ...style,
  });
}

function buttons(page, controls, style) {
  return controls.map(([action, text, box]) => button(page, action, box, text, style));
}

function quickButtons(rows, style, labelPrefix = '') {
  return rows.flatMap(({ actions, x, y, w, h, gap = 0 }) => actions.map((action, index) => {
    const locked = lockedActions.has(`quick_panel.${action}`);
    return button('quick_panel', action, [x + index * (w + gap), y, w, h], labelPrefix + quickLabels[action], {
      ...style,
      ...(locked ? { locked: true, hidden: false, scale: 1 } : {}),
    });
  }));
}

function woodblockBorder(page) {
  // The physical size of each segment stays fixed. Overlapping segments pinned
  // to opposite corners keep the frame closed when the screen aspect changes.
  const segment = 578;
  const thickness = 8;
  return [
    { name: 'outer', insetX: 17, insetY: 21, weight: 6, ink: 0 },
    { name: 'inner', insetX: 29, insetY: 32, weight: 2, ink: 5 },
  ].flatMap(({ name, insetX, insetY, weight, ink }) => [
    { anchor: 'top-left', right: false, bottom: false },
    { anchor: 'top-right', right: true, bottom: false },
    { anchor: 'bottom-left', right: false, bottom: true },
    { anchor: 'bottom-right', right: true, bottom: true },
  ].flatMap(({ anchor, right, bottom }) => {
    const prefix = `${page}-${name}-${anchor}`;
    const across = right ? 1000 - insetX - segment : insetX;
    const down = bottom ? 1000 - insetY - segment : insetY;
    const x = right ? 1000 - insetX - thickness : insetX;
    const y = bottom ? 1000 - insetY - thickness : insetY;
    return [
      { ...rule(`${prefix}-horizontal`, [across, y, segment, thickness], ink, weight), anchor },
      { ...rule(`${prefix}-vertical`, [x, down, thickness, segment], ink, weight), anchor },
    ];
  }));
}

function swissGrid() {
  const style = { corner_style: 'square', line_style: 'solid', line_width: 2, radius: 0, font_size: 27 };
  return {
    home: {
      underlay: [
        rule('home-black-masthead', [54, 78, 612, 10], 0, 6),
        rule('home-right-axis', [695, 76, 4, 449], 9),
        rule('home-reading-baseline', [54, 540, 892, 5], 5),
        rule('home-nav-baseline', [54, 828, 892, 5], 5),
      ],
      slots: buttons('home', [
        ['resume', '继续阅读', [54, 568, 612, 144]],
        ['open_library', '书库', [54, 852, 284, 90]],
        ['recent', '最近阅读', [358, 852, 284, 90]],
        ['settings', '设置', [662, 852, 284, 90]],
      ], style),
      overlay: [
        label('home-date', [54, 136, 612, 146], '{{date}}', 72),
        label('home-book-title', [54, 438, 612, 80], '{{book_title}}', 42),
        label('home-battery', [718, 126, 228, 72], '{{battery}}', 32, 5),
        artwork('home-registration-mark', [770, 420, 124, 92], registration, 0, 3),
      ],
    },
    library: {
      card: { columns: 4, frame: 'none', gap: 24, radius: 0, show_progress: false, show_author: false },
      underlay: [
        rule('library-masthead', [54, 50, 612, 10], 0, 6),
        rule('library-footer-rule', [54, 868, 892, 4], 5),
      ],
      slots: buttons('library', [
        ['search', '搜索', [54, 137, 284, 82]],
        ['sort', '排序', [358, 137, 284, 82]],
        ['toggle_layout', '布局', [662, 137, 284, 82]],
        ['prev_page', '上一页', [54, 891, 296, 82]],
        ['next_page', '下一页', [650, 891, 296, 82]],
      ], style),
      overlay: [
        label('library-title', [54, 68, 296, 60], '书库', 38),
        label('library-count', [650, 68, 296, 60], '{{book_count}}', 26, 5),
      ],
    },
    reader: {
      underlay: [
        rule('reader-header-hairline', [54, 110, 892, 3]),
        rule('reader-footer-hairline', [54, 885, 612, 3], 5),
      ],
      slots: buttons('reader', [
        ['back', '返回', [54, 18, 154, 78]],
        ['contents', '目录', [792, 18, 154, 78]],
        ['font', '字体', [792, 899, 154, 78]],
      ], style),
      overlay: [
        label('reader-running-title', [240, 22, 520, 66], '{{book_title}}', 27, 5),
        label('reader-reading-today', [54, 906, 296, 58], '今日 {{reading_today}}', 24, 5),
      ],
    },
    quick_panel: {
      underlay: [
        rule('quick-masthead', [54, 50, 612, 10], 0, 6),
        rule('quick-section-rule', [54, 360, 892, 4], 7),
        rule('quick-footer-rule', [54, 921, 892, 4], 7),
      ],
      slots: quickButtons([
        { actions: light, y: 142 },
        { actions: ['brightness_down', 'brightness_up', 'rotate'], y: 252 },
        { actions: radio, y: 386 },
        { actions: device, y: 496 },
        { actions: [...confirmReboot, 'close'], y: 636 },
        { actions: [...confirmPoweroff, 'dismiss'], y: 762 },
      ].map((row) => ({ x: 54, w: 284, h: 96, gap: 20, ...row })), style),
      overlay: [
        label('quick-title', [54, 69, 284, 62], '快捷设置', 34),
        label('quick-battery', [650, 69, 296, 62], '{{battery}}', 27, 5),
        artwork('quick-registration-mark', [835, 929, 111, 60], registration, 5),
      ],
    },
  };
}

function pixelTerminal() {
  const style = { corner_style: 'square', line_style: 'solid', line_width: 2, radius: 0, font_size: 26 };
  const dotTrack = (page, y, x = 58, w = 884) => [
    rule(`${page}-dots-a`, [x, y, w, 4], 1, 2, 'dotted'),
    rule(`${page}-dots-b`, [x + 5, y + 9, w - 5, 4], 5, 2, 'dotted'),
  ];
  const keys = quickButtons([
    { actions: ['frontlight', 'auto_brightness'], y: 138 },
    { actions: ['brightness_set', 'rotate'], y: 224 },
    { actions: ['brightness_down', 'brightness_up'], y: 310 },
    { actions: ['wifi', 'airplane'], y: 396 },
    { actions: ['bluetooth', 'sleep'], y: 482 },
    { actions: ['reboot', 'poweroff'], y: 568 },
    { actions: ['close', 'dismiss'], y: 654 },
    { actions: confirmReboot, y: 758 },
    { actions: confirmPoweroff, y: 862 },
  ].map((row) => ({ x: 58, w: 426, h: 75, gap: 32, ...row })), style, '> ');

  return {
    home: {
      underlay: [
        frame('home-console-shadow', [60, 192, 888, 306], 2, 1),
        frame('home-console', [56, 188, 888, 306], 2, 1),
        ...dotTrack('home', 532),
        rule('home-status-rule', [58, 869, 884, 5], 1, 3),
      ],
      slots: buttons('home', [
        ['resume', '> 继续阅读', [90, 351, 580, 110]],
        ['all_books', '> 全部图书', [58, 577, 425, 100]],
        ['recent', '> 最近阅读', [517, 577, 425, 100]],
        ['settings', '> 设置', [58, 712, 425, 100]],
      ], style),
      overlay: [
        label('home-shell-heading', [57, 62, 660, 99], '> MOYUE_OS', 58),
        artwork('home-command-prompt', [798, 75, 146, 70], prompt, 1, 4),
        label('home-current-book', [90, 226, 820, 88], '{{book_title}}', 40),
        label('home-shell-date', [58, 885, 425, 72], '{{date}}', 26, 3),
        label('home-shell-battery', [517, 885, 425, 72], 'BAT {{battery}}', 27, 1),
      ],
    },
    library: {
      card: { columns: 2, frame: 'shadow', gap: 18, radius: 0, show_progress: true, show_author: false },
      underlay: [
        ...dotTrack('library', 114),
        rule('library-status-rule', [58, 856, 884, 6], 1, 3),
      ],
      slots: buttons('library', [
        ['search', '> 搜索', [58, 142, 425, 82]],
        ['filter', '> 筛选', [517, 142, 425, 82]],
        ['prev_page', '上一页', [58, 882, 425, 82]],
        ['next_page', '下一页', [517, 882, 425, 82]],
      ], style),
      overlay: [
        label('library-shell-heading', [58, 48, 425, 57], '> /books', 39),
        label('library-shell-count', [517, 48, 425, 57], '{{book_count}}', 27, 3),
      ],
    },
    reader: {
      underlay: [...dotTrack('reader-header', 97), ...dotTrack('reader-footer', 881)],
      slots: buttons('reader', [
        ['back', 'ESC 返回', [58, 9, 195, 77]],
        ['bookmark', '书签', [763, 9, 179, 77]],
        ['font', '> 字体', [763, 902, 179, 78]],
      ], style),
      overlay: [
        label('reader-shell-title', [270, 16, 470, 64], '> {{book_title}}', 26),
        label('reader-shell-battery', [58, 909, 285, 60], 'BAT {{battery}}', 25, 3),
      ],
    },
    quick_panel: {
      underlay: [
        ...keys.map(({ id, x, y, w, h }) => frame(`${id}-shadow`, [x + 4, y + 4, w, h], 2, 1)),
        ...dotTrack('quick', 111),
        rule('quick-status-rule', [58, 949, 884, 5], 1, 3),
      ],
      slots: keys,
      overlay: [
        label('quick-shell-heading', [58, 43, 610, 58], '> /dev/settings', 36),
        artwork('quick-shell-cursor', [806, 45, 136, 56], prompt, 1, 3),
        label('quick-shell-status', [560, 956, 382, 35], 'BAT {{battery}}', 23, 3),
      ],
    },
  };
}

function filmJournal() {
  const style = { corner_style: 'round', line_style: 'solid', line_width: 2, radius: 68, font_size: 27 };
  const ticket = { ...style, corner_style: 'square', radius: 0, line_style: 'dashed' };
  return {
    home: {
      underlay: [
        rule('home-notebook-margin', [75, 109, 4, 752], 9),
        frame('home-ticket-stub', [118, 446, 764, 195], 2, 4, 'dashed'),
        rule('home-ticket-perforation', [632, 466, 4, 155], 7, 2, 'dotted'),
        rule('home-journal-footer', [118, 887, 764, 4], 7, 2, 'dashed'),
      ],
      slots: buttons('home', [
        ['resume', '继续阅读', [146, 544, 455, 78]],
        ['open_library', '翻书架', [118, 753, 355, 93]],
        ['recent', '最近阅读', [527, 753, 355, 93]],
      ], style),
      overlay: [
        label('home-diary-date', [123, 73, 470, 67], '{{date}}', 33, 4),
        artwork('home-coffee-cup', [639, 79, 228, 169], cup, 0, 3),
        artwork('home-slow-reading', [196, 206, 317, 146], slowReading, 0, 3),
        label('home-diary-motto', [118, 354, 764, 57], '慢一点，读完这一页', 31, 4),
        label('home-ticket-book', [147, 457, 455, 76], '{{book_title}}', 38),
        artwork('home-ticket-film', [665, 494, 94, 89], film, 3),
        label('home-reading-log', [118, 904, 764, 50], '今日阅读 {{reading_today}}', 27, 4),
      ],
    },
    library: {
      card: { columns: 3, frame: 'polaroid', gap: 30, radius: 5, show_progress: true, show_author: true },
      underlay: [
        rule('library-contact-sheet-top', [66, 111, 868, 4], 7, 2, 'dashed'),
        rule('library-contact-sheet-bottom', [66, 853, 868, 4], 7, 2, 'dashed'),
      ],
      slots: buttons('library', [
        ['search', '找一本书', [66, 133, 426, 88]],
        ['sort', '排序', [510, 133, 424, 88]],
        ['prev_page', '上一页', [66, 882, 274, 84]],
        ['next_page', '下一页', [660, 882, 274, 84]],
      ], ticket),
      overlay: [
        label('library-album-title', [66, 37, 426, 67], '阅读影集', 41),
        artwork('library-film-strip', [771, 35, 163, 72], film, 3),
        label('library-album-count', [356, 891, 288, 62], '{{book_count}}', 27, 4),
      ],
    },
    reader: {
      underlay: [
        rule('reader-ticket-header', [66, 109, 868, 5], 5, 2, 'dashed'),
        rule('reader-ticket-footer', [66, 884, 868, 5], 5, 2, 'dashed'),
      ],
      slots: buttons('reader', [
        ['back', '返回', [66, 16, 158, 78]],
        ['bookmark', '夹书签', [756, 16, 178, 78]],
        ['font', '字体', [756, 904, 178, 78]],
      ], style),
      overlay: [
        label('reader-album-title', [253, 20, 480, 66], '{{book_title}}', 28, 3),
        artwork('reader-film-footmark', [70, 899, 158, 76], film, 4),
        label('reader-reading-log', [255, 907, 474, 63], '{{reading_today}}', 26, 4),
      ],
    },
    quick_panel: {
      underlay: [
        rule('quick-ticket-top', [69, 119, 862, 4], 7, 2, 'dashed'),
        rule('quick-ticket-bottom', [69, 899, 862, 4], 7, 2, 'dashed'),
      ],
      slots: quickButtons([
        { actions: ['frontlight', 'brightness_set'], x: 69, y: 145, w: 419, gap: 24 },
        { actions: ['brightness_down', 'brightness_up', 'auto_brightness', 'rotate'], x: 69, y: 259, w: 199, gap: 22 },
        { actions: radio, x: 69, y: 373, w: 270, gap: 26 },
        { actions: device, x: 69, y: 487, w: 270, gap: 26 },
        { actions: [...confirmReboot, 'close'], x: 69, y: 622, w: 270, gap: 26 },
        { actions: [...confirmPoweroff, 'dismiss'], x: 69, y: 749, w: 270, gap: 26 },
      ].map((row) => ({ h: 93, ...row })), style),
      overlay: [
        label('quick-journal-heading', [69, 42, 444, 64], '快捷设置', 36),
        artwork('quick-cup', [771, 33, 160, 77], cup, 1),
        artwork('quick-film', [69, 917, 160, 65], film, 3),
        label('quick-reading-motto', [274, 924, 657, 52], '慢一点，读完这一页', 27, 4),
      ],
    },
  };
}

function songWoodblock() {
  const style = { corner_style: 'square', line_style: 'double', line_width: 2, radius: 0, font_size: 27 };
  return {
    home: {
      underlay: [
        ...woodblockBorder('home'),
        rule('home-title-leaf', [608, 118, 4, 446], 4),
        rule('home-imprint-rule', [85, 578, 830, 5], 2),
        rule('home-bottom-rule', [85, 859, 830, 5], 4),
      ],
      slots: buttons('home', [
        ['resume', '续读', [85, 637, 830, 136]],
        ['open_library', '藏书', [85, 878, 400, 76]],
        ['settings', '设置', [515, 878, 400, 76]],
      ], style),
      overlay: [
        artwork('home-seal', [783, 65, 132, 100], seal, 4, 3),
        artwork('home-fish-tail', [316, 142, 160, 87], fishTail, 0, 3),
        label('home-leaf-title-song', [636, 178, 122, 82], '宋', 68),
        label('home-leaf-title-edition', [636, 264, 122, 82], '版', 68),
        label('home-leaf-title-carved', [636, 350, 122, 82], '刻', 68),
        label('home-leaf-title-book', [636, 436, 122, 82], '本', 68),
        label('home-current-volume', [85, 296, 465, 106], '《{{book_title}}》', 44),
        label('home-imprint-date', [85, 507, 465, 53], '{{date}}', 29, 4),
      ],
    },
    library: {
      card: { columns: 3, frame: 'stamp', gap: 21, radius: 2, show_progress: false, show_author: true },
      underlay: [
        ...woodblockBorder('library'),
        rule('library-imprint-rule', [70, 127, 860, 4], 4),
      ],
      slots: buttons('library', [
        ['search', '检索', [70, 144, 416, 83]],
        ['shelf_manage', '书架', [514, 144, 416, 83]],
        ['prev_page', '前一页', [70, 874, 280, 78]],
        ['next_page', '后一页', [650, 874, 280, 78]],
      ], style),
      overlay: [
        label('library-imprint-title', [260, 47, 480, 67], '藏书函', 44),
        artwork('library-imprint-seal', [810, 46, 120, 72], seal, 4, 2),
        label('library-imprint-count', [370, 891, 260, 54], '{{book_count}}', 27, 4),
      ],
    },
    reader: {
      underlay: [
        rule('reader-upper-outer', [96, 94, 808, 7], 1, 4),
        rule('reader-upper-inner', [96, 105, 808, 4], 6),
        rule('reader-lower-outer-left', [96, 899, 334, 7], 1, 4),
        rule('reader-lower-outer-right', [570, 899, 334, 7], 1, 4),
        rule('reader-lower-inner-left', [96, 910, 334, 4], 6),
        rule('reader-lower-inner-right', [570, 910, 334, 4], 6),
      ],
      slots: buttons('reader', [
        ['back', '返回', [96, 11, 166, 76]],
        ['contents', '目录', [738, 11, 166, 76]],
        ['font', '字体', [738, 918, 166, 76]],
      ], style),
      overlay: [
        label('reader-woodblock-title', [281, 19, 438, 62], '《{{book_title}}》', 28),
        artwork('reader-register-fish-tail', [430, 883, 140, 61], fishTail, 0, 3),
      ],
    },
    quick_panel: {
      underlay: [
        ...woodblockBorder('quick'),
        rule('quick-inscription-line', [69, 124, 862, 4], 2),
        rule('quick-safety-line', [69, 477, 862, 4], 4),
      ],
      slots: quickButtons([
        { actions: [...light, 'rotate'], x: 69, y: 154, w: 201, gap: 19 },
        { actions: ['brightness_down', 'brightness_up', 'wifi', 'airplane'], x: 69, y: 253, w: 201, gap: 19 },
        { actions: ['bluetooth', ...device], x: 69, y: 352, w: 201, gap: 19 },
        { actions: confirmReboot, x: 145, y: 518, w: 324, gap: 62 },
        { actions: confirmPoweroff, x: 145, y: 639, w: 324, gap: 62 },
        { actions: ['close', 'dismiss'], x: 145, y: 760, w: 324, gap: 62 },
      ].map((row) => ({ h: 83, ...row })), style),
      overlay: [
        artwork('quick-woodblock-seal', [69, 50, 107, 67], seal, 4, 2),
        label('quick-woodblock-title', [218, 46, 564, 72], '快捷设置', 38),
        artwork('quick-woodblock-fish-tail', [390, 876, 220, 63], fishTail, 0, 3),
      ],
    },
  };
}

function bauhausArchitecture() {
  const cutStyle = { corner_style: 'chamfer', line_style: 'solid', line_width: 4, radius: 24, font_size: 27 };
  const roundStyle = { ...cutStyle, corner_style: 'round', radius: 44 };
  // Wide strokes form the solid lintel and plinth in both renderers.
  const beams = (page, x, y, w) => [
    rule(`${page}-lintel`, [x, y, w, 28], 0, 40),
    rule(`${page}-plinth`, [x, y + 31, w, 18], 7, 25),
  ];
  return {
    home: {
      underlay: [
        ...beams('home', 63, 67, 875),
        rule('home-upright', [609, 165, 32, 571], 3, 32),
        rule('home-baseline', [63, 761, 875, 10], 0, 6),
      ],
      slots: [
        button('home', 'resume', [63, 526, 502, 175], '继续阅读', cutStyle),
        button('home', 'open_library', [63, 804, 502, 123], '进入书库', roundStyle),
        button('home', 'settings', [672, 804, 266, 123], '设置', cutStyle),
      ],
      overlay: [
        artwork('home-architectural-arch', [63, 160, 502, 225], arch, 0, 6),
        label('home-reading-title', [63, 404, 502, 90], '{{book_title}}', 43),
        artwork('home-folded-volume', [673, 196, 263, 220], cut, 2, 6),
        label('home-reading-time', [673, 454, 263, 68], '{{reading_today}}', 31),
        label('home-battery', [673, 531, 263, 59], '{{battery}}', 26, 5),
      ],
    },
    library: {
      card: { columns: 2, frame: 'spine', gap: 40, radius: 14, show_progress: true, show_author: true },
      underlay: [
        ...beams('library', 62, 41, 376),
        rule('library-catalog-axis', [487, 252, 20, 592], 7, 18),
        rule('library-baseline', [62, 855, 876, 8], 0, 5),
      ],
      slots: [
        ...buttons('library', [
          ['search', '搜索', [62, 127, 562, 95]],
          ['toggle_layout', '布局', [652, 127, 286, 95]],
        ], roundStyle),
        ...buttons('library', [
          ['prev_page', '上一页', [62, 883, 354, 93]],
          ['next_page', '下一页', [584, 883, 354, 93]],
        ], cutStyle),
      ],
      overlay: [
        label('library-architectural-title', [514, 39, 270, 65], '书库', 38),
        artwork('library-corner-cut', [819, 27, 119, 83], cut, 0, 4),
      ],
    },
    reader: {
      underlay: [
        rule('reader-architectural-header', [63, 103, 875, 12], 0, 6),
        rule('reader-architectural-footer', [63, 886, 552, 11], 6, 5),
      ],
      slots: [
        ...buttons('reader', [
          ['back', '返回', [63, 12, 163, 77]],
          ['bookmark', '书签', [763, 12, 175, 77]],
        ], cutStyle),
        button('reader', 'font', [727, 907, 211, 78], '字体', roundStyle),
      ],
      overlay: [
        artwork('reader-header-cut', [250, 19, 107, 63], cut, 1, 3),
        label('reader-architectural-title', [367, 19, 370, 63], '{{book_title}}', 27),
        artwork('reader-footer-arch', [63, 909, 157, 71], arch, 2, 3),
      ],
    },
    quick_panel: {
      underlay: [
        ...beams('quick', 62, 42, 415),
        rule('quick-heavy-divider', [62, 600, 876, 10], 0, 6),
        rule('quick-baseline', [62, 915, 876, 9], 7, 5),
      ],
      slots: [
        ...quickButtons([
          { actions: ['frontlight', 'brightness_set'], x: 62, y: 135, w: 428, h: 115, gap: 20 },
          { actions: ['brightness_down', 'brightness_up', 'auto_brightness', 'rotate'], x: 62, y: 265, w: 204, h: 89, gap: 20 },
          { actions: [...radio, 'sleep'], x: 62, y: 373, w: 204, h: 89, gap: 20 },
        ], roundStyle),
        ...quickButtons([
          { actions: ['reboot', 'poweroff', 'close', 'dismiss'], x: 62, y: 481, w: 204, h: 89, gap: 20 },
          { actions: confirmReboot, x: 62, y: 653, w: 428, h: 92, gap: 20 },
          { actions: confirmPoweroff, x: 62, y: 779, w: 428, h: 92, gap: 20 },
        ], cutStyle),
      ],
      overlay: [
        label('quick-architectural-title', [507, 37, 275, 68], '快捷设置', 35),
        artwork('quick-fold', [819, 23, 119, 92], cut, 0, 4),
        artwork('quick-arch', [62, 928, 160, 62], arch, 1, 3),
        label('quick-architectural-battery', [674, 931, 264, 54], '{{battery}}', 27, 5),
      ],
    },
  };
}

// 96×128 Studio home previews, quantized to 16 gray levels.
const thumbnails = {
  100005:
    'iVBORw0KGgoAAAANSUhEUgAAAGAAAACACAAAAADRtzNmAAAByUlEQVR42u3ai42DMAwA0C7ZFVghK3gFr+AVvIJX8ApewefQ3kmcSoBw' +
    'QdfKRqoqouaRT2uMevPBcUsggQSuAhB6A9119AgSSCCBBWBmbiMBEVaxgYCqxJGL/BcACepz1YRsPiGkzspxIs7aScDA8NEHRK6o70AV' +
    'xQtPqBxdsksfIOBI9ARgQi8ipQIoECNAIeAYxGMcXSOYnOzuVmq3dW6+R1BkEnZkAGJnWGzFg0Cdc5baLSHUqYEAYnMXNgPCOkWhFusD' +
    'tFgpYOwawxC/O9i8GioCglZdULZ5Fc5vUyTNL1oCCSSQQAIJJJBAL0CjAXx74OgU1bpX9XftuwIwESnVl91AFL1xMx2H0u4RyLLAagMc' +
    'ZW8UZnFtunsNdHkxG0AtloyiFqEDi0yjd5GNBCx/iw7HRYCMCP2oKULqDdwFGHdfICWQwOcDSEzCkfNtEEAsxGEMA2oKNG/cF+UiJ3AZ' +
    'gNob+zLambuKf5L0E0gggQSyCHyLItDWo9m61fiTMoFXg7zRCI6txl1Jn1p5faMxgU5AhOR1H0I6Fwssr4EoJlA3Aat/BlkBcK5GeBUg' +
    'QTs7RZaLPAZwaDwRaj1MQm98EDKjJfAuwBdp87vLxFGNJQAAAABJRU5ErkJggg==',
  100006:
    'iVBORw0KGgoAAAANSUhEUgAAAGAAAACACAAAAADRtzNmAAAB4klEQVR42u3a4VHkMAwFYIqjhWvBLbgFt6AW1IJaeC28FlTDSTBz7EB2' +
    '42TxsOxJwA9A+CNRduXYefHF8VJAAQUU8DXAWUDhShpgNKVCDfljM4fiOsDOCcAS6Hz15gPN2Fy9M4cVsHeq3xImAAy69SC6i4l4D7KN' +
    '/E2LT/y5BdiYACRGEBstRu60AOJ/bi55XAYZPm6ML3kajfs1sChAHAcdeP/GYFkAOG2n0CTrdVDAtwPEirgA+lgQjRfAipMjVkABzwjE' +
    'X5hG87FFgKp6NGg1XQjE4KJcBJAxq4qWDKurqIAnBWLueSo4C+jJqYNMA2dPRAFPAADMD2INAIqYWnzpGiA6DLPRAKwi/35g9Zsd40I8' +
    'E6iW+U3AimhWaxUPtRiyJC6PYNn4VeRZALNTXRzL/QfobOHkWO4HcKB/Hckt4B6Aby9u5wzAt+St3KsA3aBqg597umzlxsQVJvi8RnIL' +
    'QC4KGezLnpJs5iJzYair6JEBmY1xLLcazgMBMns3ICeBg5deAc8B0NVsLATMbWufoGrwewG5f+lj5x7t2JS8Gk4BP3KXqQsCVYP/G8gn' +
    'xZB7H8bd3e/cv4i4tga8AeTTgYj7xujK+XjgnpBDA/kw4TQQY+amzfsymLOKXEAB98ZfcEk2wDvJTIgAAAAASUVORK5CYII=',
  100007:
    'iVBORw0KGgoAAAANSUhEUgAAAGAAAACACAAAAADRtzNmAAADMklEQVR42u2ajXXjIAyAu0JX6ApZwSt4BVZgBVZgBa2gFbSCVtAKnOT0' +
    'kvocMLbhcu8dymvJqx1/IKEf1HykzvIxAAMwAANwBSAqbD/6loU5SfFBgkcB+lBEYaKUgJhAiHO3emU7KgO2H2YlkIgCmNhYKQdArwtw' +
    '6SigXqJqR+aOAJlURYH7AYrmvw7gH9IDwDf/kK8QsP0Kflh3IvLQEWA7CWNzQHh4GAXFSXPAc87g49TBBml6KCtgFz+geVESu9jL0djP' +
    'Kplo18STU0dPFpu7DzHGEGwhsUuwY0KV1/nirSrSKUXvY1qyZugAAEqOWVOVD+hujlsDAgTd23FeAr749itwAG42QHRe3OQ7AEifO816' +
    'yaktXjvqBYB4s8Ecgj7YKSI0t4EoYJ6myVYA86fDHrso3sJN333F1MEGBkjuE5arnmJsDmBJHiUaAVU/+JZgNwAD8K8AEOzAtqRERqui' +
    'yQ5vRM0ApOcnK9NleUt2pDJsO4DYo3XOi3fL/cxpfxhGHoC/D9Atbt0D3e8XR8oApNWsJQOgKw9aeX6rFcjBFXArAB9RES0lhdqvk4r0' +
    '5JIgauSkBiqil6kAhCABtFgB56Yjmdh81AandhGCvQC5lx8AQMQYV+mtqR9g0uRMabXLyn4gduQtClqP8wlYkukKUPIDgRpFCeJDRREC' +
    'hlCrIoFa7cA3gJH0hSR1Rq4/A1iv+oQfbACmXitVtn6AZ/xgG3EomgaAtp0OPBUqNiuwUlFLuWOAgpGhiQ0KflC9ixKczAcCVWmH4Hw+' +
    'YKwQaZYPTknWD+Qe/OXqmPUDNp+y6v/iKKP4HYABGID/HMC7SeZRXuaES4BiC+h5kbDYXMoDsFxf/z5GEe/WG5mMtpczcTXkJ5LLaLuF' +
    '6X1uuHuOwCoALl0H3n5ydZv1JpYGhRwGAGjFCLgDAD2ssP6C4wD7sonw7gpM5N6R3AdIlfV294LkALulL6yGvdteAMql7/MqFJe6vrr2' +
    'ZIGsmhjxZweDs+r5g74JdlQXYnJBi94WTdMA1ADkXn3L9TG7Avk+/lwdh5F7AIQEmdD+/0T35kJzQLKvCzIu+0RpNGwwAANQLb8AZCPM' +
    'VMEuWX8AAAAASUVORK5CYII=',
  100008:
    'iVBORw0KGgoAAAANSUhEUgAAAGAAAACACAAAAADRtzNmAAACVUlEQVR42u2a4W0DIQyFM1xXuBW6AiuwglfwCl7BK3gFZqit9CpVBw05' +
    'eEmbYkVJfnB8Mhj7wXEpYLvgAaYGNAfwlm9bejtY6nksO0CJ5KZRxW4/xcIBYEGNvy7AwwHKuykGwDvBO8YA+PsfBIDJJBzBeSDmFKQH' +
    '2YgmeSAND8jnGAYwnwNiqAcTo6gG+LI/CjiXiyRb/Hj0gQAlkwceUUZ54ISiWq5+QADmoU12bDULYFuMPtOmDYDaGEB1b10FuGt7+p9d' +
    '0eTzW0QVCFDZUmuQ5iy0LJyQHoiJf5Ae4GTLAvwagO9iCnIdcJbMyHXAxAmai7z+powcIhLSDTnJ4lPAGRqmdjZMJYqVlGYqG1sHrsJZ' +
    '1bWmJ0uX/IYDhKJFAGL2xPS6m7Cnpoqol9Ca7LpPoWHqoizfANAIwBIxNQCxlbq4eh4CqLyXJoDivIjTGMBDWagFSOOAn5LFNEBZgCcD' +
    'TMEAX64KBKi8vQsS4OmcGDlEnk3jBBkHsNKSXfOiyP7lQjPzgh9vLnwfrlofhCGA9ynRsysvr3ta3WkPDtH+jsRR3r29dLKDAQwNKPcB' +
    'hKeaPNCD08KrB5BHpGMHgNdrrnsAmaZaPgJ0qlUAc0dnARagvXS0LdZnAOIGAxkQYKqqa5IX4HmAubroCJDJ9oJFfwEWYAFeIVX03I3M' +
    'cY7f1y4d03XP5c44BSfpaXlaFzmgS7f8BoDGWVEPwKRy8aUDQGQiPQBhPZ6c9nlwOEqrArSmJ19yknvWfxxrEPe0PCtbNJ66Nxehr0XD' +
    'L3bDr6aDDQ74AKicQx3JTDKrAAAAAElFTkSuQmCC',
  100009:
    'iVBORw0KGgoAAAANSUhEUgAAAGAAAACACAAAAADRtzNmAAAClUlEQVR42u3aDZHrIBAA4Fo4C1jAAhZiIRZiAQtYwMJaWAtrYS3kyE+b' +
    'ktAU3mPv2is7N+nMTWa/hH9oL6NwXBrQgLcBvEBEwNelfvDfAsTrwA71I34DVz9aT27ACwDeGC8LaP3iAIO3DkgKgE51g+p7rS0LAGQM' +
    'hA8Tnp8G5asDsOY0tGh9ZQDUWvJm/ey7qgApHGNg7OwJ4PstBsoArv0Hrer9UsOs6DEwAN2iM/QUAL3kNNpq26+14bsTALd/drgTEkAH' +
    'yzO7uYhIL1OT4jyAKRYSgFrKya11sJbO4DKBMRaOAM6FgfpWya5fOl4uEAtHwM/5rL0BrJbOkA1EwhFwyoRQerp+zdfLdDE6D7BT9IZP' +
    '6oDSkVXJ1uIcPdUcrjfAXvvjIAPc8p8CYNIxPAW2/KcAYzroGXCXX6SI7vNLAFH+bMB2W5zXQZw/GyDYAs+AXf7qRbTPXxs4znd1Aau6' +
    'feiqwMjH+Iy1aQN+HeCwqPMAjAQyQBh+AoAY/uSA6fktkQxAhGGVFjol4Ae1omkQYiGAQ2tgDM3OS71ByD1ObQ6k3oD++lCB5SeWRQBC' +
    'ybOzKwXYl5UOQykApeX/K0BYgSNLAoSJjdZbFdHHAdMKk+aLEEAOvEeHAFJA2FkCTSN8q+QGNCC9tC+dkx8tcGvNyUEoWVS4tkf7FIAR' +
    'WRTIi58CSCDiniz9q4T3r4MfABiyY7cSw+RNfBhNOTvQ3XewsP9OxfWeayuiovd29/kf3RP/9KSsYAmjyfPxPu6/5uQGzIc/4+H85wSI' +
    'D62fAgSAxNMOIRcAT3etMQcIjQXTp5o1gNaKImD8l9MWScDzc2D9bvJyXc5yQf5ogHMP8sNuPiiZbeOh1yXvgb83ZTagAa8LfAMF50cC' +
    'Ntxj7gAAAABJRU5ErkJggg==',
};

function designerSeed(code, name, description, tags, tokens, pages) {
  return Object.freeze({
    code,
    name,
    apply_count: 0,
    like_count: 1,
    theme: {
      schema_version: 2,
      meta: {
        name,
        author: '墨阅官方精选',
        description,
        tags: [...tags, '官方精选'],
        thumbnail: `data:image/png;base64,${thumbnails[code]}`,
      },
      tokens,
      pages,
    },
  });
}

/** Five editable, four-page themes commissioned for the official gallery. */
export const DESIGNER_SEED_THEMES = Object.freeze([
  designerSeed(
    '100005', '瑞士网格 · 极简现代',
    '以粗黑起笔和不对称网格组织日期、书名与导航；书库四列无框，阅读页以单线收束天头地脚，快捷设置沿三列方格对齐。',
    ['极简', '现代', '网格'],
    { ink: 0, paper: 15, accent: 6, line_style: 'solid', corner_style: 'square', font: 'Noto Sans CJK SC', shadow: 'none' },
    swissGrid(),
  ),
  designerSeed(
    '100006', '像素极客 · 终端机',
    '命令行抬头、点阵分隔和硬边阴影贯穿四页；双列书库像文件目录，快捷设置像一列列可直接执行的终端指令。',
    ['极客', '像素', '复古'],
    { ink: 1, paper: 14, accent: 4, line_style: 'dotted', corner_style: 'square', font: 'IBM Plex Mono', shadow: 'hard' },
    pixelTerminal(),
  ),
  designerSeed(
    '100007', '咖啡馆 · 胶片手账',
    '以咖啡杯、手写「慢读」和虚线票根记录阅读；三列拍立得像接触印样，快捷设置采用圆润胶囊。',
    ['手账', '文艺', '胶片'],
    { ink: 2, paper: 15, accent: 8, line_style: 'dashed', corner_style: 'round', font: 'Noto Serif CJK SC', shadow: 'none' },
    filmJournal(),
  ),
  designerSeed(
    '100008', '宋版刻本 · 雅致古籍',
    '粗外框、细内栏、鱼尾版心与灰阶印记构成宋版书叶；三列函套书架与淡雅天头地脚延续同一装帧语言。',
    ['古风', '宋版', '线装'],
    { ink: 0, paper: 14, accent: 3, line_style: 'double', corner_style: 'square', font: 'Noto Serif CJK SC', shadow: 'none' },
    songWoodblock(),
  ),
  designerSeed(
    '100009', '极光建筑 · 几何包豪斯',
    '用半圆拱、切角和黑白灰梁柱构成首页；双列书脊书架、粗短阅读线与交错的圆角及切角面板呼应建筑比例。',
    ['包豪斯', '几何', '艺术'],
    { ink: 0, paper: 15, accent: 9, line_style: 'solid', corner_style: 'chamfer', font: 'Noto Sans CJK SC', shadow: 'none' },
    bauhausArchitecture(),
  ),
]);
