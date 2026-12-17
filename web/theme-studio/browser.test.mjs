import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';

const { chromium } = createRequire(import.meta.url)('playwright');

const url = process.env.THEME_TEST_URL ?? 'http://127.0.0.1:8769';
const browser = await chromium.launch({
  ...(process.env.THEME_BROWSER ? { executablePath: process.env.THEME_BROWSER } : {}),
});

try {
  const page = await browser.newPage({ viewport: { width: 1320, height: 950 } });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', entry => { if (entry.type() === 'error') errors.push(entry.text()); });
  await page.goto(url);
  const stage = page.locator('#board');
  const current = page.locator('[aria-current=page]');
  const inspector = page.locator('#properties');
  const geometry = inspector.locator('fieldset').filter({ has: page.getByText('位置与尺寸', { exact: true }) });
  const hits = inspector.locator('fieldset').filter({ has: page.getByText('点按区域', { exact: true }) });
  assert.equal(await current.innerText(), '首页');
  assert.equal(await page.locator('.layer-group').count(), 4);
  if (process.env.THEME_SHOTS) await page.screenshot({ path: `${process.env.THEME_SHOTS}/studio-desktop.png`, fullPage: true });

  const frame = await stage.boundingBox();
  const sendPointer = async (a, b) => {
    const map = ([x, y]) => [frame.x + x * frame.width / 480, frame.y + y * frame.height / 640];
    await page.mouse.move(...map(a));
    await page.mouse.down();
    await page.mouse.move(...map(b), { steps: 5 });
    await page.mouse.up();
  };
  await sendPointer([230, 260], [250, 275]);
  assert.equal(await geometry.getByLabel('横向 X').inputValue(), '194');
  assert.equal(await hits.getByLabel('横向 X').inputValue(), '174');
  await sendPointer([319, 293], [343, 302]);
  assert.equal(await geometry.getByLabel('宽度').inputValue(), '149');
  await page.getByRole('button', { name: '撤销', exact: true }).click();
  assert.equal(await geometry.getByLabel('宽度').inputValue(), '125');
  await page.getByRole('button', { name: '重做', exact: true }).click();
  assert.equal(await geometry.getByLabel('宽度').inputValue(), '149');

  await inspector.getByRole('button', { name: '粘贴 SVG' }).click();
  const dialog = page.getByRole('dialog');
  const invalid = [
    '<svg viewBox="0 0 24 24"><script>0</script></svg>',
    '<svg viewBox="0 0 24 24"><path onclick="0" d="M0 0L8 8"/></svg>',
    '<svg viewBox="0 0 24 24"><image href="https://example.invalid/"/></svg>',
    '<svg viewBox="0 0 24 24"><rect width="20" height="20" fill="url(https://example.invalid/)"/></svg>',
    '<svg viewBox="0 0 24 24"><foreignObject/></svg>',
    '<svg viewBox="0 0 24 24"><style>rect{opacity:0}</style></svg>',
    '<svg viewBox="0 0 24 24"><path d="M 0 0 L 1e900 2"/></svg>',
    '<svg viewBox="0 0 24 24"><g transform="scale(1e900)"><rect width="8" height="8"/></g></svg>',
  ];
  for (const source of invalid) {
    await dialog.getByLabel('SVG 源码').fill(source);
    await dialog.getByRole('button', { name: '替换图层' }).click();
    assert.ok(await dialog.getByRole('alert').innerText());
    assert.equal(await stage.locator('image').count(), 0);
  }
  await dialog.getByLabel('SVG 源码').fill('<svg viewBox="0 0 24 24"><path d="M1 1L23 12L1 23Z" fill="#333"/></svg>');
  await dialog.getByRole('button', { name: '替换图层' }).click();
  assert.equal(await dialog.count(), 0);
  assert.equal(await stage.locator('image').count(), 1);
  assert.equal(await hits.getByLabel('跳转目标').inputValue(), 'reader');
  const hotY = hits.getByLabel('纵向 Y');
  await hotY.fill('574');
  await hotY.press('Tab');
  assert.equal(await page.locator('#hit-warning').isVisible(), true);
  await page.getByRole('button', { name: '撤销', exact: true }).click();
  assert.equal(await page.locator('#hit-warning').isVisible(), false);
  await hits.getByLabel('跳转目标').selectOption('library');
  const hotX = hits.getByLabel('横向 X');
  await hotX.fill('300');
  await hotX.press('Tab');
  assert.equal(await geometry.getByLabel('横向 X').inputValue(), '194');
  await page.getByRole('button', { name: '点按预览' }).click();
  await stage.getByRole('button', { name: '继续阅读，前往本地书库' }).click();
  assert.equal(await current.innerText(), '本地书库');
  await stage.getByRole('button', { name: '打开书籍，前往阅读页' }).press('Enter');
  assert.equal(await current.innerText(), '阅读页');
  await stage.getByRole('button', { name: '排版，前往阅读设置' }).click();
  assert.equal(await current.innerText(), '阅读设置');

  await page.getByRole('button', { name: '编辑', exact: true }).click();
  await page.getByRole('button', { name: '排版设置', exact: true }).click();
  await page.getByLabel('新图层类型').selectOption('ellipse');
  await page.getByRole('button', { name: '添加' }).click();
  await inspector.getByLabel('形状').selectOption('rectangle');
  assert.equal(await inspector.getByLabel('形状').inputValue(), 'rectangle');
  await page.getByLabel('主题', { exact: true }).fill('测试主题');
  await page.getByLabel('主题', { exact: true }).press('Tab');
  const downloadPromise = page.waitForEvent('download');
  await page.getByRole('button', { name: '导出主题' }).click();
  const download = await downloadPromise;
  const file = await download.path();
  const saved = JSON.parse(await readFile(file, 'utf8'));
  assert.equal(saved.name, '测试主题');
  assert.equal(saved.pages.home.reading[2].hit.x, 300);
  assert.equal(saved.pages.settings.controls.at(-1).kind, 'rectangle');
  await page.reload();
  assert.equal(await page.getByLabel('主题', { exact: true }).inputValue(), saved.name);
  const picker = page.locator('#theme-file');
  await picker.setInputFiles({ name: 'invalid.json', mimeType: 'application/json', buffer: Buffer.from('{"version":9}') });
  await page.getByRole('status').getByText('无法读取此版本的主题包。').waitFor();
  assert.equal(await page.getByLabel('主题', { exact: true }).inputValue(), saved.name);
  await picker.setInputFiles(file);
  await page.getByRole('status').getByText('已导入「测试主题」。').waitFor();
  await page.evaluate(() => {
    const read = File.prototype.text;
    File.prototype.text = function () {
      return new Promise(resolve => {
        window.finishImport = () => resolve(read.call(this));
      });
    };
  });
  await picker.setInputFiles(file);
  await page.waitForFunction(() => typeof window.finishImport === 'function');
  const themeName = page.getByLabel('主题', { exact: true });
  await themeName.fill('导入期间的编辑');
  await themeName.press('Tab');
  await page.evaluate(() => window.finishImport());
  await page.getByRole('status').getByText('读取期间草稿已有编辑。请重新选择文件以导入。').waitFor();
  assert.equal(await themeName.inputValue(), '导入期间的编辑');
  assert.deepEqual(errors, []);

  const mobile = await browser.newPage({ viewport: { width: 375, height: 800 }, isMobile: true, hasTouch: true });
  await mobile.goto(url);
  await mobile.locator('.layer-row').first().waitFor();
  assert.equal(await mobile.evaluate(() => document.documentElement.scrollWidth), 375);
  if (process.env.THEME_SHOTS) await mobile.screenshot({ path: `${process.env.THEME_SHOTS}/studio-mobile.png`, fullPage: true });
  console.log('Browser checks passed: four boards, drag/resize, undo/redo, SVG import, hotspots, package round trip, mobile.');
} finally {
  await browser.close();
}
